//! The chat that the window opens with.

use std::rc::Rc;

use super::Window;
use crate::model::Place;

impl Window {
    /// Opens the chat of the last time. If it is gone, the first channel opens, or the page of the network while no channel
    /// is there.
    pub(super) fn open_last(self: &Rc<Self>) {
        let place = {
            let model = self.model.borrow();
            let last = self.memory.borrow().open.clone();
            let is_page = |place: &Place| place.chat.is_empty();
            last.filter(|place| model.chat(place).is_some())
                .or_else(|| model.places().find(|place| !is_page(place)))
                .or_else(|| model.places().next())
        };
        if let Some(place) = place {
            self.start_chat(place, None);
        }
    }
}
