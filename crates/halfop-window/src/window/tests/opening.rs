//! Tests of the chat that the window opens with.

use super::*;

fn place(chat: &str) -> Place {
    Place { network: "Test".to_owned(), chat: chat.to_owned() }
}

fn open(stage: &Stage) -> Option<Place> {
    stage.window.model.borrow().open.as_ref().map(|open| open.place.clone())
}

fn with_open(chat: &str) -> Memory {
    let mut memory = Memory::default();
    memory.set_open(Some(&place(chat)));
    memory
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_window_opens_with_the_last_chat_and_its_draft() {
    let stage = Stage::new();
    assert_eq!(open(&stage), Some(place("#fedora")), "nothing is known at the first start");
    stage.window.start_chat(place("#gtk"), None);
    stage.window.conversation.field.set_text("a private word");
    stage.window.keep_drafts();

    let next = Stage::after(&stage.memory());
    assert_eq!(open(&next), Some(place("#gtk")));
    assert_eq!(next.window.conversation.field.text(), "a private word");

    // Another program can take the chat away while no window is there.
    assert_eq!(open(&Stage::after(&with_open("#gone"))), Some(place("#fedora")));
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_page_of_a_network_can_be_the_last_chat() {
    assert_eq!(open(&Stage::after(&with_open(""))), Some(place("")));
}

fn hello(crashes_often: bool) -> Notice {
    let program = "Halfop".to_owned();
    Notice::Hello { version: halfop_link::VERSION, program, is_replaced: false, crashes_often }
}

#[gtk::test]
#[ignore = "needs a display"]
fn after_several_crashes_the_user_selects_the_chat() {
    let stage = Stage::greeted(&with_open("#gtk"), Some(hello(true)));
    let window = &stage.window;
    assert_eq!(open(&stage), None);
    assert!(stage.requests.try_iter().all(|request| !matches!(request, Request::History { .. })));
    assert_eq!(stage.memory().open, None, "the next window stays away from this chat too");
    assert!(!window.side.shows_sidebar() && !window.header.people.is_visible());
    // Nothing works on a chat that is not there.
    assert_eq!(window.enter_text(), None);
    assert!(!window.header.search.is_visible());
    WidgetExt::activate_action(&window.frame, "win.search", None).unwrap();
    assert!(window.has_no_chat());

    // A new greeting and a new list of chats leave the choice to the user.
    let networks = window.model.borrow().networks.clone();
    stage.tell(hello(false));
    stage.tell(Notice::Networks { networks: networks.clone() });
    assert!(window.has_no_chat() && open(&stage).is_none());

    window.step(1);
    assert_eq!(open(&stage), Some(place("")), "the keyboard reaches the first row");
    assert!(!window.has_no_chat() && window.header.search.is_visible());
    assert!(window.enter_text().is_some());
    // The window goes on with this chat, whatever a new background part says.
    stage.tell(hello(true));
    stage.tell(Notice::Networks { networks });
    assert_eq!(open(&stage), Some(place("")));
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_new_first_network_opens_its_chat_also_after_several_crashes() {
    let stage = Stage::greeted(&Memory::default(), Some(hello(true)));
    let networks = stage.window.model.borrow().networks.clone();
    stage.tell(Notice::NetworkRemoved { network: "Test".to_owned() });
    stage.tell(Notice::Network { network: networks[0].clone() });
    assert_eq!(open(&stage), Some(place("#fedora")));
    assert!(!stage.window.has_no_chat());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_click_on_a_message_opens_its_chat_also_after_several_crashes() {
    let stage = Stage::greeted(&Memory::default(), Some(hello(true)));
    stage.window.open_at(Target { place: place("#gtk"), line: None });
    assert_eq!(open(&stage), Some(place("#gtk")));
    assert!(!stage.window.has_no_chat());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_slow_start_has_the_places_of_the_last_time() {
    let mut memory = with_open("#gtk");
    memory.shows_members = true;
    let stage = Stage::unanswered(&memory);
    let window = &stage.window;
    window.show_start();
    frames(&window.frame, 5);
    let is_there = || window.skeletons().map(|skeleton| skeleton.area.is_mapped());
    assert_eq!((window.page.get(), is_there()), (Some(Page::Chats), [true; 3]));
    assert!(!window.conversation.field.area.is_sensitive());
    let width = window.frame.width();
    stage.meet_network();
    frames(&window.frame, 5);
    assert_eq!(is_there(), [false, false, true], "the messages are on their way");
    assert!(window.conversation.field.area.is_sensitive());
    let (network, chat) = ("Test".to_owned(), "#gtk".to_owned());
    stage.tell(Notice::History { network, chat, lines: Vec::new(), has_more: false });
    frames(&window.frame, 5);
    assert_eq!((window.frame.width(), is_there()), (width, [false; 3]));

    let stage = Stage::unanswered(&Memory::default());
    stage.window.show_start();
    assert_eq!(stage.window.page.get(), Some(Page::Blank), "the first start has no chats");
}
