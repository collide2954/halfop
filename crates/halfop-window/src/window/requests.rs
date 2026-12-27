//! Shows who waits for a first answer.

use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use halfop_link::Request;

use super::Window;
use crate::conversation::Conversation;
use crate::dialogs;
use crate::model::Place;
use crate::requests::{self, Bar, Choice, Page, waiting};

/// The name of the page in the place of the chat.
const REQUESTS: &str = "requests";

impl Window {
    /// The page with everyone who waits, and the bar above the message field.
    pub(super) fn requests(
        views: &gtk::Stack,
        conversation: &Conversation,
        weak: &Weak<Self>,
    ) -> (Page, Bar) {
        let (opener, chooser) = (weak.clone(), weak.clone());
        let page = Page::new(move |place| {
            if let Some(window) = opener.upgrade() {
                window.start_chat(place, None);
                window.enter_chat();
            }
        });
        let bar = Bar::new(move |choice| {
            if let Some(window) = chooser.upgrade() {
                window.decide(choice);
            }
        });
        views.add_named(&page.view, Some(REQUESTS));
        conversation.column.insert_child_after(&bar.view, Some(&conversation.notices));
        (page, bar)
    }

    /// Shows everyone who waits, in the place of the chat.
    pub(super) fn open_requests(&self) {
        self.close_peek();
        self.leave_page();
        self.header.search.set_active(false);
        // The search is for the open chat first, and there is none.
        self.header.search.set_visible(false);
        self.remember_chat();
        self.keep_drafts();
        self.model.borrow_mut().open = None;
        self.is_in_requests.set(true);
        self.show_view();
        self.show_members();
        self.show_chats();
        self.show_header();
        self.show_status();
    }

    /// The user is on the page of the requests, or on another page that they opened from there, and not in a request.
    pub(super) fn shows_requests(&self) -> bool {
        self.is_in_requests.get() && self.model.borrow().open.is_none()
    }

    /// Goes to another request after one is gone. Without any, the last chat opens.
    pub(super) fn open_next(self: &Rc<Self>) {
        let is_waiting = !waiting(&self.model.borrow().networks).is_empty();
        if self.is_in_requests.get() && is_waiting && self.shown_page.get().is_none() {
            self.open_requests();
        } else {
            self.is_in_requests.set(false);
            self.leave_opening();
            self.open_last();
        }
    }

    /// Follows a change of the requests, or of the open chat.
    pub(super) fn follow_requests(&self) {
        let (waiting, has_networks, open) = {
            let model = self.model.borrow();
            let open = model.open.as_ref().map(|open| {
                let is_request = model.chat(&open.place).is_some_and(|chat| chat.request.is_some());
                (open.place.chat.clone(), is_request)
            });
            (waiting(&model.networks), model.networks.len() > 1, open)
        };
        let now = glib::real_time() / 1000;
        self.requests.show(waiting, has_networks, &self.clock.borrow(), now);
        let Some((nick, is_request)) = open else { return };
        self.is_in_requests.set(is_request);
        self.request_bar.show(is_request.then_some(nick.as_str()));
    }

    fn decide(self: &Rc<Self>, choice: Choice) {
        let place = self.model.borrow().open.as_ref().map(|open| open.place.clone());
        let Some(Place { network, chat }) = place else { return };
        match choice {
            Choice::Accept => {
                self.link.send(Request::AcceptPerson { network, chat });
                self.conversation.field.focus();
            }
            Choice::Ignore => self.ignore(network, chat),
            Choice::Delete => {
                let link = self.link.clone();
                let nick = chat.clone();
                let question = requests::question(&nick, move || {
                    let (network, chat) = (network.clone(), chat.clone());
                    link.send(Request::DeleteRequest { network, chat });
                });
                dialogs::ask(&question, &self.frame);
            }
        }
    }
}
