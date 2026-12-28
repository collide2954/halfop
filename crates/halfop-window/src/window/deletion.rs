//! Deletes all data of the user, and then ends Halfop.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Notice, Request};

use super::{Page, Window};
use crate::form;
use crate::link::Event;
use crate::status::Problem;
use crate::steps::{self, Question};

/// The question, which the user answers with a word, so that nobody does this by accident.
fn question() -> (Question, adw::EntryRow) {
    // Translators: The word that the user types to delete everything.
    let word = gettext("delete");
    let entry = form::entry(&gettext("Type “{word}” to con_firm").replace("{word}", &word));
    let text = gettext(
        "All messages, networks, settings and passwords go from this computer, and Halfop closes. \
         Nobody can bring them back.",
    );
    let question =
        steps::question(&gettext("Delete All Data?"), &text, Some(&entry), &gettext("_Delete All"));
    question.button.set_sensitive(false);
    let button = question.button.clone();
    entry.connect_changed(move |entry| {
        button.set_sensitive(form::text(entry).to_lowercase() == word);
    });
    (question, entry)
}

impl Window {
    /// Asks on a page of the settings, where the user wants to do this.
    pub(super) fn ask_about_deletion(self: &Rc<Self>) {
        let Some(settings) = self.settings.dialog() else { return };
        let (question, entry) = question();
        let weak = Rc::downgrade(self);
        question.button.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                window.delete_everything();
            }
        });
        settings.push_subpage(&question.page);
        entry.grab_focus();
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
