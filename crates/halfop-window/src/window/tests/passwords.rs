//! The question for the password of a channel.

use halfop_link::Password;

use super::*;

impl Stage {
    fn password_entry(&self) -> Option<adw::PasswordEntryRow> {
        find(self.window.frame.visible_dialog()?.upcast_ref())
    }

    fn joins(&self) -> Vec<Request> {
        let asked = self.asked().into_iter();
        asked.filter(|request| matches!(request, Request::Join { .. })).collect()
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn enter_joins_with_the_typed_password() {
    let stage = Stage::new();
    let (network, channel) = ("Test".to_owned(), "#secret".to_owned());
    stage.tell(Notice::AskPassword { network, channel, is_wrong: false });
    stage.wait("the question", |_| stage.password_entry().is_some());
    let entry = stage.password_entry().unwrap();
    stage.wait("the focus", |window| {
        GtkWindowExt::focus(&window.frame).is_some_and(|focus| focus.is_ancestor(&entry))
    });
    let question = stage.window.frame.visible_dialog().and_downcast::<adw::AlertDialog>().unwrap();
    entry.set_text("two words");
    assert!(!question.is_response_enabled("join"), "a server would cut it");
    entry.set_text("right");
    entry.delegate().and_downcast::<gtk::Text>().unwrap().emit_activate();
    // The button looks pressed for a moment before it answers.
    stage.wait("the end of the question", |window| window.frame.visible_dialog().is_none());
    let (network, channel) = ("Test".to_owned(), "#secret".to_owned());
    let password = Some(Password("right".to_owned()));
    assert_eq!(stage.joins(), [Request::Join { network, channel, password }]);
}
