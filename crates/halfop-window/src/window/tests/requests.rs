//! Tests of the first messages of people whom the user does not know yet.

use halfop_link::PersonChange;

use super::list::button;
use super::*;
use crate::sidebar::Page;

/// A private chat, which waits while it has a message.
fn person(nick: &str, message: Option<i64>) -> Notice {
    let request = message.map(|id| Line { nick: nick.to_owned(), ..line(id, Kind::Message) });
    let chat = Chat { unread: 1, request, ..chat(nick) };
    Notice::Chat { network: "Test".to_owned(), chat }
}

fn closed(nick: &str) -> Notice {
    Notice::ChatClosed { network: "Test".to_owned(), chat: nick.to_owned() }
}

impl Stage {
    /// Someone new has written, and the user sees it on the page of the requests.
    fn with_requests(nicks: &[&str]) -> Self {
        let stage = Self::new();
        for (nick, id) in nicks.iter().zip(1..) {
            stage.tell(person(nick, Some(SEEN + id)));
        }
        stage.window.open_requests();
        frames(&stage.window.frame, 5);
        stage.asked();
        stage
    }

    fn open_name(&self) -> Option<String> {
        self.window.model.borrow().open.as_ref().map(|open| open.place.chat.clone())
    }

    fn titles(&self) -> Vec<String> {
        self.window.requests.rows.borrow().iter().map(|row| row.title().into()).collect()
    }

    fn shown(&self) -> String {
        self.window.views.visible_child_name().unwrap().into()
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn someone_new_stands_only_on_the_page_of_the_requests() {
    let stage = Stage::new();
    stage.tell(person("cleo", Some(SEEN + 1)));
    let names: Vec<_> = stage.window.listed().into_iter().map(|place| place.chat).collect();
    assert_eq!(names, ["", "#fedora", "#gtk"]);
    assert_eq!(stage.open_name().as_deref(), Some("#fedora"), "the user stays where they are");
    stage.tell(person("dana", Some(SEEN + 2)));
    stage.window.open_requests();
    assert_eq!(
        (stage.shown().as_str(), stage.titles()),
        ("requests", vec!["dana".into(), "cleo".into()])
    );
    assert_eq!(stage.window.frame.title().unwrap(), "Requests – Halfop");
    let header = &stage.window.header;
    assert!(!header.people.is_visible() && !header.search.is_visible());
    stage.tell(person("cleo", Some(SEEN + 3)));
    assert_eq!(stage.titles(), ["cleo", "dana"]);
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_user_reads_a_request_and_accepts_it() {
    let stage = Stage::with_requests(&["cleo", "dana"]);
    let row = stage.window.requests.rows.borrow()[1].clone();
    ActionRowExt::activate(&row);
    assert_eq!((stage.shown().as_str(), stage.open_name().as_deref()), ("chat", Some("cleo")));
    assert!(stage.window.request_bar.view.is_visible() && stage.window.header.search.is_visible());
    stage.window.with_list(|content| assert_eq!(content.page, Some(Page::Requests)));
    stage.asked();
    stage.window.request_bar.accept.emit_clicked();
    let (network, chat) = ("Test".to_owned(), "cleo".to_owned());
    assert_eq!(stage.asked(), [Request::AcceptPerson { network, chat }]);
    stage.tell(person("cleo", None));
    assert!(!stage.window.request_bar.view.is_visible());
    assert_eq!(stage.open_name().as_deref(), Some("cleo"));
    stage.window.with_list(|content| {
        assert_eq!(content.page, None);
        assert_eq!(content.places().last().unwrap().chat, "cleo");
    });
    // The page goes with the last request.
    stage.tell(closed("dana"));
    stage.window.with_list(|content| assert_eq!(content.pages, [(Page::Mentions, 0)]));
    // The bar belongs only to requests.
    stage.window.start_chat(Place { network: "Test".into(), chat: "#gtk".into() }, None);
    assert!(!stage.window.request_bar.view.is_visible());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_deleted_request_leads_to_the_next_one_and_then_to_the_last_chat() {
    let stage = Stage::with_requests(&["cleo", "dana"]);
    let row = stage.window.requests.rows.borrow()[1].clone();
    ActionRowExt::activate(&row);
    stage.asked();
    stage.window.request_bar.delete.emit_clicked();
    frames(&stage.window.frame, 5);
    assert_eq!(stage.asked(), [], "the window asks first");
    let dialog = stage.window.frame.visible_dialog().and_downcast::<adw::AlertDialog>().unwrap();
    assert!(dialog.heading().unwrap().contains("cleo"));
    let delete = glib::Quark::from_str("delete");
    dialog.emit_by_name_with_details::<()>("response", delete, &[&"delete"]);
    let (network, chat) = ("Test".to_owned(), "cleo".to_owned());
    assert_eq!(stage.asked(), [Request::DeleteRequest { network, chat }]);
    stage.tell(closed("cleo"));
    assert_eq!((stage.shown().as_str(), stage.titles()), ("requests", vec!["dana".into()]));
    stage.tell(closed("dana"));
    assert_eq!((stage.shown().as_str(), stage.open_name().as_deref()), ("chat", Some("#fedora")));
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_link_to_a_person_opens_the_private_chat() {
    let stage = Stage::new();
    let address = Address::read("ircs://irc.example.org/cleo,isnick").unwrap();
    stage.asked();
    stage.window.open_address(address);
    let dialog = stage.window.frame.visible_dialog().and_downcast::<adw::AlertDialog>().unwrap();
    assert_eq!(dialog.heading().unwrap(), "Open a Chat with cleo?");
    dialog.emit_by_name_with_details::<()>("response", glib::Quark::from_str("yes"), &[&"yes"]);
    let talk = Request::Talk { network: "Test".to_owned(), nick: "cleo".to_owned() };
    assert_eq!(stage.asked(), [talk]);
    // The network can know another spelling of the nick.
    stage.tell(Notice::Chat { network: "Test".to_owned(), chat: chat("Cleo") });
    stage.tell(Notice::Open { network: "Test".to_owned(), chat: "Cleo".to_owned() });
    assert_eq!(stage.window.place_in(Pane::Chat).unwrap().chat, "Cleo");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_user_can_take_back_that_they_ignore_someone() {
    let stage = Stage::with_requests(&["cleo"]);
    let row = stage.window.requests.rows.borrow()[0].clone();
    ActionRowExt::activate(&row);
    stage.asked();
    let ignore = |is_ignored| {
        let (network, nick) = ("Test".to_owned(), "cleo".to_owned());
        let change = PersonChange::Ignore(is_ignored);
        Request::ChangePerson { network, nick, account: None, change }
    };
    stage.window.request_bar.ignore.emit_clicked();
    assert_eq!(stage.asked(), [ignore(true)]);
    stage.tell(closed("cleo"));
    assert_eq!(stage.open_name().as_deref(), Some("#fedora"));
    stage.asked();
    button(stage.window.conversation.notices.upcast_ref(), "_Undo").unwrap().emit_clicked();
    assert_eq!(stage.asked(), [ignore(false)]);
}
