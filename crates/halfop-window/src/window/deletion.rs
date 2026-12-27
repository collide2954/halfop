//! Deletes all data of the user, and then ends Halfop.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Notice, Request};

use super::{Page, Window};
use crate::link::Event;
use crate::status::Problem;
use crate::{dialogs, form};

const DELETE: &str = "delete";

/// The question, which the user answers with a word, so that nobody does this by accident.
fn question() -> (adw::AlertDialog, adw::EntryRow) {
    // Translators: The word that the user types to delete everything.
    let word = gettext("delete");
    let question = adw::AlertDialog::builder()
        .heading(gettext("Delete All Data?"))
        .body(gettext(
            "This deletes all messages, networks, settings and passwords of Halfop on this computer, and then closes it. \
             Nobody can bring them back. What you wrote to others stays with them.",
        ))
        .close_response("cancel")
        .build();
    question.add_responses(&[("cancel", &gettext("_Cancel")), (DELETE, &gettext("_Delete All"))]);
    question.set_response_appearance(DELETE, adw::ResponseAppearance::Destructive);
    question.set_response_enabled(DELETE, false);
    let entry = form::entry(&gettext("Type “{word}” to con_firm").replace("{word}", &word));
    let weak = question.downgrade();
    entry.connect_changed(move |entry| {
        if let Some(question) = weak.upgrade() {
            question.set_response_enabled(DELETE, form::text(entry).to_lowercase() == word);
        }
    });
    let group = adw::PreferencesGroup::new();
    group.add(&entry);
    question.set_extra_child(Some(&group));
    (question, entry)
}

impl Window {
    pub(super) fn ask_about_deletion(self: &Rc<Self>) {
        let (question, entry) = question();
        let weak = Rc::downgrade(self);
        question.connect_response(Some(DELETE), move |_, _| {
            if let Some(window) = weak.upgrade() {
                window.delete_everything();
            }
        });
        dialogs::ask_for(&question, &entry, &self.frame);
    }

    fn delete_everything(&self) {
        // From here on, the window writes nothing to the disk.
        self.memory.borrow_mut().stop_saving();
        self.leftovers.replace(Some(Vec::new()));
        self.settings.close();
        self.link.send(Request::DeleteEverything);
        self.blank.show(&Problem::new(gettext("Deleting…"), None));
        self.show_page(Page::Blank);
    }

    /// Waits for the end of the deletion, and closes the window if nothing stays. The result says whether the event belongs
    /// to a deletion.
    pub(super) fn follow_deletion(&self, event: &Event) -> bool {
        let texts = {
            let mut leftovers = self.leftovers.borrow_mut();
            let Some(texts) = &mut *leftovers else { return false };
            if let Event::Notice(notice) = event {
                if let Notice::Problem { text, .. } = &**notice {
                    texts.push(text.clone());
                }
                return true;
            }
            texts.clone()
        };
        if texts.is_empty() {
            self.leave();
        } else {
            let text = gettext("Halfop could not delete everything. {problems}");
            let text = text.replace("{problems}", &texts.join("\n"));
            self.blank.show(&Problem::warning(text, None));
        }
        true
    }
}
