//! The main window.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};
use halfop_link::{Request, State};

use crate::field::Field;
use crate::header::Header;
use crate::jump::{self, Jump};
use crate::link::{self, Event, Link};
use crate::lists::{self, List, after_layout};
use crate::login;
use crate::memory::{self, Memory};
use crate::model::{Background, Change, Model, Place};
use crate::rows::{Clock, rows};
use crate::setup::{self, Setup};
use crate::sidebar::{self, Sidebar};
use crate::status::{StatusBanner, StatusPage};

/// The distance to the end, in pixels, at which the user still reads the newest messages.
const NEAR: f64 = 24.0;
/// A window without content appears only when the background part takes longer than this.
const START_PAUSE: Duration = Duration::from_secs(1);
/// A new background part that needs longer than this has a problem.
const RESTART_LIMIT: Duration = Duration::from_secs(8);
/// The number of chats that a jump offers in the order of their use.
const MOST_CHATS: usize = 20;

pub struct Window {
    pub frame: adw::ApplicationWindow,
    link: Link,
    model: RefCell<Model>,
    clock: RefCell<Clock>,
    toasts: adw::ToastOverlay,
    pages: gtk::Stack,
    split: adw::NavigationSplitView,
    side: adw::OverlaySplitView,
    sidebar: Sidebar,
    status: StatusBanner,
    /// The page for a problem while there are no chats.
    blank: StatusPage,
    header: Header,
    messages: List,
    scroll: gtk::ScrolledWindow,
    /// Stands in place of the messages while there are none.
    empty: gtk::Label,
    members: lists::Members,
    field: Field,
    setup: Setup,
    /// The form for a further network, while it is open.
    dialog: RefCell<Option<(adw::Dialog, Setup)>>,
    /// The list follows new messages.
    follows: Cell<bool>,
    background: Cell<Background>,
    /// When the user replaced the background part. It is away for a moment.
    restart: Cell<Option<Instant>>,
    memory: RefCell<Memory>,
    /// The chats that the user had open, with the latest first.
    last: RefCell<Vec<Place>>,
    /// The current page. There is none before the first answer of the background part.
    page: Cell<Option<Page>>,
    /// The user has asked for the window.
    is_wanted: Cell<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Blank,
    Setup,
    Chats,
}

impl Window {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let (events, receiver) = async_channel::unbounded();
        let link = Link::open(events);
        let window = Rc::new_cyclic(|weak: &Weak<Self>| Self::build(app, link, weak));
        window.connect();
        let weak = Rc::downgrade(&window);
        glib::spawn_future_local(async move {
            while let Ok(event) = receiver.recv().await {
                let Some(window) = weak.upgrade() else { break };
                window.handle(event);
            }
        });
        window
    }

    fn build(app: &adw::Application, link: Link, weak: &Weak<Self>) -> Self {
        let sidebar = Self::sidebar(weak);
        let clicked = weak.clone();
        let layout = lists::Layout::default();
        let messages = lists::messages(&layout, move |first| {
            if let Some(window) = clicked.upgrade() {
                window.toggle_people(first);
            }
        });
        let members = Self::members(weak);
        let sender = link.clone();
        let setup = Setup::new(move |request| sender.send(request));
        setup.explain();

        let scroll = conversation(&messages.view);
        let empty = gtk::Label::builder()
            .label(gettext("No messages yet"))
            .css_classes(["empty", "quiet"])
            .visible(false)
            .build();
        let typed = weak.clone();
        let field = Field::new(move || {
            if let Some(window) = typed.upgrade() {
                window.send_text();
            }
        });
        let press = |weak: &Weak<Self>| {
            let weak = weak.clone();
            move || {
                if let Some(window) = weak.upgrade() {
                    window.press_status();
                }
            }
        };
        let (status, blank) = (StatusBanner::new(press(weak)), StatusPage::new(press(weak)));
        blank.show(None, &gettext("Starting…"), None);
        let side = adw::OverlaySplitView::builder()
            .sidebar_position(gtk::PackType::End)
            .min_sidebar_width(150.0)
            .max_sidebar_width(200.0)
            .sidebar_width_fraction(0.2)
            .content(&chat_column(&scroll, &empty, &field.area))
            .sidebar(&scrolled(&members.view))
            .build();
        let header = Header::new();
        let memory = Memory::of_user();
        header.people.set_active(memory.shows_members);
        let chat_view = toolbar_view(&[header.bar.upcast_ref(), status.0.upcast_ref()], &side);
        let list_view = toolbar_view(&[menu_bar().upcast_ref()], &scrolled(&sidebar.list));
        let split = list_and_chat(&list_view, &chat_view);
        let pages = page_stack(&blank.page, &setup.form.page, &split);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&pages));
        let frame = adw::ApplicationWindow::builder()
            .application(app)
            .title("Halfop")
            .width_request(360)
            .height_request(240)
            .content(&toasts)
            .build();
        add_breakpoints(&frame, &split, &side, &header.people, &layout);

        Self {
            frame,
            link,
            model: RefCell::default(),
            clock: RefCell::new(Clock { zone: glib::TimeZone::local(), has_24_hours: true }),
            toasts,
            pages,
            split,
            side,
            sidebar,
            status,
            blank,
            header,
            messages,
            scroll,
            empty,
            members,
            field,
            setup,
            dialog: RefCell::default(),
            follows: Cell::new(true),
            background: Cell::default(),
            restart: Cell::default(),
            last: RefCell::default(),
            memory: RefCell::new(memory),
            page: Cell::new(None),
            is_wanted: Cell::new(false),
        }
    }

    fn sidebar(weak: &Weak<Self>) -> Sidebar {
        let (selected, entered, folded) = (weak.clone(), weak.clone(), weak.clone());
        Sidebar::new(
            move |place| {
                if let Some(window) = selected.upgrade() {
                    window.start_chat(place);
                }
            },
            move || {
                if let Some(window) = entered.upgrade() {
                    window.enter_chat();
                }
            },
            move |network| {
                if let Some(window) = folded.upgrade() {
                    window.fold(|memory| &mut memory.folded_networks, network);
                    window.show_chats();
                }
            },
        )
    }

    fn members(weak: &Weak<Self>) -> lists::Members {
        let clicked = weak.clone();
        lists::members(move |role| {
            if let Some(window) = clicked.upgrade() {
                window.fold(|memory| &mut memory.folded_roles, role);
                window.show_members();
            }
        })
    }

    fn connect(self: &Rc<Self>) {
        self.follow_clock();
        // The form shows more fields for some choices, and the window grows with it.
        let weak = Rc::downgrade(self);
        self.setup.connect_resized(move || {
            if let Some(window) = weak.upgrade()
                && window.page.get() == Some(Page::Setup)
            {
                window.fit_form();
            }
        });
        let weak = Rc::downgrade(self);
        self.scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(window) = weak.upgrade() {
                window.scrolled();
            }
        });
        let weak = Rc::downgrade(self);
        self.frame.connect_is_active_notify(move |_| {
            if let Some(window) = weak.upgrade() {
                window.see();
            }
        });
        let weak = Rc::downgrade(self);
        self.header.people.connect_toggled(move |_| {
            if let Some(window) = weak.upgrade() {
                window.show_side();
                window.remember_side();
            }
        });
        // A narrow window shows the members above the chat, and a click beside them closes them.
        let weak = Rc::downgrade(self);
        self.side.connect_show_sidebar_notify(move |side| {
            if let Some(window) = weak.upgrade()
                && window.header.people.is_visible()
            {
                window.header.people.set_active(side.shows_sidebar());
            }
        });

        let action = |name: &str, run: fn(&Rc<Self>)| {
            let weak = Rc::downgrade(self);
            let action = gio::ActionEntry::builder(name)
                .activate(move |_: &adw::ApplicationWindow, _, _| {
                    if let Some(window) = weak.upgrade() {
                        run(&window);
                    }
                })
                .build();
            self.frame.add_action_entries([action]);
        };
        action("add-network", Self::add_network);
        action("jump", Self::jump);
        action("next-chat", |window| window.step(1));
        action("previous-chat", |window| window.step(-1));
        action("members", |window| {
            let people = &window.header.people;
            people.set_active(!people.is_active());
        });
        action("close", |window| window.frame.close());
    }

    /// Follows the setting of the desktop for 12 or 24 hours.
    fn follow_clock(self: &Rc<Self>) {
        const SCHEMA: &str = "org.gnome.desktop.interface";
        let is_known = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup(SCHEMA, true))
            .is_some_and(|schema| schema.has_key("clock-format"));
        if !is_known {
            return;
        }
        let settings = gio::Settings::new(SCHEMA);
        let weak = Rc::downgrade(self);
        let read = move |settings: &gio::Settings| {
            let Some(window) = weak.upgrade() else { return };
            let has_24_hours = settings.string("clock-format") != "12h";
            window.clock.borrow_mut().has_24_hours = has_24_hours;
            if has_24_hours {
                window.messages.view.remove_css_class("twelve");
            } else {
                window.messages.view.add_css_class("twelve");
            }
            window.show_lines();
        };
        read(&settings);
        // The settings live as long as their handler, which holds them.
        let keep = settings.clone();
        settings.connect_changed(Some("clock-format"), move |_, _| read(&keep));
    }

    /// Shows the window as soon as it has something to say.
    pub fn present(self: &Rc<Self>) {
        self.is_wanted.set(true);
        if self.page.get().is_some() {
            self.frame.present();
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(START_PAUSE, move || {
            if let Some(window) = weak.upgrade()
                && window.page.get().is_none()
            {
                window.show_page(Page::Blank);
            }
        });
    }

    /// The form has a small window, and the chats have a large one.
    fn show_page(&self, page: Page) {
        if self.page.replace(Some(page)) == Some(page) {
            return;
        }
        match page {
            Page::Blank => {
                self.pages.set_visible_child_name("blank");
                // The page can scroll, so it does not ask for the height that shows its button.
                self.frame.set_default_size(setup::WIDTH, 420);
            }
            Page::Setup => {
                self.pages.set_visible_child_name("setup");
                self.fit_form();
            }
            Page::Chats => {
                self.pages.set_visible_child_name("chats");
                self.frame.set_default_size(1000, 680);
                self.field.focus();
            }
        }
        if self.is_wanted.get() {
            self.frame.present();
        }
    }

    /// Gives the window the height of the form.
    fn fit_form(&self) {
        let height = self.pages.measure(gtk::Orientation::Vertical, setup::WIDTH).1;
        self.frame.set_default_size(setup::WIDTH, height + self.setup.form.missing_height());
    }

    fn handle(self: &Rc<Self>, event: Event) {
        match event {
            Event::Notice(notice) => {
                let now = glib::real_time() / 1000;
                let change = self.model.borrow_mut().apply(notice, now);
                match change {
                    Some(Change::Background(background)) => self.meet(background),
                    Some(Change::Networks) => {
                        self.open_again();
                        self.show_sidebar();
                    }
                    Some(Change::Sidebar) => self.show_sidebar(),
                    Some(Change::Lines) => self.show_lines(),
                    Some(Change::OlderLines) => self.show_older_lines(),
                    Some(Change::Members) => self.show_members(),
                    Some(Change::Open(place)) => {
                        // A person who writes stays where they are.
                        if self.field.text().trim().is_empty() {
                            self.start_chat(place);
                            self.enter_chat();
                            self.show_sidebar();
                        }
                    }
                    Some(Change::Problem(text)) => self.show_problem(&text),
                    None => {}
                }
            }
            Event::Lost(reason) => {
                if self.is_restarting() || self.background.get() == Background::Foreign {
                    return;
                }
                let text = gettext("Halfop does not run in the background: {reason}");
                self.explain(
                    Some("dialog-warning-symbolic"),
                    &text.replace("{reason}", &reason),
                    None,
                );
            }
        }
    }

    /// Takes note of the program that answers in the background.
    fn meet(&self, background: Background) {
        if background == Background::Foreign {
            // The old program needs a moment to end.
            if self.is_restarting() {
                return;
            }
        } else {
            self.restart.take();
        }
        self.background.set(background);
        self.show_status();
    }

    fn is_restarting(&self) -> bool {
        self.restart.get().is_some_and(|start| start.elapsed() < RESTART_LIMIT)
    }

    /// Shows a problem above the chat, or in a page of its own while there are no chats.
    fn explain(&self, icon: Option<&str>, text: &str, action: Option<&str>) {
        if self.model.borrow().networks.is_empty() {
            self.blank.show(icon, text, action);
            self.show_page(Page::Blank);
        } else {
            self.status.show(text, action);
        }
    }

    fn show_problem(&self, text: &str) {
        let dialog = self.dialog.borrow();
        let forms = dialog.iter().map(|(_, setup)| setup).chain([&self.setup]);
        for setup in forms {
            if setup.sent().is_some() {
                setup.show_problem(text);
                return;
            }
        }
        self.toasts.add_toast(adw::Toast::builder().title(text).use_markup(false).build());
    }

    fn show_sidebar(self: &Rc<Self>) {
        self.finish_setup();
        let has_networks = !self.model.borrow().networks.is_empty();
        self.show_page(if has_networks { Page::Chats } else { Page::Setup });
        if has_networks && self.model.borrow().open.is_none() {
            self.open_first();
        }
        self.show_chats();
        self.show_header();
        self.show_status();
    }

    fn show_chats(&self) {
        let model = self.model.borrow();
        let open = model.open.as_ref().map(|open| &open.place);
        self.sidebar.show(&model.networks, open, &self.memory.borrow().folded_networks);
    }

    /// Hides a part of a list or shows it again, and remembers that.
    fn fold(&self, part: impl Fn(&mut Memory) -> &mut BTreeSet<String>, name: &str) {
        let mut memory = self.memory.borrow_mut();
        memory::toggle(part(&mut memory), name);
        save(&memory);
    }

    /// Asks a new background part for the content of the open chat.
    fn open_again(&self) {
        let place = self.model.borrow().open.as_ref().map(|open| open.place.clone());
        let Some(place) = place else { return };
        self.model.borrow_mut().open = None;
        self.start_chat(place);
    }

    /// Closes the form once the background part has its network.
    fn finish_setup(&self) {
        let is_there = |setup: &Setup| {
            setup.sent().is_some_and(|name| self.model.borrow().network(&name).is_some())
        };
        if is_there(&self.setup) {
            self.setup.reset();
        }
        let dialog = self.dialog.borrow_mut().take_if(|(_, setup)| is_there(setup));
        if let Some((dialog, _)) = dialog {
            dialog.close();
        }
    }

    /// Opens the first channel, or the page of the network while no channel is there.
    fn open_first(self: &Rc<Self>) {
        let place = {
            let model = self.model.borrow();
            let is_page = |place: &Place| place.chat.is_empty();
            model.places().find(|place| !is_page(place)).or_else(|| model.places().next())
        };
        if let Some(place) = place {
            self.start_chat(place);
        }
    }

    /// Moves from the list to the open chat, which has a page of its own in a narrow window.
    fn enter_chat(&self) {
        self.split.set_show_content(true);
        self.field.focus();
    }

    fn start_chat(&self, place: Place) {
        if self.model.borrow().open.as_ref().is_some_and(|open| open.place == place) {
            return;
        }
        self.remember_chat();
        let requests = self.model.borrow_mut().open(place);
        for request in requests {
            self.link.send(request);
        }
        self.follows.set(true);
        self.show_lines();
        self.show_members();
        self.show_chats();
        self.show_header();
        self.show_status();
    }

    /// The next jump offers the chat that the user leaves now.
    fn remember_chat(&self) {
        let Some(place) = self.model.borrow().open.as_ref().map(|open| open.place.clone()) else {
            return;
        };
        let mut last = self.last.borrow_mut();
        last.retain(|other| *other != place);
        last.insert(0, place);
        last.truncate(MOST_CHATS);
    }

    /// Shows the list that goes to a chat by a part of its name.
    fn jump(self: &Rc<Self>) {
        if self.model.borrow().networks.is_empty() || self.frame.visible_dialog().is_some() {
            return;
        }
        let (one, other) = (Rc::downgrade(self), Rc::downgrade(self));
        let search = move |text: &str| {
            let Some(window) = one.upgrade() else { return Vec::new() };
            let model = window.model.borrow();
            let places = jump::find(&model, text, &window.last.borrow());
            let new = jump::to_join(&model, text, places.is_empty());
            let row = |place| Some((jump::row(&model, &place)?, place));
            let known = places.into_iter().filter_map(row);
            let new = new.into_iter().map(|place| (jump::row_to_join(&place), place));
            known.chain(new).map(|(row, place)| (place, row)).collect()
        };
        let jump = Jump::new(search, move |place| {
            let Some(window) = other.upgrade() else { return };
            if window.model.borrow().chat(&place).is_some() {
                window.start_chat(place);
                window.enter_chat();
            } else {
                // The channel opens once the user is in it.
                window.link.send(Request::Join { network: place.network, channel: place.chat });
            }
        });
        jump.dialog.present(Some(&self.frame));
        // The list lives as long as its dialog.
        let keep = RefCell::new(Some(Rc::clone(&jump)));
        jump.dialog.connect_closed(move |_| drop(keep.take()));
    }

    fn step(&self, by: isize) {
        let place = {
            let model = self.model.borrow();
            let open = model.open.as_ref().map(|open| &open.place);
            let folded = &self.memory.borrow().folded_networks;
            let is_shown = |place: &Place| {
                let chat = model.chat(place);
                chat.is_some_and(|chat| sidebar::is_shown(&place.network, chat, open, folded))
            };
            let places: Vec<_> = model.places().filter(is_shown).collect();
            let index = places.iter().position(|place| Some(place) == open);
            index
                .and_then(|index| index.checked_add_signed(by))
                .and_then(|index| places.get(index).cloned())
        };
        if let Some(place) = place {
            self.start_chat(place);
            self.enter_chat();
        }
    }

    fn show_header(&self) {
        let model = self.model.borrow();
        let Some(place) = model.open.as_ref().map(|open| &open.place) else { return };
        let chat = model.chat(place);
        let name = if place.chat.is_empty() { &place.network } else { &place.chat };
        self.frame.set_title(Some(&format!("{name} – Halfop")));
        self.header.show(name, chat.map_or("", |chat| &chat.topic));
        let hint = if place.chat.is_empty() {
            gettext("Command, such as /join #fedora")
        } else {
            gettext("Message {chat}").replace("{chat}", name)
        };
        let nick = model.network(&place.network).map_or("", |network| &network.nick);
        self.field.set_chat(&hint, nick);
    }

    fn show_status(&self) {
        let (old, restart) = (
            gettext("Halfop was updated, but its old version still runs"),
            Some(gettext("Restart")),
        );
        if self.background.get() == Background::Foreign {
            if self.restart.get().is_some() {
                // The program on the disk is the wrong one too, so another restart changes nothing.
                let text = gettext("The parts of Halfop do not fit together. Install it again.");
                self.explain(Some("dialog-warning-symbolic"), &text, None);
            } else {
                let icon = Some("software-update-available-symbolic");
                self.explain(icon, &old, restart.as_deref());
            }
            return;
        }
        let model = self.model.borrow();
        let network = model.open.as_ref().and_then(|open| model.network(&open.place.network));
        let Some(network) = network else {
            self.status.hide();
            return;
        };
        let connect = gettext("Connect");
        let (text, button) = match &network.state {
            // A lost connection is more urgent than an update.
            State::Online if self.background.get() == Background::Old => (old, restart),
            State::Online => (String::new(), None),
            State::Offline => (gettext("Not connected"), Some(connect)),
            State::Connecting => (gettext("Connecting…"), None),
            State::Waiting { reason, .. } => {
                let text = gettext("{reason}. Halfop tries again soon.");
                (text.replace("{reason}", reason), Some(connect))
            }
            State::Refused { reason } => {
                let text = gettext("The server refused the login: {reason}");
                // Another attempt with the same password would fail again.
                (text.replace("{reason}", reason), Some(gettext("Log In…")))
            }
        };
        if text.is_empty() {
            self.status.hide();
        } else {
            self.status.show(&text, button.as_deref());
        }
    }

    fn restart_background(&self) {
        self.restart.set(Some(Instant::now()));
        self.explain(None, &gettext("Starting…"), None);
        link::restart();
    }

    fn press_status(&self) {
        if self.background.get() == Background::Foreign {
            self.restart_background();
            return;
        }
        let model = self.model.borrow();
        let network = model.open.as_ref().and_then(|open| model.network(&open.place.network));
        let Some(network) = network else { return };
        if network.state == State::Online {
            self.restart_background();
            return;
        }
        if matches!(network.state, State::Refused { .. }) {
            let link = self.link.clone();
            let account = network.account.as_ref().unwrap_or(&network.nick);
            let dialog = login::dialog(&network.name, account, move |request| link.send(request));
            dialog.present(Some(&self.frame));
        } else {
            self.link.send(Request::Connect { network: network.name.clone() });
        }
    }

    fn show_lines(&self) {
        let rows = {
            let model = self.model.borrow();
            model.open.as_ref().map_or_else(Vec::new, |open| {
                rows(&open.items, Some(open.seen), &open.opened, &self.clock.borrow())
            })
        };
        self.messages.show(&rows);
        let is_ready = self.model.borrow().open.as_ref().is_some_and(|open| open.is_ready);
        self.empty.set_visible(is_ready && rows.is_empty());
        if self.follows.get() {
            self.go_to_end();
        }
        self.see();
    }

    /// Adds lines at the top without a jump of the visible ones.
    fn show_older_lines(self: &Rc<Self>) {
        let adjustment = self.scroll.vadjustment();
        let from_end = adjustment.upper() - adjustment.value();
        self.show_lines();
        let weak = Rc::downgrade(self);
        after_layout(&self.messages.view, move || {
            if let Some(window) = weak.upgrade() {
                let adjustment = window.scroll.vadjustment();
                adjustment.set_value(adjustment.upper() - from_end);
            }
        });
    }

    fn go_to_end(&self) {
        let count = self.messages.len();
        if count > 0 {
            self.messages.view.scroll_to(count - 1, gtk::ListScrollFlags::NONE, None);
        }
    }

    fn scrolled(&self) {
        let adjustment = self.scroll.vadjustment();
        let to_end = adjustment.upper() - adjustment.page_size() - adjustment.value();
        self.follows.set(to_end <= NEAR);
        if adjustment.value() < adjustment.page_size() {
            let request = self.model.borrow_mut().load_older();
            if let Some(request) = request {
                self.link.send(request);
            }
        }
        self.see();
    }

    /// Marks the chat as read when the user can see its end.
    fn see(&self) {
        if self.frame.is_active() && self.follows.get() {
            let request = self.model.borrow_mut().see();
            if let Some(request) = request {
                self.link.send(request);
            }
        }
    }

    fn toggle_people(&self, first: i64) {
        if let Some(open) = &mut self.model.borrow_mut().open
            && !open.opened.remove(&first)
        {
            open.opened.insert(first);
        }
        let follows = self.follows.replace(false);
        self.show_lines();
        self.follows.set(follows);
    }

    fn show_members(&self) {
        let model = self.model.borrow();
        let members = model.open.as_ref().map_or(&[][..], |open| &open.members);
        let network = model.open.as_ref().and_then(|open| model.network(&open.place.network));
        let nick = network.map_or("", |network| &network.nick);
        self.members.show(members, nick, &self.memory.borrow().folded_roles);
        self.header.show_people(members.len());
        self.show_side();
    }

    fn show_side(&self) {
        let has_people = self.header.people.is_visible();
        self.side.set_show_sidebar(has_people && self.header.people.is_active());
    }

    /// A narrow window shows the members only for a moment, so that is no choice for later.
    fn remember_side(&self) {
        let is_active = self.header.people.is_active();
        let mut memory = self.memory.borrow_mut();
        if !self.side.is_collapsed() && memory.shows_members != is_active {
            memory.shows_members = is_active;
            save(&memory);
        }
    }

    fn send_text(&self) {
        let text = self.field.text();
        let model = self.model.borrow();
        let Some(open) = &model.open else { return };
        let mut is_sent = false;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            self.link.send(Request::Say {
                network: open.place.network.clone(),
                chat: open.place.chat.clone(),
                text: line.to_owned(),
            });
            is_sent = true;
        }
        drop(model);
        if is_sent {
            self.field.clear();
            self.follows.set(true);
            self.go_to_end();
        }
    }

    fn add_network(self: &Rc<Self>) {
        if self.dialog.borrow().is_some() || self.model.borrow().networks.is_empty() {
            return;
        }
        let link = self.link.clone();
        let setup = Setup::new(move |request| link.send(request));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&adw::HeaderBar::new());
        view.set_content(Some(&setup.form.page));
        let dialog = adw::Dialog::builder()
            .title(gettext("Add a Network"))
            .content_width(setup::WIDTH)
            .child(&view)
            .build();
        let weak = Rc::downgrade(self);
        dialog.connect_closed(move |_| {
            if let Some(window) = weak.upgrade() {
                window.dialog.take();
            }
        });
        dialog.present(Some(&self.frame));
        self.dialog.replace(Some((dialog, setup)));
    }

    /// Ends the background part too.
    pub fn quit(&self) {
        self.link.send(Request::Quit);
    }
}

/// A full disk costs the user nothing but the look of the next start.
fn save(memory: &Memory) {
    if let Err(error) = memory.save() {
        glib::g_warning!("halfop", "The state of the window was not saved: {error}");
    }
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build()
}

/// The scrolled messages. A short conversation stands directly above the field, as a long one does.
fn conversation(messages: &gtk::ListView) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .vexpand(true)
        .valign(gtk::Align::End)
        .child(messages)
        .build()
}

fn chat_column(messages: &gtk::ScrolledWindow, empty: &gtk::Label, field: &gtk::Box) -> gtk::Box {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["conversation"])
        .build();
    let middle = gtk::Overlay::builder().vexpand(true).child(messages).build();
    middle.add_overlay(empty);
    column.append(&middle);
    column.append(field);
    column
}

fn toolbar_view(bars: &[&gtk::Widget], content: &impl IsA<gtk::Widget>) -> adw::ToolbarView {
    let view = adw::ToolbarView::new();
    for bar in bars {
        view.add_top_bar(*bar);
    }
    view.set_content(Some(content));
    view
}

fn list_and_chat(list: &adw::ToolbarView, chat: &adw::ToolbarView) -> adw::NavigationSplitView {
    adw::NavigationSplitView::builder()
        .min_sidebar_width(180.0)
        .max_sidebar_width(240.0)
        .sidebar_width_fraction(0.22)
        .sidebar(&adw::NavigationPage::new(list, "Halfop"))
        .content(&adw::NavigationPage::new(chat, &gettext("Chat")))
        .build()
}

/// The pages of the window, which are one text, the form for the first network, and the chats.
fn page_stack(
    blank: &adw::StatusPage,
    setup: &adw::PreferencesPage,
    chats: &adw::NavigationSplitView,
) -> gtk::Stack {
    let pages = gtk::Stack::builder().hhomogeneous(false).vhomogeneous(false).build();
    let blank = toolbar_view(&[adw::HeaderBar::new().upcast_ref()], blank);
    pages.add_named(&blank, Some("blank"));
    let title = adw::WindowTitle::new(&gettext("Add a Network"), "");
    let bar = adw::HeaderBar::builder().title_widget(&title).build();
    pages.add_named(&toolbar_view(&[bar.upcast_ref()], setup), Some("setup"));
    pages.add_named(chats, Some("chats"));
    pages
}

fn menu_bar() -> adw::HeaderBar {
    let menu = gio::Menu::new();
    menu.append(Some(&gettext("_Go to a Chat…")), Some("win.jump"));
    menu.append(Some(&gettext("Add a _Network…")), Some("win.add-network"));
    let end = gio::Menu::new();
    end.append(Some(&gettext("_Quit and Disconnect")), Some("app.quit"));
    menu.append_section(None, &end);
    let button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .primary(true)
        .tooltip_text(gettext("Menu (F10)"))
        .build();
    button.update_property(&[gtk::accessible::Property::Label(&gettext("Menu"))]);
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .action_name("win.add-network")
        .tooltip_text(gettext("Add a Network"))
        .build();
    add.update_property(&[gtk::accessible::Property::Label(&gettext("Add a Network"))]);
    let bar = adw::HeaderBar::new();
    bar.pack_start(&add);
    bar.pack_end(&button);
    bar
}

/// A narrow window hides the members first, and then shows either the list or the chat.
fn add_breakpoints(
    frame: &adw::ApplicationWindow,
    split: &adw::NavigationSplitView,
    side: &adw::OverlaySplitView,
    people: &gtk::ToggleButton,
    layout: &lists::Layout,
) {
    let new = |width: f64| {
        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            width,
            adw::LengthUnit::Sp,
        ));
        breakpoint.add_setter(side, "collapsed", Some(&true.to_value()));
        breakpoint.add_setter(people, "active", Some(&false.to_value()));
        breakpoint
    };
    frame.add_breakpoint(new(860.0));
    let narrow = new(600.0);
    narrow.add_setter(split, "collapsed", Some(&true.to_value()));
    let (one, two) = (layout.clone(), layout.clone());
    narrow.connect_apply(move |_| one.set_narrow(true));
    narrow.connect_unapply(move |_| two.set_narrow(false));
    frame.add_breakpoint(narrow);
}
