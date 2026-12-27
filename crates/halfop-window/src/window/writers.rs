//! Shows who writes in a chat, and says that the user does.

use halfop_link::Request;

use super::Window;
use crate::model::{Pane, Place};

impl Window {
    /// Shows in each field who else writes in its chat.
    pub(super) fn show_writers(&self) {
        let model = self.model.borrow();
        for pane in Pane::ALL {
            let writers = model.pane(pane).and_then(|open| model.writers.get(&open.place));
            self.talk(pane).0.field.show_writers(writers.map_or(&[], Vec::as_slice));
        }
    }

    /// Tells the background part that the user writes, if others may know it. A command is not for them.
    pub(super) fn tell_typing(&self, pane: Pane) {
        let model = self.model.borrow();
        let may_send = model.preferences.as_ref().is_some_and(|all| all.privacy.send_typing);
        let Some(Place { network, chat }) = self.place_in(pane).filter(|_| may_send) else {
            return;
        };
        let text = self.talk(pane).0.field.text();
        let is_command = text.starts_with('/') && !text.starts_with("//");
        let is_active = !text.trim().is_empty() && !is_command;
        self.link.send(Request::Typing { network, chat, is_active });
    }
}
