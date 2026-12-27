//! The messages of a chat, with the field below them.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, glib};

use crate::field::Field;
use crate::lists::{self, Layout, List, after_layout};
use crate::rows::Row;

/// The distance to the end, in pixels, at which the user still reads the newest messages.
const NEAR: f64 = 24.0;

/// What a conversation reports to its owner.
pub struct Handlers {
    /// The user clicked the row of people that starts with this line.
    pub open_people: Box<dyn Fn(i64)>,
    /// The user pressed Enter in the field.
    pub send: Box<dyn Fn()>,
    /// Other messages are visible now.
    pub moved: Box<dyn Fn()>,
}

pub struct Conversation {
    pub column: gtk::Box,
    pub field: Field,
    messages: List,
    scroll: gtk::ScrolledWindow,
    /// Stands in place of the messages while there are none.
    empty: gtk::Label,
    /// Goes to the first message below the visible ones that the user has not seen.
    news: gtk::Button,
    news_text: adw::ButtonContent,
    /// The line of the first of these messages.
    first_new: Cell<i64>,
    /// The list follows new messages.
    follows: Cell<bool>,
    /// The number of the current jump. A jump needs several frames, and another one can replace it.
    jump: Cell<u32>,
    is_jumping: Cell<bool>,
    /// A report about other visible messages waits for the next frame.
    is_reporting: Cell<bool>,
    moved: Box<dyn Fn()>,
    /// The visible rows, in which the button finds its message.
    rows: RefCell<Vec<Row>>,
}

impl Conversation {
    pub fn new(layout: &Layout, handlers: Handlers) -> Rc<Self> {
        let Handlers { open_people, send, moved } = handlers;
        let conversation = Rc::new_cyclic(|weak: &Weak<Self>| {
            let messages = lists::messages(layout, open_people);
            // A short conversation stands directly above the field, as a long one does.
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .vexpand(true)
                .valign(gtk::Align::End)
                .child(&messages.view)
                .build();
            let empty = gtk::Label::builder()
                .label(gettext("No messages yet"))
                .css_classes(["empty", "quiet"])
                .visible(false)
                .build();
            let news_text = adw::ButtonContent::builder().icon_name("go-down-symbolic").build();
            let news = gtk::Button::builder()
                .child(&news_text)
                .tooltip_text(gettext("Go to the first new message"))
                .halign(gtk::Align::Center)
                .valign(gtk::Align::End)
                .css_classes(["news"])
                .visible(false)
                .build();
            let weak = weak.clone();
            news.connect_clicked(move |_| {
                if let Some(conversation) = weak.upgrade() {
                    conversation.go_to_news();
                }
            });
            let middle = gtk::Overlay::builder().vexpand(true).child(&scroll).build();
            middle.add_overlay(&empty);
            middle.add_overlay(&news);
            let field = Field::new(send);
            let column = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["conversation"])
                .build();
            column.append(&middle);
            column.append(&field.area);
            Self {
                column,
                field,
                messages,
                scroll,
                empty,
                news,
                news_text,
                first_new: Cell::default(),
                follows: Cell::new(true),
                jump: Cell::default(),
                is_jumping: Cell::default(),
                is_reporting: Cell::default(),
                moved,
                rows: RefCell::default(),
            }
        });
        conversation.connect();
        conversation
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(conversation) = weak.upgrade() {
                conversation.scrolled();
            }
        });
        // Another size of the window moves the end of the list away from a user who reads there.
        let weak = Rc::downgrade(self);
        self.scroll.vadjustment().connect_changed(move |_| {
            if let Some(conversation) = weak.upgrade()
                && conversation.follows()
                && conversation.to_end() > 0.0
            {
                conversation.stay_at_end();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(conversation) = weak.upgrade() else { return glib::Propagation::Proceed };
            // In a text, the key goes to the end of its line.
            let is_end = matches!(key, gdk::Key::End | gdk::Key::KP_End) && state.is_empty();
            if !is_end || !conversation.field.text().is_empty() {
                return glib::Propagation::Proceed;
            }
            conversation.go_to_end();
            glib::Propagation::Stop
        });
        self.column.add_controller(keys);
    }

    /// Whether the user reads the newest messages.
    pub fn follows(&self) -> bool {
        self.follows.get() && !self.is_jumping.get()
    }

    /// The last message that the user can see in full.
    pub fn last_visible(&self) -> Option<i64> {
        self.messages.last_visible(&self.scroll)
    }

    /// Whether the messages above the first one are needed soon.
    pub fn is_near_start(&self) -> bool {
        let adjustment = self.scroll.vadjustment();
        !self.is_jumping.get() && adjustment.value() < adjustment.page_size()
    }

    pub fn set_twelve_hours(&self, is_twelve: bool) {
        if is_twelve {
            self.messages.view.add_css_class("twelve");
        } else {
            self.messages.view.remove_css_class("twelve");
        }
    }

    /// Removes the messages of the last chat, before those of the next one come.
    pub fn clear(&self) {
        self.stop_jump();
        self.follows.set(true);
        self.show(&[], false);
        self.show_news(0, 0, false);
    }

    /// Shows the rows. An answer with an empty list is ready too.
    pub fn show(&self, rows: &[Row], is_ready: bool) {
        self.messages.show(rows);
        self.rows.replace(rows.to_vec());
        self.empty.set_visible(is_ready && rows.is_empty());
        if self.follows() {
            self.scroll_to_end();
        }
    }

    /// Shows the first rows of a chat, from the start of the new messages.
    pub fn open(self: &Rc<Self>, rows: &[Row]) {
        self.show(rows, true);
        let start = rows.iter().position(|row| *row == Row::Unread);
        if let Some(start) = start {
            // The message above the line says what the new ones answer.
            self.go_to(start.saturating_sub(1));
        }
    }

    /// Adds rows at the top without a jump of the visible ones.
    pub fn show_older(self: &Rc<Self>, rows: &[Row]) {
        let adjustment = self.scroll.vadjustment();
        let from_end = adjustment.upper() - adjustment.value();
        self.show(rows, true);
        let weak = Rc::downgrade(self);
        after_layout(&self.messages.view, move || {
            if let Some(conversation) = weak.upgrade() {
                let adjustment = conversation.scroll.vadjustment();
                adjustment.set_value(adjustment.upper() - from_end);
            }
        });
    }

    /// Shows rows with another height at the same place.
    pub fn show_in_place(&self, rows: &[Row]) {
        let follows = self.follows.replace(false);
        self.show(rows, true);
        self.follows.set(follows);
    }

    /// Offers the new messages below the visible ones. `first` is the first of them.
    pub fn show_news(&self, count: u32, first: i64, is_for_user: bool) {
        self.first_new.set(first);
        self.news.set_visible(count > 0 && !self.follows());
        // Translators: A button that goes to the new messages below the visible ones.
        let text = ngettext("%d new", "%d new", count).replace("%d", &count.to_string());
        self.news_text.set_label(&text);
        self.news.update_property(&[gtk::accessible::Property::Label(&text)]);
        self.news.set_css_classes(if is_for_user {
            &["news", "suggested-action"]
        } else {
            &["news", "opaque"]
        });
    }

    pub fn go_to_end(self: &Rc<Self>) {
        self.stop_jump();
        self.follows.set(true);
        self.scroll_to_end();
        self.news.set_visible(false);
        self.report();
    }

    /// The distance from the visible messages to the end of the list.
    fn to_end(&self) -> f64 {
        let adjustment = self.scroll.vadjustment();
        adjustment.upper() - adjustment.page_size() - adjustment.value()
    }

    fn scroll_to_end(&self) {
        let count = self.messages.len();
        if count > 0 {
            self.messages.view.scroll_to(count - 1, gtk::ListScrollFlags::NONE, None);
        }
    }

    /// Goes back to the end after the current layout, which is too late for another position.
    fn stay_at_end(self: &Rc<Self>) {
        let number = self.start_jump();
        let weak = Rc::downgrade(self);
        after_layout(&self.messages.view, move || {
            if let Some(conversation) = weak.upgrade().filter(|this| this.jump.get() == number) {
                conversation.go_to_end();
            }
        });
    }

    fn go_to_news(self: &Rc<Self>) {
        let first = self.first_new.get();
        let is_first = |row: &Row| matches!(row, Row::Message { line, .. } if line.id == first);
        let place = self.rows.borrow().iter().position(is_first);
        if let Some(place) = place {
            self.go_to(place);
        }
        // The button goes away, so the focus needs another place.
        self.field.focus();
    }

    /// Brings a row to the top edge, or as close to it as the end allows.
    fn go_to(self: &Rc<Self>, row: usize) {
        let number = self.start_jump();
        // From below, a list moves only until the row appears at the top edge.
        self.scroll.set_opacity(0.0);
        self.scroll_to_end();
        let weak = Rc::downgrade(self);
        after_layout(&self.messages.view, move || {
            let Some(conversation) = weak.upgrade().filter(|this| this.jump.get() == number) else {
                return;
            };
            let row = u32::try_from(row).unwrap_or(u32::MAX).min(conversation.messages.len() - 1);
            conversation.messages.view.scroll_to(row, gtk::ListScrollFlags::NONE, None);
            after_layout(&conversation.messages.view, move || {
                if let Some(conversation) = weak.upgrade().filter(|this| this.jump.get() == number)
                {
                    conversation.stop_jump();
                    conversation.scrolled();
                }
            });
        });
    }

    /// Until the jump ends, a movement of the list does not come from the user.
    fn start_jump(&self) -> u32 {
        self.stop_jump();
        self.is_jumping.set(true);
        self.jump.get()
    }

    fn stop_jump(&self) {
        self.jump.set(self.jump.get().wrapping_add(1));
        self.is_jumping.set(false);
        self.scroll.set_opacity(1.0);
    }

    fn scrolled(self: &Rc<Self>) {
        if self.is_jumping.get() {
            return;
        }
        self.follows.set(self.to_end() <= NEAR);
        self.report();
    }

    /// Says which messages are visible. The rows have their places only after the next layout.
    pub fn report(self: &Rc<Self>) {
        if self.is_reporting.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        after_layout(&self.messages.view, move || {
            if let Some(conversation) = weak.upgrade() {
                conversation.is_reporting.set(false);
                // The user sees nothing during a jump, and its end reports again.
                if !conversation.is_jumping.get() {
                    (conversation.moved)();
                }
            }
        });
    }
}
