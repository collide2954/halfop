//! Tests of the message field, with the keys of a real keyboard.

use halfop_link::{Preferences, PrivacySettings};

use super::*;
use crate::model::Pane;
use crate::screen::{press, type_text, xdotool};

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
        let members = nicks.map(|nick| Member { nick: nick.to_owned(), ..Member::default() });
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        stage.tell(Notice::Members { network, chat, members: members.to_vec() });
        stage.wait("the focus", |window| window.frame.is_active());
        // The settings bring the keys for the styles.
        stage.tell(Notice::Preferences { preferences: Preferences::default() });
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

#[gtk::test]
#[ignore = "needs a display"]
fn the_line_above_the_field_names_who_writes_in_this_chat() {
    let stage = Stage::for_writing();
    let above = || stage.window.conversation.field.text_above();
    let write = |chat: &str, nicks: &[&str]| {
        stage.tell(Notice::Typing {
            network: "Test".to_owned(),
            chat: chat.to_owned(),
            nicks: nicks.iter().map(|nick| (*nick).to_owned()).collect(),
        });
    };
    write("#gtk", &["carl"]);
    assert_eq!(above(), "", "that is another chat");
    write("#fedora", &["adam", "beth"]);
    assert_eq!(above(), "adam and beth are typing…");
    write("#fedora", &[]);
    assert_eq!(above(), "");
}

#[gtk::test]
#[ignore = "needs a display"]
fn others_hear_only_of_text_from_the_user() {
    let stage = Stage::for_writing();
    let heard = || {
        let typing = |request| match request {
            Request::Typing { is_active, .. } => Some(is_active),
            _ => None,
        };
        stage.requests.try_iter().filter_map(typing).collect::<Vec<_>>()
    };
    stage.write("a");
    assert_eq!(heard(), [true; 0], "the user does not want it");
    let privacy = PrivacySettings { send_typing: true, ..PrivacySettings::default() };
    let preferences = Preferences { privacy, ..Preferences::default() };
    stage.tell(Notice::Preferences { preferences });
    stage.write("b");
    assert_eq!(heard(), [true]);
    press(&["BackSpace", "BackSpace"]);
    stage.wait_for_text("");
    assert_eq!(heard(), [true, false]);
    stage.write("/");
    assert_eq!(heard(), [false], "a command is not for others");
    // The draft of another chat is no new text.
    stage.window.conversation.field.set_text("a draft");
    assert_eq!(heard(), [true; 0]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_count_of_messages_appears_near_the_limit() {
    let stage = Stage::for_writing();
    let field = &stage.window.conversation.field;
    let room = |bytes| stage.tell(Notice::Room { network: "Test".to_owned(), bytes });
    room("#fedora".len() + 100);
    stage.write(&"a".repeat(90));
    assert_eq!(field.length(), "");
    stage.write("a");
    assert_eq!(field.length(), "1 message");
    stage.write(&"a".repeat(10));
    assert_eq!(field.length(), "2 messages");
    // A new nick can change the length.
    room("#fedora".len() + 200);
    assert_eq!(field.length(), "");
    room("#fedora".len() + 100);
    press(&["Return"]);
    stage.wait_for_text("");
    assert_eq!(field.length(), "");
    assert_eq!(stage.said().len(), 1);
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_field_follows_a_long_text() {
    let stage = Stage::for_writing();
    let field = &stage.window.conversation.field;
    // The view moves to the cursor within some frames.
    let wait = |what: &str| {
        frames(&stage.window.frame, 5);
        let end = Instant::now() + LIMIT;
        while !field.shows_cursor() {
            assert!(Instant::now() < end, "{what}");
            frames(&stage.window.frame, 1);
        }
    };
    for text in ["1234567890".repeat(80), "some words ".repeat(80)] {
        xdotool(&["type", "--delay", "2", &text]);
        stage.wait_for_text(&text);
        wait("after quick typing");
        field.clear();
        frames(&stage.window.frame, 5);
        field.set_text(&text);
        wait("after a draft");
        field.clear();
        frames(&stage.window.frame, 5);
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn keys_give_the_selected_text_a_style() {
    let stage = Stage::for_writing();
    stage.write("so bold");
    press(&["ctrl+shift+Left", "ctrl+b"]);
    stage.wait_for_text("so \u{2}bold\u{2}");
    press(&["ctrl+i"]);
    stage.wait_for_text("so \u{2}\u{1d}bold\u{2}\u{1d}");
    press(&["ctrl+b"]);
    stage.wait_for_text("so \u{1d}bold\u{1d}");
    press(&["ctrl+i", "ctrl+e"]);
    stage.wait_for_text("so \u{11}bold\u{11}");
    press(&["Return"]);
    stage.wait_for_text("");
    assert_eq!(stage.said(), ["so \u{11}bold\u{11}"]);
    stage.write("plain");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_style_without_a_selection_is_for_the_next_letters() {
    let stage = Stage::for_writing();
    press(&["ctrl+b"]);
    type_text("ab");
    stage.wait_for_text("\u{2}ab\u{2}");
    press(&["ctrl+b"]);
    type_text("c");
    stage.wait_for_text("\u{2}ab\u{2}c");
    // A letter between others looks like them.
    press(&["Home", "Right"]);
    type_text("x");
    stage.wait_for_text("\u{2}axb\u{2}c");
    // A text in the place of another one looks like it.
    press(&["ctrl+a"]);
    type_text("y");
    stage.wait_for_text("\u{2}y\u{2}");
    // An empty field starts again without a style.
    press(&["ctrl+a", "BackSpace"]);
    stage.wait_for_text("");
    stage.write("d");
}

#[gtk::test]
#[ignore = "needs a display"]
fn undo_knows_the_styles() {
    let stage = Stage::for_writing();
    stage.write("so bold");
    press(&["ctrl+shift+Left", "ctrl+b"]);
    stage.wait_for_text("so \u{2}bold\u{2}");
    press(&["ctrl+z"]);
    stage.wait_for_text("so bold");
    press(&["ctrl+shift+z"]);
    stage.wait_for_text("so \u{2}bold\u{2}");
    // The letters come back with their style.
    press(&["ctrl+a", "BackSpace"]);
    stage.wait_for_text("");
    press(&["ctrl+z"]);
    stage.wait_for_text("so \u{2}bold\u{2}");
    press(&["ctrl+z"]);
    stage.wait_for_text("so bold");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_text_keeps_its_styles_on_its_way() {
    let stage = Stage::for_writing();
    let field = &stage.window.conversation.field;
    let text = "first\na \u{2}bold\u{2} and \u{1d}\u{11}both\u{1d}\u{11}";
    field.set_text(text);
    assert_eq!(field.text(), text, "a draft");
    // The draft and the length come from the last text that the field reported.
    let reported = Rc::new(RefCell::new(String::new()));
    let (window, last) = (Rc::clone(&stage.window), Rc::clone(&reported));
    field.connect_changed(move || drop(last.replace(window.conversation.field.text())));
    // A copy goes to the clipboard of the display, which can take a moment.
    press(&["ctrl+a", "ctrl+c", "ctrl+End", "ctrl+v"]);
    let copied = format!("{text}{text}");
    stage.wait_for_text(&copied);
    assert_eq!(*reported.borrow(), copied);
    field.set_text("");
    stage.write("plain");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_name_after_a_colon_completes_to_an_emoji() {
    let stage = Stage::for_writing();
    stage.write("nice :smile");
    let end = Instant::now() + LIMIT;
    while stage.rows().first().is_none_or(|row| !row.starts_with("*\u{1f604}")) {
        assert!(Instant::now() < end, "{:?}", stage.rows());
    }
    press(&["Tab"]);
    stage.wait_for_text("nice \u{1f604} ");
    // A smiley and a time open nothing, so Enter and Tab keep their meaning.
    stage.write(":D at 10:30");
    assert_eq!(stage.rows(), NONE);
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_list_of_all_emoji_opens_with_a_key() {
    let stage = Stage::for_writing();
    let is_open = || stage.window.conversation.field.has_emoji_list();
    assert!(!is_open());
    press(&["ctrl+period"]);
    stage.wait("the list of emoji", |_| is_open());
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_field_is_as_high_as_its_text() {
    let stage = Stage::for_writing();
    let field = &stage.window.conversation.field;
    let rest = || frames(&stage.window.frame, 8);
    for before in [0, 1, 3] {
        for lines in [2, 4, 12] {
            field.write(&"some words ".repeat(before * 10));
            rest();
            // On a busy computer, many letters arrive directly before the layout that the last letter asked for.
            let window = Rc::clone(&stage.window);
            stage.window.frame.add_tick_callback(move |_, _| {
                window.conversation.field.measure_again();
                window.conversation.field.write(&"some words ".repeat(lines * 10));
                glib::ControlFlow::Break
            });
            rest();
            let height = field.height();
            field.measure_again();
            rest();
            assert_eq!(height, field.height(), "{lines} more lines after {before}");
            assert!(field.shows_cursor(), "{lines} more lines after {before}");
            field.clear();
            rest();
        }
    }
}
