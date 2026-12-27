//! Saves messages, each with a note.

use std::rc::Rc;

use gettextrs::{gettext, ngettext};
use halfop_link::{Line, Request};

use super::Window;
use crate::model::Place;
use crate::{dialogs, message};

impl Window {
    /// Saves the messages that are not saved yet. The notes of the others stay.
    pub(super) fn save(self: &Rc<Self>, place: &Place, lines: &[Line]) {
        let new: Vec<_> = lines.iter().filter(|line| line.note.is_none()).cloned().collect();
        if !self.can_save() {
            return;
        }
        for line in &new {
            self.send_note(place, line.id, String::new());
        }
        let count = u32::try_from(new.len()).unwrap_or(u32::MAX);
        let text = ngettext("Message saved", "%d messages saved", count);
        let toast = adw::Toast::new(&text.replace("%d", &count.to_string()));
        if let [line] = &new[..] {
            toast.set_button_label(Some(&gettext("Add _Note")));
            let (weak, place, line) = (Rc::downgrade(self), place.clone(), line.clone());
            toast.connect_button_clicked(move |_| {
                if let Some(window) = weak.upgrade() {
                    window.ask_note(place.clone(), &line);
                }
            });
        }
        self.notices().add_toast(toast);
    }

    /// Takes messages from the saved ones. The user can take that back, also with the notes.
    pub(super) fn unsave(self: &Rc<Self>, place: Place, lines: &[Line]) {
        if !self.can_save() {
            return;
        }
        let old = lines.iter().filter_map(|line| Some((line.id, line.note.clone()?)));
        let old: Vec<_> = old.collect();
        for (line, _) in &old {
            let Place { network, chat } = place.clone();
            self.link.send(Request::Unsave { network, chat, line: *line });
        }
        let toast = adw::Toast::new(&gettext("Removed from the saved messages"));
        toast.set_button_label(Some(&gettext("_Undo")));
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                for (line, note) in &old {
                    window.send_note(&place, *line, note.clone());
                }
            }
        });
        self.notices().add_toast(toast);
    }

    pub(super) fn ask_note(self: &Rc<Self>, place: Place, line: &Line) -> adw::AlertDialog {
        let (weak, id) = (Rc::downgrade(self), line.id);
        let note = line.note.as_deref().unwrap_or_default();
        let (question, entry) = message::note_question(note, move |note| {
            if let Some(window) = weak.upgrade().filter(|window| window.can_save()) {
                window.send_note(&place, id, note);
            }
        });
        dialogs::ask_for(&question, &entry, &self.frame);
        question
    }

    fn send_note(&self, place: &Place, line: i64, note: String) {
        let Place { network, chat } = place.clone();
        self.link.send(Request::Save { network, chat, line, note });
    }

    fn can_save(&self) -> bool {
        let is_open = self.link.is_open();
        if !is_open {
            self.show_problem(&gettext("Not saved, because Halfop does not run in the background"));
        }
        is_open
    }
}
