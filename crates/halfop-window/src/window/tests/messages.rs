//! Tests of what the user does with messages.

use super::*;
use crate::message::Deed;

/// Presses a button of the question above the window.
fn answer(stage: &Stage, label: &str) {
    let dialog = stage.window.frame.visible_dialog().expect("a question");
    let button = button_in(dialog.upcast_ref(), label).expect("the button");
    button.emit_clicked();
    frames(&stage.window.frame, 40);
    assert!(stage.window.frame.visible_dialog().is_none());
}

fn button_in(part: &gtk::Widget, label: &str) -> Option<gtk::Button> {
    let button = part.downcast_ref::<gtk::Button>();
    let button = button.filter(|button| button.label().is_some_and(|text| text == label));
    let mut children = std::iter::successors(part.first_child(), WidgetExt::next_sibling);
    button.cloned().or_else(|| children.find_map(|child| button_in(&child, label)))
}

impl Stage {
    fn with_messages() -> Self {
        let stage = Self::new();
        stage.answer((SEEN - 9..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
        stage.requests.try_iter().count();
        stage
    }

    fn act(&self, deed: Deed, ids: impl IntoIterator<Item = i64>) {
        let lines: Vec<_> = ids.into_iter().map(|id| line(id, Kind::Message)).collect();
        self.window.act(Pane::Chat, deed, &lines);
        frames(&self.window.frame, 5);
    }

    fn sent(&self) -> Vec<Request> {
        let is_other = |request: &Request| !matches!(request, Request::Seen { .. });
        self.requests.try_iter().filter(is_other).collect()
    }

    fn clipboard(&self) -> String {
        let text = self.window.frame.clipboard().read_text_future();
        glib::MainContext::default().block_on(text).unwrap().unwrap().to_string()
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_message_is_deleted_only_after_a_question() {
    let stage = Stage::with_messages();
    let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
    stage.act(Deed::Delete, [SEEN]);
    answer(&stage, "_Cancel");
    assert_eq!(stage.sent(), []);
    stage.act(Deed::Delete, [SEEN]);
    answer(&stage, "_Delete");
    let request = Request::Delete { network: network.clone(), chat: chat.clone(), line: SEEN };
    assert_eq!(stage.sent(), [request]);
    assert!(stage.window.model.borrow().pane(Pane::Chat).unwrap().has_line(SEEN));
    stage.tell(Notice::LineRemoved { network, chat, line: SEEN });
    let rows = stage.window.rows.borrow();
    let is_there = |row: &Row| matches!(row, Row::Message { line, .. } if line.id == SEEN);
    assert!(!rows.list().iter().any(is_there));
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_message_that_is_new_again_waits_until_the_user_scrolls() {
    let seen = |stage: &Stage| {
        let line = |request| match request {
            Request::Seen { line, .. } => Some(line),
            _ => None,
        };
        stage.requests.try_iter().filter_map(line).last()
    };
    let stage = Stage::new();
    stage.answer((SEEN - 99..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    frames(&stage.window.frame, 20);
    stage.requests.try_iter().count();
    for from in [SEEN - 3, SEEN - 60] {
        stage.act(Deed::Unsee, [from]);
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        assert_eq!(stage.sent(), [Request::Unsee { network, chat, line: from }]);
        assert_eq!(stage.first_new(), Some(from));
        assert!(stage.window.conversation.shows_end(), "the messages keep their place");
        frames(&stage.window.frame, 20);
        assert_eq!(seen(&stage), None);
    }
    stage.say(SEEN + 1);
    frames(&stage.window.frame, 20);
    assert_eq!(seen(&stage), None, "the list follows the new message, not the user");
    let list = find::<gtk::ScrolledWindow>(stage.window.conversation.column.upcast_ref()).unwrap();
    list.vadjustment().set_value(list.vadjustment().value() - 40.0);
    frames(&stage.window.frame, 20);
    assert!(seen(&stage).is_some_and(|line| line > SEEN - 9));
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_private_chat_opens_from_a_message_also_beside_a_draft() {
    let stage = Stage::with_messages();
    stage.window.conversation.field.set_text("a draft");
    let open = |nick: &str| {
        stage.tell(Notice::Chat { network: "Test".to_owned(), chat: chat(nick) });
        stage.tell(Notice::Open { network: "Test".to_owned(), chat: nick.to_owned() });
        stage.window.place_in(Pane::Chat).unwrap().chat
    };
    assert_eq!(open("carl"), "#fedora", "nobody wants this chat now");
    stage.act(Deed::Talk, [SEEN]);
    let nick = line(SEEN, Kind::Message).nick;
    let network = "Test".to_owned();
    assert_eq!(stage.sent(), [Request::Talk { network, nick: nick.clone() }]);
    let other = nick.to_uppercase();
    assert_eq!(open(&other), other, "the chat can have another spelling");
    assert_eq!(stage.window.conversation.field.text(), "");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_message_opens_the_card_of_its_person() {
    let stage = Stage::with_messages();
    stage.act(Deed::Person, [SEEN]);
    let nick = line(SEEN, Kind::Message).nick;
    assert_eq!(stage.sent(), [Request::Person { network: "Test".to_owned(), nick }]);
    stage.window.ask_person(Pane::Peek, "ben");
    assert_eq!(stage.sent(), [], "no card is open");
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_copy_of_several_messages_has_a_line_for_each() {
    let stage = Stage::with_messages();
    stage.act(Deed::Copy, [SEEN]);
    assert_eq!(stage.clipboard(), format!("This is message {SEEN}"));
    stage.act(Deed::Copy, [SEEN - 1, SEEN]);
    let text = stage.clipboard();
    let nicks = [SEEN - 1, SEEN]
        .map(|id| format!("<{}> This is message {id}", line(id, Kind::Message).nick));
    for (line, end) in text.lines().zip(&nicks) {
        assert!(line.ends_with(end.as_str()) && line.len() > end.len(), "{text}");
    }
    assert_eq!(text.lines().count(), 2);
}
