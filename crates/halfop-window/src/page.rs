//! A page with messages of all chats: those that mention the user, or those that the user saved.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use halfop_link::{Hit, Line, Notice, Query, Request, Term};

use crate::hits::{self, Hits};
use crate::lists::Layout;
use crate::results::{self, Search};
use crate::rows::Clock;
use crate::sidebar;
use crate::skeleton::{self, Skeleton};

const ALL: &str = "all";
const UNREAD: &str = "unread";

/// The messages that a page has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Mentions,
    Saved,
}

impl From<Subject> for sidebar::Page {
    fn from(subject: Subject) -> Self {
        match subject {
            Subject::Mentions => Self::Mentions,
            Subject::Saved => Self::Saved,
        }
    }
}

pub struct Handlers {
    pub hits: hits::Handlers,
    pub send: Box<dyn Fn(Request)>,
    /// Whether the user has read a message in its chat.
    pub is_read: Box<dyn Fn(&Hit) -> bool>,
}

pub struct MessagePage {
    /// The page with its notices.
    pub view: adw::ToastOverlay,
    subject: Subject,
    /// All messages, or only the unread ones.
    scope: adw::ToggleGroup,
    stack: gtk::Stack,
    nothing: adw::StatusPage,
    skeleton: Skeleton,
    hits: Rc<Hits>,
    search: RefCell<Search>,
    clock: RefCell<Clock>,
    is_open: Cell<bool>,
    /// The number of unread mentions.
    count: Cell<u32>,
    send: Box<dyn Fn(Request)>,
    is_read: Box<dyn Fn(&Hit) -> bool>,
}

impl MessagePage {
    pub fn new(subject: Subject, layout: &Layout, clock: Clock, handlers: Handlers) -> Rc<Self> {
        let (icon, title) = sidebar::Page::from(subject).look();
        let Handlers { hits, send, is_read } = handlers;
        let hits = Hits::new(layout, &title, hits);
        let nothing = adw::StatusPage::new();
        nothing.set_icon_name(Some(icon));
        let stack = gtk::Stack::builder().vexpand(true).build();
        stack.add_named(&hits.view, Some("hits"));
        stack.add_named(&nothing, Some("nothing"));
        let skeleton = Skeleton::new(skeleton::Kind::Hits, layout);
        stack.add_named(&skeleton.page(), Some("loading"));
        let scope = adw::ToggleGroup::builder().visible(subject == Subject::Mentions).build();
        for (name, label) in [(ALL, gettext("All")), (UNREAD, gettext("Unread"))] {
            scope.add(adw::Toggle::builder().name(name).label(label).build());
        }
        scope.set_active_name(Some(ALL));
        scope.set_halign(gtk::Align::Start);
        scope.set_margin_start(12);
        scope.set_margin_top(6);
        scope.set_margin_bottom(6);
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["conversation", "search"])
            .build();
        content.append(&scope);
        content.append(&stack);
        let view = adw::ToastOverlay::new();
        view.set_child(Some(&content));
        let page = Rc::new(Self {
            view,
            subject,
            scope,
            stack,
            nothing,
            skeleton,
            hits,
            search: RefCell::default(),
            clock: RefCell::new(clock),
            is_open: Cell::default(),
            count: Cell::default(),
            send,
            is_read,
        });
        let weak = Rc::downgrade(&page);
        page.scope.connect_active_name_notify(move |_| {
            if let Some(page) = weak.upgrade().filter(|page| page.is_open.get()) {
                page.start();
            }
        });
        page
    }

    fn shows_all(&self) -> bool {
        self.scope.active_name().is_none_or(|name| name == ALL)
    }

    /// The searches for the page. The unread messages have one of their own, because they come first.
    fn queries(&self) -> Vec<Query> {
        let query = |wanted: &[Term], excluded: &[Term]| Query {
            wanted: wanted.to_vec(),
            excluded: excluded.to_vec(),
            has_neighbors: true,
            ..Query::default()
        };
        match self.subject {
            Subject::Saved => vec![Query { has_neighbors: false, ..query(&[Term::Saved], &[]) }],
            Subject::Mentions => {
                let mut queries = vec![query(&[Term::Mention, Term::Unread], &[Term::Private])];
                if self.shows_all() {
                    queries.push(query(&[Term::Mention], &[Term::Unread, Term::Private]));
                }
                queries
            }
        }
    }

    /// Shows the newest messages. Those of the last time stay until the new ones are there.
    pub fn start(&self) {
        self.is_open.set(true);
        let request = self.search.borrow_mut().start(self.queries());
        self.ask(request);
        self.show();
    }

    pub fn stop(&self) {
        self.is_open.set(false);
        self.search.borrow_mut().pause();
    }

    /// Whether this page waits for the answer with this number.
    pub fn awaits(&self, number: u64) -> bool {
        self.search.borrow().awaits(number)
    }

    pub fn focus(&self) {
        if self.nothing.is_mapped() {
            self.nothing.child_focus(gtk::DirectionType::TabForward);
        } else {
            self.hits.focus();
        }
    }

    pub fn set_clock(&self, clock: Clock) {
        self.clock.replace(clock);
        self.show();
    }

    /// The start of a search among the messages of this page.
    pub const fn filter(&self) -> &'static str {
        match self.subject {
            Subject::Mentions => "is:mention ",
            Subject::Saved => "is:saved ",
        }
    }

    /// Asks for older messages.
    pub fn go_on(&self) {
        let request = self.search.borrow_mut().go_on();
        self.ask(request);
    }

    fn ask(&self, request: Option<Request>) {
        if let Some(request) = request {
            (self.send)(request);
        }
    }

    /// Takes an answer of the background part.
    pub fn add(&self, number: u64, hits: Vec<Hit>, next: Option<i64>) {
        if self.search.borrow_mut().add(number, hits, next) {
            let request = self.search.borrow_mut().fill();
            self.ask(request);
            self.show();
        }
    }

    /// Follows the number of unread mentions. Another window can make old ones new again.
    pub fn show_count(&self, count: u32) {
        let is_more = self.count.replace(count) < count;
        if !self.is_open.get() {
            return;
        }
        if is_more {
            let request = self.search.borrow_mut().look_again();
            self.ask(request);
        }
        self.show();
    }

    /// Follows what changes in the chats.
    pub fn follow(&self, notice: &Notice) {
        if !self.is_open.get() {
            return;
        }
        match notice {
            Notice::Line { network, chat, line } => self.follow_line(network, chat, line),
            Notice::LineChanged { network, chat, line } => {
                let belongs = match self.subject {
                    Subject::Mentions => line.is_mention,
                    Subject::Saved => line.note.is_some(),
                };
                let mut search = self.search.borrow_mut();
                let is_changed = if self.subject == Subject::Saved && belongs {
                    let (network, chat, line) = (network.clone(), chat.clone(), line.clone());
                    search.put(Hit { network, chat, line, before: None, after: None });
                    true
                } else if belongs || !search.has(line.id) {
                    search.change(line)
                } else {
                    search.remove(line.id)
                };
                drop(search);
                if is_changed {
                    self.show();
                }
            }
            Notice::LineRemoved { line, .. } => {
                if self.search.borrow_mut().remove(*line) {
                    self.show();
                }
            }
            Notice::Erased { extent, .. } => {
                if self.search.borrow_mut().erase(extent) {
                    self.show();
                }
            }
            Notice::Networks { .. }
            | Notice::NetworkRemoved { .. }
            | Notice::LinesChanged { .. } => self.start(),
            _ => {}
        }
    }

    /// A new line can mention the user, or stand below a mention.
    fn follow_line(&self, network: &str, chat: &str, line: &Line) {
        if self.subject != Subject::Mentions {
            return;
        }
        if line.is_mention {
            let request = self.search.borrow_mut().look_again();
            self.ask(request);
        }
        if self.search.borrow_mut().follow(network, chat, line) {
            self.show();
        }
    }

    /// Shows the messages, of which other ones can be read now.
    fn show(&self) {
        let search = self.search.borrow();
        let now = glib::real_time() / 1000;
        let is_mentions = self.subject == Subject::Mentions;
        let is_old = |hit: &Hit| is_mentions && (self.is_read)(hit);
        let mut rows = results::page_rows(&search, is_old, &self.clock.borrow(), now);
        if !self.shows_all() {
            rows = results::without_old(rows);
        }
        self.hits.show(&rows);
        let is_empty = rows.is_empty() && !search.is_running();
        self.skeleton.follow(rows.is_empty() && search.is_running());
        self.scope.set_visible(is_mentions && !(is_empty && self.shows_all()));
        if !rows.is_empty() {
            let had_focus = self.nothing.focus_child().is_some();
            self.stack.set_visible_child_name("hits");
            if had_focus {
                self.hits.focus();
            }
        } else if search.is_running() {
            self.stack.set_visible_child_name("loading");
        } else {
            let (title, text) = self.empty_texts();
            self.nothing.set_title(&title);
            self.nothing.set_description(Some(text.as_str()).filter(|text| !text.is_empty()));
            self.stack.set_visible_child_name("nothing");
        }
    }

    fn empty_texts(&self) -> (String, String) {
        match self.subject {
            Subject::Mentions if self.shows_all() => (gettext("No Mentions"), String::new()),
            Subject::Mentions => (gettext("No Unread Mentions"), String::new()),
            Subject::Saved => (
                gettext("No Saved Messages"),
                gettext("Select Save in the menu of a message to keep it here with a note."),
            ),
        }
    }

    /// The number of rows for messages that the user has read.
    #[cfg(test)]
    pub fn old_count(&self) -> usize {
        self.hits.entries().iter().filter(|(_, entry)| entry.is_old).count()
    }

    #[cfg(test)]
    pub fn open_nth(&self, place: usize) {
        self.hits.open_nth(place);
    }

    #[cfg(test)]
    pub fn press_key(&self, key: gtk::gdk::Key, state: gtk::gdk::ModifierType) -> bool {
        self.hits.take_key(key, state)
    }
}
