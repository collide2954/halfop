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
    memory.set_open(&place(chat));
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
