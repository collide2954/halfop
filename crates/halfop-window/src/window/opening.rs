//! The chat that the window opens with.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;

use super::Window;
use crate::model::Place;

/// The name of the page without a chat.
const NO_CHAT: &str = "no-chat";

/// What stands in the place of the chat after several crashes. The last chat can be the reason for them.
pub(super) fn page() -> adw::StatusPage {
    let page = adw::StatusPage::builder()
        .title(title())
        .description(gettext("It opened without your last chat. Select a chat to go on."))
        .vexpand(true)
        .build();
    page.set_icon_name(Some("dialog-warning-symbolic"));
    page
}

fn title() -> String {
    gettext("Halfop Crashed Several Times")
}

impl Window {
    /// Opens the chat of the last time. If it is gone, the first channel opens, or the page of the network while no channel
    /// is there.
    pub(super) fn open_last(self: &Rc<Self>) {
        if self.model.borrow().has_no_last {
            // A page has nothing to do with the reason for the crashes.
            if self.shown_page.get().is_none() {
                self.open_nothing();
            }
            return;
        }
        let place = {
            let model = self.model.borrow();
            let last = self.memory.borrow().open.clone();
            let is_page = |place: &Place| place.chat.is_empty();
            let is_known = |place: &Place| model.places().any(|other| other == *place);
            last.filter(is_known)
                .or_else(|| model.places().find(|place| !is_page(place)))
                .or_else(|| model.places().next())
        };
        if let Some(place) = place {
            self.load_chat(place, None);
        }
    }

    /// Leaves the choice of a chat to the user.
    fn open_nothing(&self) {
        if self.has_no_chat() {
            return;
        }
        // The next window does not need the count of the crashes to stay away from this chat.
        self.change_memory(|memory| memory.set_open(None));
        self.header.search.set_visible(false);
        self.views.set_visible_child_name(NO_CHAT);
        // A narrow window shows the reason first, and then the list behind it.
        self.split.set_show_content(true);
        self.show_members();
        self.show_chats();
        self.sidebar.focus();
        self.views.announce(&title(), gtk::AccessibleAnnouncementPriority::Medium);
    }

    /// Makes room for a chat that opens.
    pub(super) fn leave_opening(&self) {
        let shown = self.views.visible_child_name();
        // The search closes by itself.
        if !matches!(shown.as_deref(), Some("chat" | "search")) {
            self.header.search.set_visible(true);
            self.show_view();
        }
    }

    pub(super) fn has_no_chat(&self) -> bool {
        self.views.visible_child_name().as_deref() == Some(NO_CHAT)
    }
}
