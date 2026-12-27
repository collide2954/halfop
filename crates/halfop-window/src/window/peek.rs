//! The way to a chat that stays unread: what opens, moves and closes the card.

use std::rc::{Rc, Weak};

use adw::prelude::*;
use gettextrs::ngettext;
use gtk::glib;
use halfop_link::Request;

use super::{Page, Window};
use crate::completion;
use crate::lists::Layout;
use crate::menu::{self, ChatChoice};
use crate::model::{Pane, Place};
use crate::peek::{Card, Handlers};
use crate::sidebar::{self, News};

impl Window {
    pub(super) fn card(
        split: &adw::NavigationSplitView,
        pages: [&adw::ToolbarView; 2],
        weak: &Weak<Self>,
    ) -> Rc<Card> {
        // The card is as narrow as a phone.
        let layout = Layout::default();
        layout.set_narrow(true);
        let conversation = Self::conversation(&layout, weak, Pane::Peek);
        let (opened, marked, closed) = (weak.clone(), weak.clone(), weak.clone());
        let handlers = Handlers {
            open: Box::new(move || {
                if let Some(window) = opened.upgrade()
                    && let Some(place) = window.place_in(Pane::Peek)
                {
                    window.start_chat(place, None);
                    window.enter_chat();
                }
            }),
            mark_as_read: Box::new(move || {
                if let Some(window) = marked.upgrade()
                    && let Some(place) = window.place_in(Pane::Peek)
                {
                    window.mark_as_read(&place);
                }
            }),
            close: Rc::new(move || {
                if let Some(window) = closed.upgrade() {
                    window.close_peek();
                }
            }),
        };
        Card::new(split, pages, conversation, handlers)
    }

    /// Follows what the user writes in both fields.
    pub(super) fn connect_fields(self: &Rc<Self>) {
        for pane in Pane::ALL {
            let weak = Rc::downgrade(self);
            let field = &self.talk(pane).0.field;
            field.connect_changed(move || {
                if let Some(window) = weak.upgrade() {
                    window.keep_draft_soon(pane);
                }
            });
            let weak = Rc::downgrade(self);
            field.complete_with(move |word, reach| {
                let Some(window) = weak.upgrade() else { return Vec::new() };
                let now = glib::real_time() / 1000;
                completion::choices(&window.model.borrow(), pane, word, reach, now)
            });
        }
    }

    pub(super) fn connect_chat_menu(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        menu::connect_chats(&self.frame, move |place, choice| {
            let Some(window) = weak.upgrade() else { return };
            match choice {
                ChatChoice::Peek => window.peek(place),
                ChatChoice::MarkAsRead => window.mark_as_read(&place),
                ChatChoice::Close => {
                    let Place { network, chat } = place;
                    window.link.send(Request::Close { network, chat });
                }
            }
        });
    }

    pub(super) fn is_peeking(&self) -> bool {
        self.model.borrow().peek.is_some()
    }

    /// The page of a network has nothing unread, and the user already sees the open chat.
    pub(super) fn can_peek(&self, place: &Place) -> bool {
        let is_open = self.model.borrow().open.as_ref().is_some_and(|open| open.place == *place);
        let is_visible = self.page.get() == Some(Page::Chats)
            && (!self.split.is_collapsed() || self.split.shows_content())
            && !self.header.search.is_active();
        let is_page = place.chat.is_empty();
        !(is_page || is_open && is_visible)
    }

    /// Shows a chat in the card. Where that makes no sense, the chat opens.
    pub(super) fn peek(&self, place: Place) {
        let is_known = self.model.borrow().chat(&place).is_some();
        if !is_known || !self.can_peek(&place) {
            self.open_or_join(place);
            return;
        }
        if !self.is_peeking() {
            let focus = self.card.view.root().and_then(|root| root.focus());
            self.before.replace(focus.map(|focus| focus.downgrade()));
        }
        self.show_peek(&place);
        self.card.conversation.field.focus();
    }

    fn show_peek(&self, place: &Place) {
        self.show_draft(Pane::Peek, place);
        let request = self.model.borrow_mut().peek(place);
        self.card.rows.take();
        self.card.conversation.clear();
        self.show_card();
        self.show_chats();
        if let Some(request) = request {
            self.link.send(request);
        }
    }

    /// Asks for the lines in the card again.
    pub(super) fn peek_again(&self) {
        if let Some(place) = self.place_in(Pane::Peek) {
            self.model.borrow_mut().peek = None;
            self.show_peek(&place);
        }
    }

    /// Shows the name and the buttons of the card, or closes it when its chat is gone.
    pub(super) fn show_card(&self) {
        let model = self.model.borrow();
        let Some(place) = model.peek.as_ref().map(|peek| &peek.place) else {
            drop(model);
            self.end_peek();
            return;
        };
        self.card.show_chat(place, model.chat(place));
        let nick = model.network(&place.network).map_or("", |network| &network.nick);
        self.card.conversation.field.set_chat(&super::field_hint(place), nick);
        if !self.card.is_open() {
            self.card.set_open(true);
        }
    }

    pub(super) fn close_peek(&self) {
        if self.is_peeking() {
            self.keep_drafts();
            self.model.borrow_mut().peek = None;
            self.end_peek();
        }
    }

    /// Hides the card, and gives the focus back.
    fn end_peek(&self) {
        if !self.card.is_open() {
            return;
        }
        self.memory.borrow_mut().drafts.set_current(Pane::Peek, None);
        let had_focus = self.card.has_focus();
        self.card.set_open(false);
        let before = self.before.take().and_then(|before| before.upgrade());
        if had_focus && !before.is_some_and(|before| before.is_mapped() && before.grab_focus()) {
            if self.conversation.column.is_mapped() {
                self.conversation.field.focus();
            } else {
                self.sidebar.focus();
            }
        }
        self.show_chats();
        // What arrived meanwhile counts as read from now on.
        self.conversation.report();
    }

    pub(super) fn mark_as_read(&self, place: &Place) {
        let request = self.model.borrow_mut().mark_as_read(place);
        if let Some(request) = request {
            self.link.send(request);
        }
        // The button below the visible messages goes away.
        for pane in Pane::ALL {
            self.talk(pane).0.report();
        }
    }

    /// Moves to another chat, or only the card if it is there.
    pub(super) fn step_pane(&self, by: isize) {
        if self.is_peeking() {
            self.step_peek(by);
        } else {
            self.step(by);
        }
    }

    /// Moves the card to the next unread chat in the list. The chats on the way stay unread.
    fn step_peek(&self, by: isize) {
        let next = {
            let model = self.model.borrow();
            let current = model.peek.as_ref().map(|peek| &peek.place);
            let open = model.open.as_ref().map(|open| &open.place);
            let folded = &self.memory.borrow().folded_networks;
            let news = |place: &Place| model.chat(place).map_or_default(News::of).unread;
            let is_next = |place: &Place| {
                let chat = model.chat(place);
                let is_shown =
                    chat.is_some_and(|chat| sidebar::is_shown(&place.network, chat, open, folded));
                is_shown && news(place) > 0 && self.can_peek(place)
            };
            let places: Vec<_> =
                model.places().filter(|place| Some(place) == current || is_next(place)).collect();
            let index = places.iter().position(|place| Some(place) == current);
            let next = index.and_then(|index| places.get(index.checked_add_signed(by)?).cloned());
            next.map(|place| (news(&place), place))
        };
        let Some((unread, place)) = next else { return };
        let count = ngettext("%d new message", "%d new messages", unread);
        self.card.announce(&format!(
            "{}, {}",
            place.chat,
            count.replace("%d", &unread.to_string())
        ));
        self.show_peek(&place);
    }
}
