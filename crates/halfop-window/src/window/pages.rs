//! The pages with messages of all chats. They stand in the place of the open chat, which stays open behind them.

use std::rc::{Rc, Weak};

use adw::prelude::*;
use halfop_link::{Hit, Line, Notice};

use super::Window;
use crate::hits;
use crate::lists::Layout;
use crate::model::Place;
use crate::page::{Handlers, MessagePage, Subject};
use crate::requests::waiting;
use crate::rows::Clock;
use crate::sidebar::{News, Page};

impl Window {
    pub(super) fn message_page(
        subject: Subject,
        layout: &Layout,
        clock: Clock,
        weak: &Weak<Self>,
    ) -> Rc<MessagePage> {
        let (sender, more, reader) = (weak.clone(), weak.clone(), weak.clone());
        let go_on = move || {
            if let Some(window) = more.upgrade() {
                window.page_of(subject).go_on();
            }
        };
        let handlers = Handlers {
            hits: Self::hit_handlers(weak, go_on),
            send: Box::new(move |request| {
                if let Some(window) = sender.upgrade() {
                    window.link.send(request);
                }
            }),
            is_read: Box::new(move |hit| {
                reader.upgrade().is_some_and(|window| window.has_read(hit))
            }),
        };
        MessagePage::new(subject, layout, clock, handlers)
    }

    /// What the user does in a list of messages outside of their chats.
    pub(super) fn hit_handlers(weak: &Weak<Self>, more: impl Fn() + 'static) -> hits::Handlers {
        let (opened, chosen) = (weak.clone(), weak.clone());
        hits::Handlers {
            open: Box::new(move |place, line| {
                if let Some(window) = opened.upgrade() {
                    window.open_found(place, line);
                }
            }),
            more: Box::new(more),
            act: Box::new(move |deed, place: Place, line: Line| {
                if let Some(window) = chosen.upgrade() {
                    window.act_in(place, deed, &[line]);
                }
            }),
        }
    }

    fn has_read(&self, hit: &Hit) -> bool {
        let place = Place { network: hit.network.clone(), chat: hit.chat.clone() };
        // Nothing in a closed chat is new.
        self.model.borrow().chat(&place).is_none_or(|chat| hit.line.id <= chat.seen)
    }

    pub(super) const fn page_of(&self, subject: Subject) -> &Rc<MessagePage> {
        match subject {
            Subject::Mentions => &self.mentions,
            Subject::Saved => &self.saved,
        }
    }

    /// The pages in the list, each with the number beside it. An empty one stays while it is open.
    pub(super) fn listed_pages(&self) -> Vec<(Page, u32)> {
        let model = self.model.borrow();
        let requests = u32::try_from(waiting(&model.networks).len()).unwrap_or(u32::MAX);
        let requests = (requests > 0).then_some((Page::Requests, requests));
        let has_saved = model.saved > 0 || self.shown_page.get() == Some(Subject::Saved);
        let saved = has_saved.then_some((Page::Saved, 0));
        let mentions = (Page::Mentions, self.unread_mentions());
        requests.into_iter().chain([mentions]).chain(saved).collect()
    }

    /// The page in the place of the chat, or the one to which the open chat belongs.
    pub(super) fn current_page(&self) -> Option<Page> {
        let in_requests = self.is_in_requests.get().then_some(Page::Requests);
        self.shown_page.get().map(Page::from).or(in_requests)
    }

    pub(super) fn unread_mentions(&self) -> u32 {
        let model = self.model.borrow();
        let chats = model.networks.iter().flat_map(|network| &network.chats);
        let mentions = chats.filter(|chat| chat.is_channel).map(|chat| News::of(chat).count);
        mentions.fold(0, u32::saturating_add)
    }

    pub(super) fn open_page(self: &Rc<Self>, page: Page) {
        match page {
            Page::Requests => self.open_requests(),
            Page::Mentions => self.open_messages(Subject::Mentions),
            Page::Saved => self.open_messages(Subject::Saved),
        }
    }

    fn open_messages(self: &Rc<Self>, subject: Subject) {
        self.close_peek();
        self.wanted_line.take();
        self.header.search.set_active(false);
        let last = self.shown_page.replace(Some(subject));
        if last == Some(subject) {
            return;
        }
        if let Some(last) = last {
            self.page_of(last).stop();
        }
        self.leave_opening();
        // No chat is open behind the requests.
        if self.shows_requests() {
            self.is_in_requests.set(false);
            self.open_last();
        }
        self.page_of(subject).start();
        self.show_place();
    }

    /// Opens the mentions as soon as the chats are known, as the menu of the icon wants it.
    pub fn open_mentions(self: &Rc<Self>) {
        self.wants_mentions.set(true);
        self.follow_wanted_page();
    }

    pub(super) fn follow_wanted_page(self: &Rc<Self>) {
        let has_networks = !self.model.borrow().networks.is_empty();
        if has_networks && self.wants_mentions.take() {
            self.open_page(Page::Mentions);
            self.enter_chat();
        }
    }

    /// Goes back from a page to the open chat, or to the requests.
    pub(super) fn leave_page(&self) {
        if let Some(page) = self.shown_page.take() {
            self.page_of(page).stop();
            self.show_place();
        }
    }

    /// Shows the page or the chat, with all that stands around it.
    fn show_place(&self) {
        self.show_view();
        self.show_members();
        self.show_chats();
        self.show_header();
    }

    /// Shows the search, a page or the chat, whichever is in front.
    pub(super) fn show_view(&self) {
        let page = self.shown_page.get().map(|page| self.page_of(page));
        if self.header.search.is_active() {
            self.views.set_visible_child(&self.search.view);
        } else if let Some(page) = page {
            self.views.set_visible_child(&page.view);
        } else if self.shows_requests() {
            self.views.set_visible_child(&self.requests.view);
        } else {
            self.views.set_visible_child(&self.conversation.column);
        }
    }

    /// The page behind the search asks for nothing, because the background part does one search at a time.
    pub(super) fn rest_page(&self, rests: bool) {
        let Some(page) = self.shown_page.get().map(|page| self.page_of(page)) else { return };
        if rests { page.stop() } else { page.start() }
    }

    /// Gives an answer to the list that asked for it.
    pub(super) fn add_found(&self, number: u64, hits: Vec<Hit>, next: Option<i64>) {
        let pages = [&self.mentions, &self.saved];
        match pages.into_iter().find(|page| page.awaits(number)) {
            Some(page) => page.add(number, hits, next),
            None => self.search.add(number, hits, next),
        }
    }

    /// The pages and the search follow what happens in the chats.
    pub(super) fn follow_messages(&self, notice: &Notice) {
        for page in [&self.mentions, &self.saved] {
            page.follow(notice);
        }
        self.search.follow(notice);
    }
}
