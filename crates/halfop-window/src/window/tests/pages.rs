//! Tests of the pages for mentions and saved messages.

use gtk::gdk::{Key, ModifierType};
use halfop_link::{Hit, Query, Term};

use super::*;
use crate::message::Deed;
use crate::page::Subject as Shown;
use crate::sidebar;

/// A message that mentions the user.
fn mention(id: i64) -> Line {
    Line { is_mention: true, ..line(id, Kind::Message) }
}

fn hit(chat: &str, line: Line) -> Hit {
    Hit { network: "Test".to_owned(), chat: chat.to_owned(), line, before: None, after: None }
}

impl Stage {
    /// Answers the searches of the window, each with the next hits, and returns what they look for.
    fn find(&self, answers: &[&[Hit]]) -> Vec<Query> {
        let mut queries = Vec::new();
        for hits in answers {
            let search = self.asked().into_iter().find_map(|request| match request {
                Request::Search { number, query, .. } => Some((number, query)),
                _ => None,
            });
            let (number, query) = search.expect("a search");
            queries.push(query);
            self.tell(Notice::Found { number, hits: hits.to_vec(), next: None });
        }
        frames(&self.window.frame, 5);
        queries
    }

    /// The visible texts of a page.
    fn texts(&self, page: Shown) -> Vec<String> {
        fn labels(widget: &gtk::Widget, texts: &mut Vec<String>) {
            if !widget.is_mapped() {
                return;
            }
            if let Some(label) = widget.downcast_ref::<gtk::Label>() {
                texts.push(label.text().into());
                return;
            }
            let children = std::iter::successors(widget.first_child(), WidgetExt::next_sibling);
            children.for_each(|child| labels(&child, texts));
        }
        let mut texts = Vec::new();
        labels(self.window.page_of(page).view.upcast_ref(), &mut texts);
        texts
    }

    fn read_to(&self, seen: i64, mentions: u32) {
        let chat = Chat { seen, unread: mentions, mentions, ..chat("#fedora") };
        self.tell(Notice::Chat { network: "Test".to_owned(), chat });
        frames(&self.window.frame, 5);
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_mentions_follow_what_the_user_reads() {
    let stage = Stage::new();
    stage.answer((SEEN - 9..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    stage.read_to(SEEN, 1);
    assert_eq!(stage.window.unread_mentions(), 1);
    stage.asked();
    stage.window.open_page(sidebar::Page::Mentions);
    let (above, below) = (line(SEEN + 1, Kind::Message), line(SEEN + 3, Kind::Message));
    let new = Hit { before: Some(above), after: Some(below), ..hit("#fedora", mention(SEEN + 2)) };
    let queries = stage.find(&[&[new], &[hit("#fedora", mention(SEEN - 5))]]);
    assert_eq!(queries[0].wanted, [Term::Mention, Term::Unread]);
    assert_eq!(queries[1].excluded, [Term::Unread, Term::Private]);
    let texts = stage.texts(Shown::Mentions);
    let place = |id: i64| {
        let text = format!("This is message {id}");
        texts.iter().position(|other| *other == text).unwrap_or_else(|| panic!("{id}: {texts:?}"))
    };
    assert!(place(SEEN + 1) < place(SEEN + 2) && place(SEEN + 2) < place(SEEN + 3));
    assert!(place(SEEN + 3) < place(SEEN - 5), "read ones stand below: {texts:?}");
    assert!(!stage.window.can_read_chat(), "the chat is hidden");
    assert_eq!(
        stage.window.header.bar.root().and_downcast::<gtk::Window>().unwrap().title(),
        Some("Mentions – Halfop".into())
    );

    // A new mention arrives, and the user reads all of them in another window.
    let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
    stage.tell(Notice::Line { network, chat, line: mention(SEEN + 4) });
    let queries = stage.find(&[&[hit("#fedora", mention(SEEN + 4))]]);
    assert_eq!(queries[0].wanted, [Term::Mention, Term::Unread]);
    let quiet = || stage.window.mentions.old_count();
    assert_eq!(quiet(), 1);
    stage.read_to(SEEN + 4, 0);
    assert_eq!(quiet(), 3);
    assert_eq!(stage.window.unread_mentions(), 0);
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_page_stands_in_the_place_of_the_chat_until_the_user_opens_one() {
    let stage = Stage::new();
    stage.answer((SEEN - 9..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    let window = &stage.window;
    let is_open = |page| window.page_of(page).view.is_mapped();
    stage.asked();
    window.open_page(sidebar::Page::Saved);
    assert_eq!(stage.find(&[&[]])[0].wanted, [Term::Saved]);
    assert!(is_open(Shown::Saved) && !window.conversation.column.is_mapped());
    assert!(stage.texts(Shown::Saved).contains(&"No Saved Messages".to_owned()));
    window.open_page(sidebar::Page::Mentions);
    stage.find(&[&[], &[]]);
    assert!(is_open(Shown::Mentions) && !is_open(Shown::Saved));

    // The search looks at the messages of the page, and leads back to it.
    window.header.search.set_active(true);
    let queries = stage.find(&[&[]]);
    assert_eq!((&queries[0].wanted[..], &queries[0].place), (&[Term::Mention][..], &None));
    stage.tell(Stage::message(SEEN + 1));
    let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
    stage.tell(Notice::Line { network, chat, line: mention(SEEN + 2) });
    let asks = stage.asked().iter().any(|request| matches!(request, Request::Search { .. }));
    assert!(!asks, "that would end the search of the user");
    window.header.search.set_active(false);
    stage.find(&[&[], &[]]);
    assert!(is_open(Shown::Mentions));

    // The background part starts again, and the page stays.
    let networks = window.model.borrow().networks.clone();
    stage.tell(Notice::Networks { networks });
    stage.find(&[&[], &[]]);
    assert!(is_open(Shown::Mentions) && window.model.borrow().open.is_some());

    // The chat behind the page opens too, although it is the open one.
    let place = window.place_in(Pane::Chat).unwrap();
    window.start_chat(place, None);
    assert!(!is_open(Shown::Mentions) && window.conversation.column.is_mapped());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_click_on_a_mention_opens_its_place() {
    let stage = Stage::new();
    stage.asked();
    stage.window.open_page(sidebar::Page::Mentions);
    stage.find(&[&[], &[hit("#gtk", mention(7)), hit("#gtk", mention(5))]]);
    stage.window.mentions.open_nth(1);
    assert_eq!(stage.window.shown_page.get(), None);
    assert_eq!(stage.window.place_in(Pane::Chat).unwrap().chat, "#gtk");
    let around = stage.asked().into_iter().any(|request| match request {
        Request::Around { chat, line, .. } => chat == "#gtk" && line == 5,
        _ => false,
    });
    assert!(around, "the window goes to the message");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_saved_message_gets_a_note_and_comes_back() {
    let stage = Stage::new();
    let window = &stage.window;
    stage.answer((SEEN - 9..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    stage.asked();
    let place = window.place_in(Pane::Chat).unwrap();
    let save = |note: &str| Request::Save {
        network: "Test".to_owned(),
        chat: "#fedora".to_owned(),
        line: SEEN,
        note: note.to_owned(),
    };
    window.act(Pane::Chat, Deed::Save, &[line(SEEN, Kind::Message)]);
    assert_eq!(stage.asked(), [save("")]);
    let saved = Line { note: Some("for the report".to_owned()), ..line(SEEN, Kind::Message) };

    window.act_in(place.clone(), Deed::Note, std::slice::from_ref(&saved)).unwrap();
    frames(&window.frame, 20);
    let dialog = window.frame.visible_dialog().and_downcast::<adw::AlertDialog>().unwrap();
    let entry: adw::EntryRow = find(&dialog.extra_child().unwrap()).unwrap();
    assert_eq!(entry.text(), "for the report");
    let focus = dialog.root().and_then(|root| root.focus()).unwrap();
    assert!(focus.is_ancestor(&entry), "the user can write at once, but {focus:?} has the focus");
    entry.set_text("done");
    dialog.default_widget().unwrap().activate();
    frames(&window.frame, 20);
    assert_eq!(stage.asked(), [save("done")]);

    // The page shows the note, and a message goes from the list at once.
    window.open_page(sidebar::Page::Saved);
    stage.find(&[&[hit("#fedora", saved.clone())]]);
    assert!(stage.texts(Shown::Saved).contains(&"for the report".to_owned()));
    window.saved.focus();
    frames(&window.frame, 5);
    assert!(window.saved.press_key(Key::s, ModifierType::CONTROL_MASK));
    frames(&window.frame, 20);
    assert!(window.frame.visible_dialog().is_some(), "Ctrl+S opens the note of a saved message");
    window.frame.visible_dialog().unwrap().force_close();
    let changed = |line: Line| {
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        stage.tell(Notice::LineChanged { network, chat, line });
        frames(&window.frame, 5);
    };
    // Its author deleted the text.
    let kind = Kind::Deleted { by: saved.nick.clone() };
    changed(Line { kind, text: String::new(), ..saved.clone() });
    let texts = stage.texts(Shown::Saved);
    assert!(texts.contains(&"for the report".to_owned()), "{texts:?}");
    assert!(texts.iter().any(|text| text.ends_with("deleted a message")), "{texts:?}");
    changed(line(SEEN, Kind::Message));
    assert!(stage.texts(Shown::Saved).contains(&"No Saved Messages".to_owned()));
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_keyboard_goes_from_an_empty_page_to_the_first_message() {
    let stage = Stage::new();
    let page = &stage.window.saved;
    stage.asked();
    stage.window.open_page(sidebar::Page::Saved);
    stage.window.enter_chat();
    stage.find(&[&[]]);
    let saved = Line { note: Some(String::new()), ..line(SEEN, Kind::Message) };
    let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
    stage.tell(Notice::LineChanged { network, chat, line: saved });
    frames(&stage.window.frame, 5);
    assert!(page.press_key(Key::s, ModifierType::CONTROL_MASK), "the first message has the focus");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_page_of_the_requests_and_that_of_the_mentions_replace_each_other() {
    let stage = Stage::new();
    let window = &stage.window;
    let request = Some(Line { nick: "cleo".to_owned(), ..line(SEEN + 1, Kind::Message) });
    let chat = Chat { unread: 1, request, ..chat("cleo") };
    stage.tell(Notice::Chat { network: "Test".to_owned(), chat });
    let state = || {
        let mentions = window.page_of(Shown::Mentions).view.is_mapped();
        let page = window.current_page();
        let title = window.frame.title().unwrap();
        (page, mentions, window.requests.view.is_mapped(), title.to_string())
    };
    let (mentions, requests) = (sidebar::Page::Mentions, sidebar::Page::Requests);
    let is_mentions = (Some(mentions), true, false, "Mentions – Halfop".to_owned());
    let is_requests = (Some(requests), false, true, "Requests – Halfop".to_owned());
    window.with_list(|content| assert_eq!(content.pages, [(requests, 1), (mentions, 0)]));

    window.open_page(requests);
    frames(&window.frame, 5);
    assert_eq!(state(), is_requests);
    window.open_page(mentions);
    frames(&window.frame, 5);
    assert_eq!(state(), is_mentions);
    assert_eq!(window.place_in(Pane::Chat).unwrap().chat, "#fedora", "it waits behind the page");
    assert!(window.header.search.is_visible());
    // News do not take the user from one page to the other.
    let networks = window.model.borrow().networks.clone();
    stage.tell(Notice::Networks { networks });
    assert_eq!(state(), is_mentions);
    window.open_page(requests);
    frames(&window.frame, 5);
    assert_eq!(state(), is_requests);
    window.enter_chat();
    assert!(window.requests.rows.borrow()[0].has_focus());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_page_forgets_the_messages_of_an_ignored_person() {
    let stage = Stage::new();
    stage.answer((SEEN - 9..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    stage.asked();
    stage.window.open_page(sidebar::Page::Saved);
    let saved = Line { note: Some(String::new()), ..line(SEEN - 5, Kind::Message) };
    stage.find(&[&[hit("#fedora", saved)]]);
    let shows = || {
        let text = format!("This is message {}", SEEN - 5);
        stage.texts(Shown::Saved).contains(&text)
    };
    assert!(shows());
    stage.tell(Notice::LinesChanged { network: "Test".to_owned() });
    assert_eq!(stage.find(&[&[]])[0].wanted, [Term::Saved]);
    assert!(!shows());
}
