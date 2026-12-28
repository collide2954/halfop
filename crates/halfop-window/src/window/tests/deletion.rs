//! The deletion of all data, as far as the window does it.

use super::*;

impl Stage {
    /// The user has answered the question, and a draft waits in the field.
    fn deletes(&self) {
        self.tell(Notice::Preferences { preferences: Preferences::default() });
        self.window.open_settings();
        frames(&self.window.frame, 30);
        self.window.ask_about_deletion();
        frames(&self.window.frame, 30);
        assert_eq!(self.window.frame.dialogs().n_items(), 1, "the question is a page of it");
        let dialog = self.window.settings.dialog().unwrap();
        let mut pages = Vec::<adw::StatusPage>::new();
        collect(dialog.upcast_ref(), &mut pages);
        let question = pages.into_iter().find(|page| page.title() == "Delete All Data?").unwrap();
        let entry = find::<adw::EntryRow>(question.upcast_ref()).unwrap();
        assert!(entry.focus_child().is_some(), "the user can type at once");
        let button = button(dialog.upcast_ref(), "_Delete All");
        assert!(!button.is_sensitive());
        entry.set_text("delete ");
        assert!(button.is_sensitive());
        button.emit_clicked();
        assert!(self.asked().contains(&Request::DeleteEverything));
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
