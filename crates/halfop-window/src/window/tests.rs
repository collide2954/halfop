//! Tests of the whole window, which play the background part.

use std::path::PathBuf;
use std::sync::mpsc;

use halfop_link::{Chat, Delivery, Kind, Line, Member, Network, Preferences};
use tempfile::TempDir;

use super::*;
use crate::rows::Row;
use crate::screen::{self, frames};

mod arrival;
mod browsing;
mod deletion;
mod history;
mod list;
mod messages;
mod opening;
mod pages;
mod passwords;
mod peek;
mod people;
mod requests;
mod writing;

const LIMIT: Duration = Duration::from_secs(30);
/// The last line of the first channel that the user has read.
const SEEN: i64 = 10_000;

struct Stage {
    window: Rc<Window>,
    requests: mpsc::Receiver<Request>,
    folder: TempDir,
}

impl Drop for Stage {
    fn drop(&mut self) {
        // The library crashes later if the window goes away while a page of a narrow window still moves.
        let is_shown = self.window.frame.is_mapped();
        if is_shown && self.window.split.is_collapsed() && !std::thread::panicking() {
            frames(&self.window.frame, 60);
        }
        self.window.frame.destroy();
    }
}

fn chat(name: &str) -> Chat {
    Chat {
        name: name.to_owned(),
        is_channel: name.starts_with('#'),
        is_joined: true,
        ..Chat::default()
    }
}

fn find<W: IsA<gtk::Widget>>(widget: &gtk::Widget) -> Option<W> {
    let mut children = std::iter::successors(widget.first_child(), WidgetExt::next_sibling);
    widget.clone().downcast().ok().or_else(|| children.find_map(|child| find(&child)))
}

fn collect<W: IsA<gtk::Widget>>(widget: &gtk::Widget, found: &mut Vec<W>) {
    if let Some(widget) = widget.downcast_ref::<W>() {
        found.push(widget.clone());
    }
    for child in std::iter::successors(widget.first_child(), WidgetExt::next_sibling) {
        collect(&child, found);
    }
}

/// The button with this label in a part of the window.
fn button(part: &gtk::Widget, label: &str) -> gtk::Button {
    let mut buttons = Vec::<gtk::Button>::new();
    collect(part, &mut buttons);
    let button = buttons.into_iter().find(|button| button.label().is_some_and(|own| own == label));
    button.unwrap_or_else(|| panic!("no button {label}"))
}

fn line(id: i64, kind: Kind) -> Line {
    Line {
        id,
        // Ten messages in a minute.
        time: 1_798_488_840_000 + id * 6_000,
        nick: format!("person{}", id % 7),
        kind,
        text: format!("This is message {id}"),
        is_own: false,
        is_mention: false,
        delivery: Delivery::Sent,
        note: None,
    }
}

impl Stage {
    /// A window with two channels. The first one is open, and nobody is in it yet.
    fn new() -> Self {
        Self::after(&Memory::default())
    }

    /// The same window with the state that an earlier one left.
    fn after(memory: &Memory) -> Self {
        Self::greeted(memory, None)
    }

    fn greeted(memory: &Memory, hello: Option<Notice>) -> Self {
        let stage = Self::unanswered(memory);
        if let Some(hello) = hello {
            stage.tell(hello);
        }
        stage.meet_network();
        stage.resize(1000);
        stage
    }

    /// A window without an answer of the background part.
    fn unanswered(memory: &Memory) -> Self {
        screen::start();
        let app = adw::Application::builder().flags(gio::ApplicationFlags::NON_UNIQUE).build();
        app.register(gio::Cancellable::NONE).unwrap();
        let (link, requests) = Link::to_test();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("window.json");
        std::fs::write(&path, serde_json::to_vec(memory).unwrap()).unwrap();
        let window = Window::with(&app, link, Memory::load(path));
        window.present();
        Self { window, requests, folder }
    }

    fn meet_network(&self) {
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: vec![chat(""), Chat { seen: SEEN, ..chat("#fedora") }, chat("#gtk")],
        };
        self.tell(Notice::Networks { networks: vec![network] });
    }

    fn tell(&self, notice: Notice) {
        self.window.handle(Event::Notice(Box::new(notice)));
        self.window.refresh();
    }

    /// Everything that the window asked for since the last call.
    fn asked(&self) -> Vec<Request> {
        self.requests.try_iter().collect()
    }

    #[track_caller]
    fn wait(&self, what: &str, is_done: impl Fn(&Window) -> bool) {
        let end = Instant::now() + LIMIT;
        while !is_done(&self.window) {
            assert!(
                Instant::now() < end,
                "{what}, the window is {} wide",
                self.window.frame.width()
            );
            frames(&self.window.frame, 1);
        }
    }

    fn resize(&self, width: i32) {
        self.window.frame.set_default_size(width, 680);
        // The display of the test has no shadows, so the frame needs a few pixels.
        self.wait("the size", |window| (width - 12..=width).contains(&window.frame.width()));
        frames(&self.window.frame, 5);
    }

    /// What the window wants from the history of the first channel: the line after the wanted ones, and their number.
    fn wanted(&self) -> Option<(Option<i64>, u32)> {
        self.requests.try_iter().find_map(|request| match request {
            Request::History { chat, before, limit, .. } if chat == "#fedora" => {
                Some((before.map(|position| position.id), limit))
            }
            _ => None,
        })
    }

    fn answer(&self, lines: Vec<Line>, has_more: bool) {
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        self.tell(Notice::History { network, chat, lines, has_more });
    }

    fn say(&self, id: i64) {
        self.tell(Self::message(id));
        frames(&self.window.frame, 3);
    }

    fn message(id: i64) -> Notice {
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        Notice::Line { network, chat, line: line(id, Kind::Message) }
    }

    /// Sends notices as fast as the background part can, and returns the number of times that the list changed.
    fn flood(&self, notices: impl Iterator<Item = Notice>) -> u32 {
        let (sender, events) = async_channel::unbounded();
        notices.for_each(|notice| sender.try_send(Event::Notice(Box::new(notice))).unwrap());
        let list = find::<gtk::ListView>(self.window.conversation.column.upcast_ref()).unwrap();
        let count = Rc::new(Cell::new(0));
        let changes = Rc::clone(&count);
        let model = list.model().unwrap();
        let handler = model.connect_items_changed(move |_, _, _, _| changes.set(changes.get() + 1));
        glib::spawn_future_local(Window::follow(Rc::downgrade(&self.window), events));
        self.wait("the events", |_| sender.is_empty());
        frames(&self.window.frame, 5);
        model.disconnect(handler);
        count.get()
    }

    /// The message below the line "New".
    fn first_new(&self) -> Option<i64> {
        let rows = self.window.rows.borrow();
        let rows = rows.list();
        let place = rows.iter().position(|row| *row == Row::Unread)?;
        rows[place..].iter().find_map(|row| match row {
            Row::Message { line, .. } => Some(line.id),
            _ => None,
        })
    }

    fn memory(&self) -> Memory {
        Memory::load(PathBuf::from(self.folder.path()).join("window.json"))
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_members_of_a_wide_window_are_as_the_user_left_them() {
    let stage = Stage::new();
    let member = |nick: &str| Member { nick: nick.to_owned(), ..Member::default() };
    let members = vec![member("ada"), member("ben")];
    stage.tell(Notice::Members { network: "Test".to_owned(), chat: "#fedora".to_owned(), members });
    let (side, people) = (&stage.window.side, &stage.window.header.people);
    for shows in [false, true, false] {
        people.set_active(shows);
        for narrow in [700, 500] {
            for opens in [false, true] {
                stage.resize(narrow);
                assert!(side.is_collapsed() && !side.shows_sidebar() && !people.is_active());
                people.set_active(opens);
                assert_eq!(side.shows_sidebar(), opens);
                stage.resize(1000);
                let case = format!("{narrow} wide, opened there: {opens}");
                assert!(!side.is_collapsed(), "{case}");
                assert_eq!((side.shows_sidebar(), people.is_active()), (shows, shows), "{case}");
                assert_eq!(stage.memory().shows_members, shows, "{case}");
            }
        }
        // The window can become wide again before the list has finished its movement.
        for wait in 0..12 {
            stage.window.frame.set_default_size(500, 680);
            frames(&stage.window.frame, wait);
            stage.resize(1000);
            let case = format!("wide again after {wait} frames");
            assert_eq!((side.shows_sidebar(), people.is_active()), (shows, shows), "{case}");
            assert_eq!(stage.memory().shows_members, shows, "{case}");
        }
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_word_new_stands_only_above_messages_that_came_while_nobody_read() {
    let stage = Stage::new();
    // The result must not depend on the keys of an earlier test.
    screen::press(&["shift"]);
    stage.answer((SEEN - 99..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    stage.wait("the focus", |window| window.frame.is_active());
    frames(&stage.window.frame, 5);
    stage.say(SEEN + 1);
    assert_eq!(stage.first_new(), None, "the user reads here");

    let other = gtk::Window::new();
    other.present();
    stage.wait("another window", |window| !window.frame.is_active());
    stage.say(SEEN + 2);
    stage.say(SEEN + 3);
    assert_eq!(stage.first_new(), Some(SEEN + 2));

    other.destroy();
    frames(&stage.window.frame, 5);
    screen::focus_window();
    stage.wait("the focus", |window| window.frame.is_active());
    stage.say(SEEN + 4);
    assert_eq!(stage.first_new(), Some(SEEN + 2), "the place stays until the user leaves the chat");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_focus_stays_in_the_list_when_a_chat_comes_or_goes() {
    let stage = Stage::new();
    let focused = |window: &Window| {
        let focus = window.card.view.root().and_then(|root| root.focus())?;
        focus.downcast::<gtk::ListBoxRow>().ok()
    };
    stage.window.sidebar.focus();
    let row = focused(&stage.window).unwrap();
    let network = || "Test".to_owned();
    stage.tell(Notice::Chat { network: network(), chat: chat("beth") });
    let same = focused(&stage.window).unwrap();
    assert!(same != row && same.is_selected(), "a new row for the same chat");
    // The open chat can close too, and then the next one has the focus.
    stage.tell(Notice::ChatClosed { network: network(), chat: "#fedora".to_owned() });
    assert!(focused(&stage.window).is_some_and(|row| row.is_selected()));
}

#[gtk::test]
#[ignore = "needs a display"]
fn folded_people_do_not_hide_what_came_before() {
    let stage = Stage::new();
    // The history has 60 messages, and then 3,000 people who come.
    let first = SEEN - 3_059;
    let history = |id: i64| line(id, if id < first + 60 { Kind::Message } else { Kind::Join });
    let mut requests = 0;
    let end = Instant::now() + LIMIT;
    loop {
        frames(&stage.window.frame, 1);
        if let Some((before, limit)) = stage.wanted() {
            requests += 1;
            let before = before.unwrap_or(SEEN + 1);
            let start = first.max(before - i64::from(limit));
            stage.answer((start..before).map(history).collect(), start > first);
        }
        let rows = stage.window.rows.borrow();
        let count = rows.list().iter().filter(|row| matches!(row, Row::Message { .. })).count();
        if count == 60 {
            break;
        }
        assert!(Instant::now() < end, "{requests} requests, and {count} messages are there");
    }
    assert!(requests <= 5, "{requests} requests");
}

#[gtk::test]
#[ignore = "needs a display"]
fn many_messages_at_once_need_few_updates() {
    let stage = Stage::new();
    stage.answer((SEEN - 999..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    frames(&stage.window.frame, 5);
    let updates = stage.flood((SEEN + 1..=SEEN + 2_000).map(Stage::message));
    // A computer of this test can be slow, but it takes more than four messages together.
    assert!(updates <= 500, "{updates} updates");
    let last = |window: &Window| window.conversation.last_visible() == Some(SEEN + 2_000);
    stage.wait("the last message", last);

    // The server has the waiting messages now.
    let sent = |id| {
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        let line = Line { is_own: true, ..line(id, Kind::Message) };
        Notice::LineChanged { network, chat, line }
    };
    let updates = stage.flood((SEEN + 1_901..=SEEN + 2_000).map(sent));
    assert!(updates <= 25, "{updates} updates");
    stage.wait("the last message", last);
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_stopped_background_part_has_a_button_until_it_runs_again() {
    let stage = Stage::new();
    let banner = &stage.window.status.banner;
    stage.window.handle(Event::Stopped);
    assert!(banner.is_revealed());
    assert_eq!(banner.button_label().as_deref(), Some("Restart"));
    let networks = stage.window.model.borrow().networks.clone();
    let hello = Notice::Hello {
        version: halfop_link::VERSION,
        program: "Halfop".to_owned(),
        is_replaced: false,
        crashes_often: false,
    };
    stage.tell(hello);
    stage.tell(Notice::Networks { networks });
    assert!(!banner.is_revealed());
}

/// The empty end of a row belongs to the row, so a click there counts too.
#[gtk::test]
#[ignore = "needs a display"]
fn each_row_reacts_over_its_whole_width() {
    let stage = Stage::new();
    let frame = &stage.window.frame;
    let member = |nick: &str| Member { nick: nick.to_owned(), ..Member::default() };
    let members = ["ada", "beth", "carl"].map(member).to_vec();
    let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
    stage.tell(Notice::Members { network, chat, members });
    stage.window.header.people.set_active(true);
    frames(frame, 30);
    let lists: [&gtk::Widget; 2] =
        [stage.window.sidebar.view.upcast_ref(), stage.window.members.view.upcast_ref()];
    for list in lists {
        let mut rows: Vec<gtk::Widget> = Vec::new();
        collect(list, &mut rows);
        rows.retain(|row| row.css_name() == "row" && row.is_mapped());
        assert!(rows.len() > 1, "{} rows", rows.len());
        for row in rows {
            let bounds = row.compute_bounds(frame).unwrap();
            let (right, middle) =
                (bounds.x() + bounds.width() - 3.0, bounds.y() + bounds.height() / 2.0);
            let end = frame.pick(right.into(), middle.into(), gtk::PickFlags::DEFAULT).unwrap();
            assert!(end == row || end.is_ancestor(&row), "{:?} is above the row", end.css_name());
        }
    }
}
