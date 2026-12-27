//! Tests of the message field, with the keys of a real keyboard.

use super::*;
use crate::model::Pane;
use crate::screen::{press, type_text};

/// The rows of a closed list.
const NONE: [&str; 0] = [];

impl Stage {
    /// A window whose open chat has some people. Three of them wrote just now, and `berta` wrote yesterday.
    fn for_writing() -> Self {
        let stage = Self::new();
        let now = glib::real_time() / 1000;
        let day = 24 * 60 * 60 * 1000;
        let writers =
            [(1, "berta", now - day), (2, "bella", now), (3, "carl", now), (4, "beth", now)];
        let lines = writers.map(|(id, nick, time)| Line {
            time,
            nick: nick.to_owned(),
            ..line(id, Kind::Message)
        });
        stage.answer(lines.to_vec(), false);
        let nicks = ["ada", "bella", "berta", "beth", "bob", "carl"];
        let members =
            nicks.map(|nick| Member { nick: nick.to_owned(), sign: String::new(), is_away: false });
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        stage.tell(Notice::Members { network, chat, members: members.to_vec() });
        stage.wait("the focus", |window| window.frame.is_active());
        stage.window.conversation.field.focus();
        frames(&stage.window.frame, 3);
        stage.requests.try_iter().for_each(drop);
        stage
    }

    /// Types a text, and waits until it is there.
    fn write(&self, text: &str) {
        let wanted = self.text() + text;
        type_text(text);
        self.wait_for_text(&wanted);
    }

    fn text(&self) -> String {
        self.window.conversation.field.text()
    }

    #[track_caller]
    fn wait_for_text(&self, text: &str) {
        let end = Instant::now() + LIMIT;
        while self.text() != text {
            assert!(Instant::now() < end, "{:?} is not {text:?}", self.text());
            frames(&self.window.frame, 1);
        }
    }

    /// The rows of the visible list, the marked one with a star.
    fn rows(&self) -> Vec<String> {
        frames(&self.window.frame, 2);
        self.window.conversation.field.suggestions()
    }

    #[track_caller]
    fn wait_for_rows(&self, rows: &[&str]) {
        let end = Instant::now() + LIMIT;
        while self.rows() != rows {
            assert!(Instant::now() < end, "{:?} are not {rows:?}", self.rows());
        }
    }

    /// The texts that the window sent since the last call.
    fn said(&self) -> Vec<String> {
        let said = |request| match request {
            Request::Say { text, .. } => Some(text),
            _ => None,
        };
        self.requests.try_iter().filter_map(said).collect()
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn tab_completes_a_nick_and_enter_always_sends() {
    let stage = Stage::for_writing();
    stage.write("b");
    assert_eq!(stage.rows(), NONE, "one letter opens nothing");
    stage.write("e");
    stage.wait_for_rows(&["*beth", "bella"]);
    assert!(stage.window.conversation.field.is_focused(), "the text keeps the keyboard");
    press(&["Down", "Down"]);
    stage.wait_for_rows(&["beth", "*bella"]);
    press(&["Up"]);
    stage.wait_for_rows(&["*beth", "bella"]);
    press(&["Down", "Tab"]);
    stage.wait_for_text("bella: ");
    assert_eq!(stage.rows(), NONE);

    // Enter sends what is there, although the list has a marked name.
    stage.write("thanks be");
    stage.wait_for_rows(&["*beth", "bella"]);
    press(&["Return"]);
    stage.wait_for_text("");
    assert_eq!(stage.said(), ["bella: thanks be"]);
    assert_eq!(stage.rows(), NONE);
}

#[gtk::test]
#[ignore = "needs a display"]
fn tab_opens_the_list_for_everyone() {
    let stage = Stage::for_writing();
    stage.write("b");
    press(&["Tab"]);
    stage.wait_for_rows(&["*beth", "bella", "berta", "bob"]);
    // The list keeps everyone while the word goes on.
    stage.write("e");
    stage.wait_for_rows(&["*beth", "bella", "berta"]);
    press(&["Tab"]);
    stage.wait_for_text("beth: ");

    // A name in the middle of a message has no colon, and a single one needs no list.
    stage.write("ask bo");
    press(&["Tab"]);
    stage.wait_for_text("beth: ask bob ");
    press(&["ctrl+z"]);
    stage.wait_for_text("beth: ask bo");
}

#[gtk::test]
#[ignore = "needs a display"]
fn escape_closes_the_list_for_this_word_only() {
    let stage = Stage::for_writing();
    stage.write("be");
    stage.wait_for_rows(&["*beth", "bella"]);
    press(&["Escape"]);
    stage.wait_for_rows(&[]);
    stage.write("t");
    assert_eq!(stage.rows(), NONE);
    stage.write(" be");
    stage.wait_for_rows(&["*beth", "bella"]);
    // The way to another word or to another part of the window closes it too.
    press(&["Home"]);
    stage.wait_for_rows(&[]);
    press(&["End", "t"]);
    stage.wait_for_rows(&["*beth"]);
    press(&["shift+Tab"]);
    stage.wait_for_rows(&[]);
    assert!(!stage.window.conversation.field.is_focused());
}

#[gtk::test]
#[ignore = "needs a display"]
fn escape_closes_the_list_before_the_card() {
    let stage = Stage::for_writing();
    stage.window.peek(Place { network: "Test".to_owned(), chat: "#gtk".to_owned() });
    let now = glib::real_time() / 1000;
    let lines = vec![Line { time: now, nick: "gus".to_owned(), ..line(1, Kind::Message) }];
    let (network, chat) = ("Test".to_owned(), "#gtk".to_owned());
    stage.tell(Notice::History { network, chat, lines, has_more: false });
    frames(&stage.window.frame, 5);
    let field = &stage.window.card.conversation.field;
    type_text("gu");
    stage.wait("the list in the card", |_| field.suggestions() == ["*gus"]);
    press(&["Escape"]);
    stage.wait("the end of the list", |_| field.suggestions().is_empty());
    assert!(stage.window.is_peeking());
    press(&["Escape"]);
    stage.wait("the end of the card", |window| !window.is_peeking());
    assert_eq!(
        stage
            .window
            .memory
            .borrow()
            .drafts
            .of(&Place { network: "Test".to_owned(), chat: "#gtk".to_owned() }),
        "gu"
    );
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_draft_opens_no_list() {
    let stage = Stage::for_writing();
    stage.write("be");
    stage.wait_for_rows(&["*beth", "bella"]);
    let place = |chat: &str| Place { network: "Test".to_owned(), chat: chat.to_owned() };
    stage.window.start_chat(place("#gtk"), None);
    assert_eq!(stage.rows(), NONE);
    assert_eq!(stage.text(), "");
    stage.window.start_chat(place("#fedora"), None);
    assert_eq!(stage.rows(), NONE);
    assert_eq!(stage.window.talk(Pane::Chat).0.field.text(), "be");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_slash_opens_the_list_of_commands() {
    let stage = Stage::for_writing();
    stage.write("/");
    assert_eq!(stage.rows()[..3], ["*/away", "/back", "/close"]);
    stage.write("to");
    stage.wait_for_rows(&["*/topic"]);
    press(&["Tab"]);
    stage.wait_for_text("/topic ");
    assert_eq!(stage.rows(), NONE);
    // The rest of a command completes as in a message, but without a colon.
    press(&["ctrl+a"]);
    type_text("/msg be");
    stage.wait_for_rows(&["*beth", "bella"]);
    press(&["Tab"]);
    stage.wait_for_text("/msg beth ");

    press(&["ctrl+a"]);
    type_text("/jion");
    stage.wait_for_rows(&["*/join"]);
    press(&["Tab"]);
    stage.wait_for_text("/join ");
}
