//! What the line above each field says about the people who write, and about the text of the user.

use halfop_link::Request;

use super::Window;
use crate::model::{Pane, Place};
use crate::sending::{self, Goal};

impl Window {
    /// Shows in each field who else writes in its chat, or that the person of a private chat is not there.
    pub(super) fn show_writers(&self) {
        let model = self.model.borrow();
        for pane in Pane::ALL {
            let writers = model.pane(pane).and_then(|open| model.writers.get(&open.place));
            let chat = model.pane(pane).and_then(|open| model.chat(&open.place));
            let offline = chat.filter(|chat| chat.is_offline).map(|chat| chat.name.as_str());
            self.talk(pane).0.field.show_writers(writers.map_or(&[], Vec::as_slice), offline);
        }
    }

    /// Says at each field how many messages its text needs.
    pub(super) fn show_lengths(&self) {
        let model = self.model.borrow();
        for pane in Pane::ALL {
            let field = &self.talk(pane).0.field;
            field.show_length(model.pane(pane).and_then(|open| {
                let goal = Goal { chat: &open.place.chat, room: model.room(&open.place) };
                sending::count(&field.text(), goal)
            }));
        }
    }

    /// Tells the background part that the user writes, if others may know it. A command is not for them.
    pub(super) fn tell_typing(&self, pane: Pane) {
        let model = self.model.borrow();
        let Some(Place { network, chat }) = self.place_in(pane) else { return };
        let preferences = model.preferences.as_ref();
        if !preferences.is_some_and(|all| all.sends_typing(&network, &chat)) {
            return;
        }
        let text = self.talk(pane).0.field.text();
        let is_command = text.starts_with('/') && !text.starts_with("//");
        let is_active = !text.trim().is_empty() && !is_command;
        self.link.send(Request::Typing { network, chat, is_active });
    }
}
