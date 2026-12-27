//! The deletion of all data, as far as the window does it.

use super::*;

impl Stage {
    /// The user has answered the question, and a draft waits in the field.
    fn deletes(&self) {
        self.window.ask_about_deletion();
        frames(&self.window.frame, 30);
        let question = find::<adw::AlertDialog>(self.window.frame.upcast_ref()).unwrap();
        assert!(!question.is_response_enabled("delete"));
        let entry = find::<adw::EntryRow>(question.upcast_ref()).unwrap();
        assert!(entry.focus_child().is_some(), "the user can type at once");
        entry.set_text("delete ");
        assert!(question.is_response_enabled("delete"));
        let answer = glib::Quark::from_str("delete");
        question.emit_by_name_with_details::<()>("response", answer, &[&"delete"]);
        assert!(self.asked().contains(&Request::DeleteEverything));
        question.force_close();
        frames(&self.window.frame, 30);
        assert_eq!(self.window.frame.title().unwrap(), "Halfop");
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_window_goes_away_and_writes_nothing_after_a_deletion() {
    let stage = Stage::new();
    stage.deletes();
    let path = stage.folder.path().join("window.json");
    std::fs::remove_file(&path).unwrap();
    // The connections end one after the other.
    stage.tell(Notice::Networks { networks: Vec::new() });
    assert!(stage.window.frame.is_visible());
    stage.window.fold(|memory| &mut memory.folded_networks, "Test");
    stage.window.handle(Event::Deleted);
    assert!(!stage.window.frame.is_visible());
    assert!(!path.exists());
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_window_names_what_a_deletion_leaves() {
    let stage = Stage::new();
    stage.deletes();
    let text = "The passwords are still in the keyring: No".to_owned();
    stage.tell(Notice::Problem { network: None, chat: None, text: text.clone() });
    stage.window.handle(Event::Deleted);
    frames(&stage.window.frame, 5);
    assert!(stage.window.frame.is_visible());
    let page = &stage.window.blank.page;
    let shown = format!("{} {}", page.title(), page.description().unwrap_or_default());
    assert!(shown.contains(&text), "{shown}");
}
