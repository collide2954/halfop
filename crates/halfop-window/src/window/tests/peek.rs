//! Tests of the card with a chat that stays unread.

use super::*;
use crate::model::Pane;

/// The number of lines in each played chat, of which the last ones are unread.
const LINES: i64 = 60;

fn place(chat: &str) -> Place {
    Place { network: "Test".to_owned(), chat: chat.to_owned() }
}

impl Stage {
    /// A window with an open chat whose lines are there, and with three unread chats.
    fn with_unread() -> Self {
        let stage = Self::new();
        stage.fill("#fedora", SEEN);
        for (name, unread) in [("#gtk", 20), ("#rust", 3), ("beth", 1)] {
            stage.tell_unread(name, unread);
        }
        stage.wait("the focus", |window| window.frame.is_active());
        frames(&stage.window.frame, 5);
        stage.asked();
        stage
    }

    fn tell_unread(&self, name: &str, unread: u32) {
        let chat = Chat { unread, seen: LINES - i64::from(unread), ..chat(name) };
        self.tell(Notice::Chat { network: "Test".to_owned(), chat });
    }

    /// Answers with the newest lines of a chat, up to the last one.
    fn fill(&self, chat: &str, last: i64) {
        let (network, chat) = ("Test".to_owned(), chat.to_owned());
        let lines = (last - LINES + 1..=last).map(|id| line(id, Kind::Message)).collect();
        self.tell(Notice::History { network, chat, lines, has_more: false });
        frames(&self.window.frame, 20);
    }

    /// Opens the card, and gives it its lines.
    fn peek(&self, chat: &str) {
        self.window.peek(place(chat));
        self.fill(chat, LINES);
    }

    /// Everything that the window asked for since the last call.
    fn asked(&self) -> Vec<Request> {
        self.requests.try_iter().collect()
    }

    /// The reports about read lines since the last call.
    fn seen(&self) -> Vec<(String, i64)> {
        let seen = |request| match request {
            Request::Seen { chat, line, .. } => Some((chat, line)),
            _ => None,
        };
        self.requests.try_iter().filter_map(seen).collect()
    }

    fn hear(&self, chat: &str, line: Line) {
        let (network, chat) = ("Test".to_owned(), chat.to_owned());
        self.tell(Notice::Line { network, chat, line });
        frames(&self.window.frame, 5);
    }

    fn peeked(&self) -> Option<String> {
        self.window.place_in(Pane::Peek).map(|place| place.chat)
    }

    fn has_focus(&self, pane: Pane) -> bool {
        let focus = self.window.card.view.root().and_then(|root| root.focus());
        let column = &self.window.talk(pane).0.column;
        focus.is_some_and(|focus| focus.is_ancestor(column))
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_look_into_the_card_marks_nothing_as_read() {
    let stage = Stage::with_unread();
    stage.window.peek(place("#gtk"));
    let asked = stage.asked();
    assert!(
        matches!(&asked[..], [Request::History { chat, before: None, .. }] if chat == "#gtk"),
        "{asked:?}"
    );
    stage.fill("#gtk", LINES);
    let card = &stage.window.card.conversation;
    let first_new = LINES - 19;
    let rows = stage.window.card.rows.borrow().list().to_vec();
    let new = rows.iter().position(|row| *row == Row::Unread).unwrap();
    assert!(matches!(&rows[new + 1], Row::Message { line, .. } if line.id == first_new));
    assert!(card.last_visible().is_some_and(|last| last >= first_new), "it starts there");
    card.go_to_end();
    stage.wait("the end", |window| window.card.conversation.shows_end());
    stage.hear("#gtk", line(LINES + 1, Kind::Message));
    stage.wait("the new line", |window| window.card.conversation.last_visible() == Some(LINES + 1));
    stage.window.close_peek();
    frames(&stage.window.frame, 20);
    assert_eq!(stage.seen(), []);
    assert_eq!(stage.peeked(), None);
}

#[gtk::test]
#[ignore = "needs a display"]
fn nothing_counts_as_read_below_the_card() {
    let stage = Stage::with_unread();
    stage.peek("#gtk");
    stage.hear("#fedora", line(SEEN + 1, Kind::Message));
    stage.hear("#fedora", line(SEEN + 2, Kind::Message));
    assert_eq!(stage.seen(), []);
    assert_eq!(stage.first_new(), Some(SEEN + 1), "the user did not see it");
    stage.window.close_peek();
    frames(&stage.window.frame, 20);
    assert_eq!(stage.seen(), [("#fedora".to_owned(), SEEN + 2)]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_card_goes_through_the_unread_chats() {
    let stage = Stage::with_unread();
    stage.tell_unread("#read", 0);
    stage.peek("#gtk");
    for (by, chat) in
        [(-1, "#gtk"), (1, "#rust"), (1, "beth"), (1, "beth"), (-1, "#rust"), (-1, "#gtk")]
    {
        stage.window.step_pane(by);
        assert_eq!(stage.peeked().as_deref(), Some(chat));
        stage.fill(chat, LINES);
        assert!(stage.has_focus(Pane::Peek));
    }
    assert_eq!(stage.seen(), []);
    let open = stage.window.place_in(Pane::Chat).unwrap();
    assert_eq!(open, place("#fedora"));
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_message_from_the_card_marks_the_chat_up_to_it() {
    let stage = Stage::with_unread();
    stage.peek("#gtk");
    stage.asked();
    let field = &stage.window.card.conversation.field;
    field.set_text("Thank you");
    stage.window.send_text(Pane::Peek);
    let asked = stage.asked();
    assert!(
        matches!(&asked[..], [Request::Say { chat, text, .. }] if chat == "#gtk" && text == "Thank you"),
        "{asked:?}"
    );
    assert_eq!(field.text(), "");
    let own = Line { is_own: true, ..line(LINES + 1, Kind::Message) };
    stage.hear("#gtk", own);
    stage.hear("#gtk", line(LINES + 2, Kind::Message));
    assert_eq!(stage.seen(), [("#gtk".to_owned(), LINES + 1)]);
    assert_eq!(stage.peeked().as_deref(), Some("#gtk"), "the card stays");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_whole_chat_is_read_only_when_the_user_says_so() {
    let stage = Stage::with_unread();
    stage.peek("#gtk");
    stage.window.mark_as_read(&place("#gtk"));
    assert_eq!(stage.seen(), [("#gtk".to_owned(), LINES)]);
    assert_eq!(stage.peeked().as_deref(), Some("#gtk"));
    // From the menu of a chat that the window does not show.
    stage.window.mark_as_read(&place("beth"));
    assert_eq!(stage.seen(), []);
    stage.fill("beth", LINES);
    assert_eq!(stage.seen(), [("beth".to_owned(), LINES)]);
    assert_eq!(stage.peeked().as_deref(), Some("#gtk"));
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_keyboard_goes_into_the_card_and_back() {
    let stage = Stage::with_unread();
    stage.window.conversation.field.focus();
    assert!(stage.has_focus(Pane::Chat));
    stage.peek("#gtk");
    assert!(stage.has_focus(Pane::Peek));
    stage.window.conversation.field.focus();
    assert!(stage.has_focus(Pane::Peek), "the chat below cannot take it");
    stage.window.close_peek();
    assert!(stage.has_focus(Pane::Chat));
    // The chat of the card can close while the user is in it.
    stage.peek("beth");
    stage.tell(Notice::ChatClosed { network: "Test".to_owned(), chat: "beth".to_owned() });
    assert!(!stage.window.card.is_open() && stage.has_focus(Pane::Chat));
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_draft_is_the_same_in_the_card_and_in_the_chat() {
    let stage = Stage::with_unread();
    let (chat, card) = (&stage.window.conversation.field, &stage.window.card.conversation.field);
    chat.set_text("for fedora");
    stage.peek("#gtk");
    assert_eq!(card.text(), "");
    card.set_text("for gtk");
    stage.window.step_pane(1);
    assert_eq!(card.text(), "");
    stage.window.step_pane(-1);
    assert_eq!((card.text().as_str(), chat.text().as_str()), ("for gtk", "for fedora"));
    stage.window.start_chat(place("#gtk"), None);
    stage.window.enter_chat();
    assert_eq!(chat.text(), "for gtk");
    assert!(!stage.window.card.is_open());

    // In a narrow window, the open chat is behind the list, and the card can show it too.
    stage.resize(400);
    stage.window.split.set_show_content(false);
    stage.window.peek(place("#gtk"));
    assert_eq!(card.text(), "for gtk");
    card.set_text("for gtk and more");
    stage.window.keep_drafts();
    assert_eq!(chat.text(), "for gtk and more");
    assert_eq!(stage.memory().drafts.of(&place("#gtk")), "for gtk and more");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_card_covers_a_narrow_window() {
    let stage = Stage::with_unread();
    let bounds = |stage: &Stage| {
        let view = &stage.window.card.view;
        let card = stage.window.card.conversation.column.compute_bounds(view).unwrap();
        let [x, width] = [card.x(), card.width()].map(|value| lists::pixel(value.into()));
        [x, width, view.width()]
    };
    stage.peek("#gtk");
    let [x, width, whole] = bounds(&stage);
    assert!(x > 220 && x + width < whole - 24, "beside the list: {x} {width} {whole}");
    stage.resize(400);
    let [x, width, whole] = bounds(&stage);
    assert_eq!((x, width), (0, whole));
    stage.window.close_peek();
    assert!(!stage.window.card.is_open());
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_search_and_another_chat_close_the_card() {
    let stage = Stage::with_unread();
    stage.peek("#gtk");
    stage.window.header.search.set_active(true);
    assert_eq!(stage.peeked(), None);
    assert!(!stage.window.card.is_open());
    // The card stands above the search too, also for the chat that is open.
    stage.peek("#fedora");
    assert!(stage.window.card.is_open());
    stage.window.start_chat(place("beth"), None);
    stage.window.enter_chat();
    assert!(!stage.window.card.is_open());
    assert_eq!(stage.window.place_in(Pane::Chat), Some(place("beth")));
}

#[gtk::test]
#[ignore = "needs a display"]
fn letters_go_to_the_card_while_it_is_open() {
    let stage = Stage::with_unread();
    // In a wide window, the list can have the focus beside the card. A narrow one has the card above the list.
    for width in [1000, 400] {
        stage.resize(width);
        stage.window.split.set_show_content(false);
        stage.peek("#gtk");
        stage.window.sidebar.focus();
        assert!(stage.window.enter_text().is_some());
        assert!(stage.has_focus(Pane::Peek), "{width} wide");
        stage.window.close_peek();
    }
    stage.resize(1000);
    assert!(stage.window.enter_text().is_some());
    assert!(stage.has_focus(Pane::Chat));
}
