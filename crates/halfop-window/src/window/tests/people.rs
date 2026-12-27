//! Tests of the card of a person.

use halfop_link::{Details, Hit, Person, PersonChange, Presence};

use super::*;
use crate::people::Card;

fn person() -> Person {
    let hit = |id: i64, chat: &str| {
        let line = Line { nick: "Ben".to_owned(), ..line(id, Kind::Message) };
        Hit { network: "Test".to_owned(), chat: chat.to_owned(), line, before: None, after: None }
    };
    Person {
        nick: "Ben".to_owned(),
        account: Some("ben".to_owned()),
        presence: Presence::Online,
        channels: vec!["#fedora".to_owned()],
        last: vec![hit(SEEN + 5, "#gtk"), hit(SEEN + 2, "ben")],
        details: Details { address: Some("~b@h".to_owned()), ..Details::default() },
        ..Person::default()
    }
}

impl Stage {
    fn describe(&self, person: Person) {
        self.tell(Notice::Person { network: "Test".to_owned(), person: Box::new(person) });
        frames(&self.window.frame, 3);
    }

    /// A click on ben in the list of members opens this card.
    fn card_of(&self, person: Person) -> Rc<Card> {
        let member = |nick: &str| Member { nick: nick.to_owned(), ..Member::default() };
        let members = vec![member("ada"), member("Ben")];
        let (network, chat) = ("Test".to_owned(), "#fedora".to_owned());
        self.tell(Notice::Members { network, chat, members });
        self.window.header.people.set_active(true);
        frames(&self.window.frame, 20);
        self.requests.try_iter().for_each(drop);
        // The heading is the first row.
        self.window.members.view.emit_by_name::<()>("activate", &[&2_u32]);
        assert_eq!(
            self.asked(),
            [Request::Person { network: "Test".to_owned(), nick: "Ben".to_owned() }]
        );
        self.describe(person);
        self.card().unwrap()
    }

    fn card(&self) -> Option<Rc<Card>> {
        self.window.people.card()
    }
}

fn change(change: PersonChange) -> Request {
    let (network, nick) = ("Test".to_owned(), "Ben".to_owned());
    Request::ChangePerson { network, nick, account: Some("ben".to_owned()), change }
}

fn note(text: &str) -> PersonChange {
    PersonChange::Note(text.to_owned())
}

#[gtk::test]
#[ignore = "needs a display"]
fn only_a_click_opens_a_card_and_later_answers_change_it() {
    let stage = Stage::new();
    stage.describe(person());
    assert!(stage.card().is_none(), "another window asked for it");
    let card = stage.card_of(Person { account: None, ..person() });
    let texts = || screen::texts(card.dialog.upcast_ref());
    assert!(texts().contains(&"Not logged in".to_owned()), "{:?}", texts());
    stage.describe(Person { presence: Presence::Away { text: "at lunch".to_owned() }, ..person() });
    for text in ["Ben", "Logged in as ben", "Away: at lunch", "This is message 10005"] {
        assert!(texts().contains(&text.to_owned()), "{text} in {:?}", texts());
    }
    stage.describe(Person { nick: "carl".to_owned(), ..person() });
    assert!(!texts().contains(&"carl".to_owned()));
    // The keyboard is on the main button.
    assert!(card.chat.has_focus());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_note_is_saved_when_the_user_leaves_it() {
    let stage = Stage::new();
    let card = stage.card_of(Person { note: "old".to_owned(), ..person() });
    assert_eq!(card.note.text(), "old");
    card.note.grab_focus();
    card.note.set_text("met in Prague");
    stage.describe(Person { note: "old".to_owned(), ..person() });
    assert_eq!(card.note.text(), "met in Prague", "an answer takes nothing away from the user");
    assert_eq!(stage.asked(), []);
    card.chat.grab_focus();
    assert_eq!(stage.asked(), [change(note("met in Prague"))]);
    card.note.set_text("met in Brno");
    card.dialog.close();
    stage.wait("the end of the card", |window| window.people.card().is_none());
    assert_eq!(stage.asked(), [change(note("met in Brno"))]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_buttons_of_a_card_do_what_they_say() {
    let stage = Stage::new();
    let card = stage.card_of(person());
    card.star.emit_clicked();
    assert_eq!(stage.asked(), [change(PersonChange::Star(true))]);
    stage.describe(Person { is_starred: true, ..person() });
    assert_eq!(stage.asked(), [], "an answer is no click");
    card.details.set_expanded(true);
    let (network, nick) = ("Test".to_owned(), "Ben".to_owned());
    assert_eq!(stage.asked(), [Request::AskProgram { network, nick }]);
    card.chat.emit_clicked();
    let (network, nick) = ("Test".to_owned(), "Ben".to_owned());
    assert_eq!(stage.asked(), [Request::Talk { network, nick }]);
    stage.wait("the end of the card", |window| window.people.card().is_none());

    let card = stage.card_of(person());
    let row = card.messages.borrow()[0].clone();
    ActionRowExt::activate(&row);
    let open = stage.window.model.borrow().open.as_ref().map(|open| open.place.chat.clone());
    assert_eq!(open.as_deref(), Some("#gtk"));
    assert_eq!(stage.window.wanted_line.get(), Some(SEEN + 5));
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_own_card_has_nothing_that_makes_no_sense() {
    let stage = Stage::new();
    let card = stage.card_of(Person { is_own: true, ..person() });
    assert!(!card.chat.is_visible() && !card.star.is_visible() && !card.note.is_visible());
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_switch_on_a_card_hides_the_messages_and_brings_them_back() {
    let stage = Stage::new();
    let card = stage.card_of(person());
    card.ignore.set_active(true);
    assert_eq!(stage.asked(), [change(PersonChange::Ignore(true))]);
    stage.describe(Person { is_ignored: true, last: Vec::new(), ..person() });
    assert!(card.ignore.is_active() && card.messages.borrow().is_empty());
    assert_eq!(stage.asked(), [], "an answer is no click");
    card.ignore.set_active(false);
    assert_eq!(stage.asked(), [change(PersonChange::Ignore(false))]);
    stage.describe(Person { is_own: true, ..person() });
    assert!(!card.ignore.is_visible());
}

#[gtk::test]
#[ignore = "needs a display"]
fn hidden_messages_leave_the_open_chat() {
    let stage = Stage::new();
    stage.answer((SEEN - 9..=SEEN).map(|id| line(id, Kind::Message)).collect(), false);
    let shows = |id: i64| {
        let texts = screen::texts(stage.window.conversation.column.upcast_ref());
        texts.contains(&format!("This is message {id}"))
    };
    let last = SEEN + 3;
    for id in SEEN + 1..=last {
        stage.tell(Stage::message(id));
    }
    frames(&stage.window.frame, 5);
    assert!(shows(last));
    stage.asked();
    stage.tell(Notice::LinesChanged { network: "Test".to_owned() });
    let asked = stage.asked();
    let [Request::Newer { network, chat, .. }] = asked.as_slice() else { panic!("{asked:?}") };
    let (network, chat) = (network.clone(), chat.clone());
    let lines = (SEEN - 20..last).map(|id| line(id, Kind::Message)).collect();
    stage.tell(Notice::Newer { network, chat, lines, has_newer: false });
    frames(&stage.window.frame, 5);
    assert!(!shows(last) && shows(last - 1));
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_line_above_the_field_says_that_the_person_is_offline() {
    let stage = Stage::new();
    let tell = |is_offline| {
        let chat = Chat { name: "ben".to_owned(), is_joined: true, is_offline, ..Chat::default() };
        stage.tell(Notice::Chat { network: "Test".to_owned(), chat });
        frames(&stage.window.frame, 3);
        stage.window.conversation.field.text_above()
    };
    assert_eq!(tell(true), "", "another chat is open");
    let (network, chat) = ("Test".to_owned(), "ben".to_owned());
    stage.window.start_chat(Place { network, chat }, None);
    assert_eq!(tell(true), "ben is offline");
    assert_eq!(tell(false), "");
}
