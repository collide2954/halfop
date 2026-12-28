//! The messages of a chat, with the field below them.

use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, glib};
use halfop_link::Line;

use crate::field::Field;
use crate::lists::{self, Layout, List, Settle, after_layout};
use crate::message::Deed;
use crate::rows::Row;
use crate::skeleton::{self, Skeleton};

mod selecting;
mod stepping;

use selecting::Selecting;

/// The distance to the end, in pixels, at which the user still reads the newest messages.
const NEAR: f64 = 24.0;
/// The number of attempts to reach a row. A second one is necessary only when the window changes during the first.
const JUMPS: u32 = 5;
/// The time in which the message that the user wanted to see stands out.
const ATTENTION: Duration = Duration::from_secs(2);

/// Where a jump goes.
#[derive(Clone, Copy, Debug)]
struct Aim {
    /// The row that the user wants to see.
    row: usize,
    /// The row at the top edge, if the rest does not fit into the window.
    top: usize,
}

type Deeds = Box<dyn Fn(&[Line], bool) -> Vec<Deed>>;

/// What a conversation reports to its owner.
pub struct Handlers {
    /// The user clicked the row of people that starts with this line.
    pub open_people: Box<dyn Fn(i64)>,
    /// The user pressed Enter in the field.
    pub send: Box<dyn Fn()>,
    /// The user decided about messages that did not arrive.
    pub settle: Box<dyn Fn(Settle, Vec<i64>)>,
    /// The user does not want to send the rest.
    pub stop: Box<dyn Fn()>,
    /// Other messages are visible now.
    pub moved: Box<dyn Fn()>,
    /// The user wants to go on to the newest messages, which are not loaded.
    pub go_on: Box<dyn Fn()>,
    /// Says what the user can do with messages, one of which can have a link.
    pub deeds: Deeds,
    /// The user wants to do this with messages.
    pub act: Box<dyn Fn(Deed, Vec<Line>)>,
    /// The user wants to know more about the person with this nick.
    pub person: Box<dyn Fn(String)>,
}

/// The new messages below the visible ones.
#[derive(Clone, Copy, Debug, Default)]
pub struct News {
    pub count: u32,
    /// The first of them, if it is loaded.
    pub first: i64,
    pub is_for_user: bool,
}

pub struct Conversation {
    pub column: gtk::Box,
    pub notices: adw::ToastOverlay,
    pub field: Field,
    messages: List,
    scroll: gtk::ScrolledWindow,
    /// The messages with what stands above them.
    area: gtk::Overlay,
    selecting: Selecting,
    /// Stands in place of the messages while there are none.
    empty: gtk::Label,
    pub skeleton: Skeleton,
    /// Goes to the first message below the visible ones that the user has not seen.
    news: gtk::Button,
    news_text: adw::ButtonContent,
    /// The line of the first of these messages.
    first_new: Cell<i64>,
    /// The list follows new messages.
    follows: Cell<bool>,
    /// The height of the window above the messages. A line about a problem changes it.
    top: Cell<f32>,
    /// The last row is the newest message of the chat.
    has_end: Cell<bool>,
    /// The aim of the current jump. A jump needs several frames, and a hidden chat waits with it.
    aim: Cell<Option<Aim>>,
    /// The message that stands out after the jump.
    target: Cell<Option<i64>>,
    /// The number of the current jump, because another one can replace it.
    jump: Cell<u32>,
    /// The user moved the messages after [`Conversation::wait_for_scroll`].
    is_scrolled: Cell<bool>,
    /// A report about other visible messages waits for the next frame.
    is_reporting: Cell<bool>,
    moved: Box<dyn Fn()>,
    go_on: Box<dyn Fn()>,
    deeds: Deeds,
    act: Box<dyn Fn(Deed, Vec<Line>)>,
    person: Box<dyn Fn(String)>,
}

impl Conversation {
    pub fn new(layout: &Layout, handlers: Handlers) -> Rc<Self> {
        let Handlers { open_people, send, settle, stop, moved, go_on, deeds, act, person } =
            handlers;
        let conversation = Rc::new_cyclic(|weak: &Weak<Self>| {
            let messages = lists::messages(layout, open_people, settle);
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
                .tooltip_text(gettext("Go to the new messages"))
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
            let skeleton = Skeleton::new(skeleton::Kind::Messages, layout);
            middle.add_overlay(&skeleton.area);
            middle.add_overlay(&empty);
            middle.add_overlay(&news);
            let field = Field::new(send, stop);
            let column = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["conversation"])
                .build();
            // A notice can speak about the text in the field, so it does not cover the field.
            let notices = adw::ToastOverlay::new();
            notices.set_child(Some(&middle));
            column.append(&notices);
            column.append(&field.area);
            Self {
                column,
                notices,
                field,
                messages,
                scroll,
                selecting: Selecting::new(&middle),
                area: middle,
                empty,
                skeleton,
                news,
                news_text,
                first_new: Cell::default(),
                follows: Cell::new(true),
                top: Cell::default(),
                has_end: Cell::new(true),
                aim: Cell::default(),
                target: Cell::default(),
                jump: Cell::default(),
                is_scrolled: Cell::default(),
                is_reporting: Cell::default(),
                moved,
                go_on,
                deeds,
                act,
                person,
            }
        });
        conversation.connect();
        conversation.connect_selecting();
        conversation
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(conversation) = weak.upgrade() {
                conversation.scrolled();
            }
        });
        // A new row, or another size of the window, moves the end away from a user who reads there. The list knows the
        // heights only here, and it takes another position before it draws them.
        let weak = Rc::downgrade(self);
        self.scroll.vadjustment().connect_changed(move |adjustment| {
            let Some(conversation) = weak.upgrade() else { return };
            let by = conversation.follow_top();
            if conversation.follows() {
                if conversation.to_end() > 0.0 {
                    adjustment.set_value(adjustment.upper());
                    conversation.tell_list();
                }
            } else if by != 0.0 && conversation.aim.get().is_none() {
                // A line that appears above the messages does not move the ones that the user reads.
                adjustment.set_value(adjustment.value() + by);
                conversation.tell_list();
            }
        });
        // A narrow window shows the chat only after a click, so the messages can come before.
        let weak = Rc::downgrade(self);
        self.messages.view.connect_map(move |_| {
            let Some(conversation) = weak.upgrade() else { return };
            match conversation.aim.get() {
                Some(aim) => conversation.go_to(aim),
                None => conversation.report(),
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

    /// Tells the list its place again. During its layout, it does not listen, and the next layout would bring back the
    /// old one.
    fn tell_list(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_full(glib::Priority::DEFAULT, move || {
            if let Some(conversation) = weak.upgrade() {
                conversation.scroll.vadjustment().emit_by_name::<()>("value-changed", &[]);
            }
            glib::ControlFlow::Break
        });
    }

    /// Takes note of whether the last row is the newest message. Without it, the list does not follow new rows.
    pub fn set_end(&self, has_end: bool) {
        self.has_end.set(has_end);
        if !has_end {
            self.follows.set(false);
        }
    }

    /// Whether the user reads the newest messages.
    pub fn follows(&self) -> bool {
        self.follows.get() && self.aim.get().is_none()
    }

    /// The last message that the user can see in full.
    pub fn last_visible(&self) -> Option<i64> {
        self.messages.last_visible(&self.scroll)
    }

    /// Whether the user has the newest messages in front of them.
    pub fn shows_end(&self) -> bool {
        self.messages.view.is_mapped() && self.follows()
    }

    /// Whether the messages need more space than there is.
    pub fn is_full(&self) -> bool {
        let adjustment = self.scroll.vadjustment();
        adjustment.upper() > adjustment.page_size()
    }

    /// Whether the messages above the first one are needed soon.
    pub fn is_near_start(&self) -> bool {
        let adjustment = self.scroll.vadjustment();
        self.aim.get().is_none() && adjustment.value() < adjustment.page_size()
    }

    /// Whether the messages below the last one are needed soon.
    pub fn is_near_end(&self) -> bool {
        self.aim.get().is_none() && self.to_end() < self.scroll.vadjustment().page_size()
    }

    pub fn set_twelve_hours(&self, is_twelve: bool) {
        if is_twelve {
            self.messages.view.add_css_class("twelve");
        } else {
            self.messages.view.remove_css_class("twelve");
        }
    }

    /// Removes the messages of the last chat. Those of the next one are on their way.
    pub fn clear(&self) {
        self.stop_jump();
        self.unselect();
        self.has_end.set(true);
        self.follows.set(true);
        self.show(0, &[], false);
        self.show_news(News::default());
    }

    /// Finds out how far the top edge of the messages has moved down.
    fn follow_top(&self) -> f64 {
        let window = self.scroll.root();
        let bounds = window.and_then(|window| self.scroll.compute_bounds(&window));
        let Some(top) = bounds.map(|bounds| bounds.y()) else { return 0.0 };
        f64::from(top - self.top.replace(top))
    }

    /// Shows the rows after the first ones, which stay. An answer with an empty list is ready too.
    pub fn show(&self, stay: usize, rows: &[Row], is_ready: bool) {
        self.messages.show(stay, rows);
        self.keep_step();
        self.empty.set_visible(is_ready && self.messages.len() == 0);
        self.skeleton.follow(!is_ready);
        if self.follows() {
            self.scroll_to_end();
        }
    }

    /// Shows the first rows of a chat, from the start of the new messages.
    pub fn open(self: &Rc<Self>, rows: &[Row]) {
        self.show(0, rows, true);
        let start = rows.iter().position(|row| *row == Row::Unread);
        if let Some(start) = start {
            // The message above the line says what the new ones answer.
            self.go_to(Aim { row: start, top: start.saturating_sub(1) });
        }
    }

    /// Adds rows at the top without a jump of the visible ones.
    pub fn show_older(self: &Rc<Self>, rows: &[Row]) {
        let adjustment = self.scroll.vadjustment();
        let from_end = adjustment.upper() - adjustment.value();
        self.show(0, rows, true);
        let weak = Rc::downgrade(self);
        after_layout(&self.messages.view, move || {
            if let Some(conversation) = weak.upgrade() {
                let adjustment = conversation.scroll.vadjustment();
                adjustment.set_value(adjustment.upper() - from_end);
                // Rows that fold into one do not fill the window, and then the next older ones are needed too.
                conversation.report();
            }
        });
    }

    /// Shows rows with another height at the same place.
    pub fn show_in_place(&self, rows: &[Row]) {
        let follows = self.follows.replace(false);
        self.show(0, rows, true);
        self.follows.set(follows);
    }

    /// Offers the new messages below the visible ones, and the way back from an old part of the chat.
    pub fn show_news(&self, news: News) {
        let News { count, first, is_for_user } = news;
        self.first_new.set(first);
        self.news.set_visible(!self.follows() && (count > 0 || !self.has_end.get()));
        let text = if count > 0 {
            // Translators: A button that goes to the new messages below the visible ones.
            ngettext("%d new", "%d new", count).replace("%d", &count.to_string())
        } else {
            // Translators: A button that goes from an old part of a chat to its newest messages.
            gettext("Newest")
        };
        self.news_text.set_label(&text);
        self.news.update_property(&[gtk::accessible::Property::Label(&text)]);
        self.news.set_css_classes(if is_for_user {
            &["news", "suggested-action"]
        } else {
            &["news", "opaque"]
        });
    }

    pub fn go_to_end(self: &Rc<Self>) {
        if self.has_end.get() {
            self.show_end();
        } else {
            (self.go_on)();
        }
    }

    /// Shows the last row, whether it is the newest message or not.
    fn show_end(self: &Rc<Self>) {
        self.stop_jump();
        self.follows.set(self.has_end.get());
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

    /// Goes to a message, and to the one above it, which says what it answers. The message stands out for a moment.
    pub fn go_to_line(self: &Rc<Self>, id: i64) {
        let Some(row) = self.row_of(id) else { return };
        self.target.set(Some(id));
        self.go_to(Aim { row, top: row.saturating_sub(1) });
    }

    /// Shows which message the user wanted to see.
    fn show_target(&self) {
        let Some(id) = self.target.take() else { return };
        let Some(line) = self.row_of(id).and_then(|row| self.messages.line_of(row)) else {
            return;
        };
        line.add_css_class("target");
        let line = line.downgrade();
        glib::timeout_add_local_once(ATTENTION, move || {
            if let Some(line) = line.upgrade() {
                line.remove_css_class("target");
            }
        });
    }

    fn row_of(&self, id: i64) -> Option<usize> {
        let is_it = |row: &Row| matches!(row, Row::Message { line, .. } if line.id == id);
        self.messages.position(is_it)
    }

    fn go_to_news(self: &Rc<Self>) {
        if !self.has_end.get() {
            (self.go_on)();
        } else if let Some(row) = self.row_of(self.first_new.get()) {
            self.go_to(Aim { row, top: row });
        }
        // The button goes away, so the focus needs another place.
        self.field.focus();
    }

    /// Goes to a row, and to the end if everything from this row on fits into the window.
    fn go_to(self: &Rc<Self>, aim: Aim) {
        self.stop_jump();
        self.aim.set(Some(aim));
        self.scroll.set_opacity(0.0);
        if self.messages.view.is_mapped() {
            self.jump(aim, JUMPS);
        }
    }

    fn jump(self: &Rc<Self>, aim: Aim, tries: u32) {
        // From below, a list moves only until the row appears at the top edge.
        self.scroll_to_end();
        self.after_step(move |conversation| {
            if conversation.fits_from(aim.row) {
                conversation.show_end();
                return;
            }
            let last = conversation.messages.len().saturating_sub(1);
            let top = u32::try_from(aim.top).unwrap_or(u32::MAX).min(last);
            conversation.messages.view.scroll_to(top, gtk::ListScrollFlags::NONE, None);
            conversation.after_step(move |conversation| {
                if conversation.fits_from(aim.row) {
                    conversation.show_end();
                } else if tries > 1 && !conversation.is_at_top(aim.top) {
                    // The window has another size now, but the list keeps the row where it was.
                    conversation.jump(aim, tries - 1);
                } else {
                    conversation.stop_jump();
                    conversation.scrolled();
                }
            });
        });
    }

    /// Continues a jump after the next layout, unless another one replaced it or the chat is hidden.
    fn after_step(self: &Rc<Self>, run: impl FnOnce(&Rc<Self>) + 'static) {
        let number = self.jump.get();
        let weak = Rc::downgrade(self);
        after_layout(&self.messages.view, move || {
            let current = weak.upgrade().filter(|this| this.jump.get() == number);
            if let Some(conversation) = current.filter(|this| this.messages.view.is_mapped()) {
                run(&conversation);
            }
        });
    }

    /// Whether a row is still visible when the list is at its end.
    fn fits_from(&self, row: usize) -> bool {
        self.messages.top_of(row, &self.scroll).is_some_and(|top| top >= self.to_end())
    }

    fn is_at_top(&self, row: usize) -> bool {
        self.messages.top_of(row, &self.scroll).is_some_and(|top| top.abs() <= NEAR)
    }

    fn stop_jump(&self) {
        self.jump.set(self.jump.get().wrapping_add(1));
        self.aim.set(None);
        self.scroll.set_opacity(1.0);
    }

    fn scrolled(self: &Rc<Self>) {
        // Until a jump ends, a movement of the list does not come from the user.
        if self.aim.get().is_some() {
            return;
        }
        let follows = self.has_end.get() && self.to_end() <= NEAR;
        // A list that follows the newest message moves without the user.
        if !(self.follows.replace(follows) && follows) {
            self.is_scrolled.set(true);
        }
        self.report();
    }

    /// Forgets how the user moved the messages until now. The rows can still move because of their new heights.
    pub fn wait_for_scroll(self: &Rc<Self>) {
        self.after_step(|conversation| {
            conversation.is_scrolled.set(false);
            conversation.report();
        });
    }

    /// Whether the user moved the messages since the last question.
    pub fn take_scroll(&self) -> bool {
        self.is_scrolled.take()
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
                // The user sees nothing in a hidden chat and during a jump. Both report again at their end.
                if conversation.messages.view.is_mapped() && conversation.aim.get().is_none() {
                    conversation.show_target();
                    (conversation.moved)();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::time::{Duration, Instant};

    use halfop_link::{Delivery, Kind};

    use super::*;
    use crate::rows::{Clock, Item, rows};
    use crate::screen::{self, frames};

    type Acts = Vec<(Deed, Vec<i64>)>;

    /// A conversation in a window of its own.
    pub(super) struct Talk {
        pub(super) window: gtk::Window,
        pub(super) conversation: Rc<Conversation>,
        layout: Layout,
        items: Vec<Item>,
        /// How often the conversation reported other visible messages.
        reports: Rc<Cell<u32>>,
        /// How often the user wanted to go on to the newest messages.
        wishes: Rc<Cell<u32>>,
        /// What the user wanted to do with which messages.
        pub(super) acts: Rc<RefCell<Acts>>,
        /// About whom the user wanted to know more.
        pub(super) people: Rc<RefCell<Vec<String>>>,
    }

    impl Drop for Talk {
        fn drop(&mut self) {
            self.window.destroy();
        }
    }

    impl Talk {
        pub(super) fn new(count: usize) -> Self {
            screen::start();
            let layout = Layout::default();
            let reports = Rc::new(Cell::new(0));
            let counted = Rc::clone(&reports);
            let wishes = Rc::new(Cell::new(0));
            let asked = Rc::clone(&wishes);
            let acts = Rc::new(RefCell::new(Vec::new()));
            let known = Rc::clone(&acts);
            let people = Rc::new(RefCell::new(Vec::new()));
            let met = Rc::clone(&people);
            let handlers = Handlers {
                open_people: Box::new(|_| ()),
                send: Box::new(|| ()),
                settle: Box::new(|_, _| ()),
                stop: Box::new(|| ()),
                moved: Box::new(move || counted.set(counted.get() + 1)),
                go_on: Box::new(move || asked.set(asked.get() + 1)),
                deeds: Box::new(|_, _| vec![Deed::Copy, Deed::Delete]),
                act: Box::new(move |deed, lines| {
                    let ids = lines.iter().map(|line| line.id).collect();
                    known.borrow_mut().push((deed, ids));
                }),
                person: Box::new(move |nick| met.borrow_mut().push(nick)),
            };
            let conversation = Conversation::new(&layout, handlers);
            let window = gtk::Window::builder().child(&conversation.column).build();
            let mut talk = Self {
                window,
                conversation,
                layout,
                items: Vec::new(),
                reports,
                wishes,
                acts,
                people,
            };
            talk.window.set_default_size(700, 500);
            talk.window.present();
            for _ in 0..count {
                talk.add("ben", "text");
            }
            talk.conversation.open(&talk.rows());
            frames(&talk.window, 5);
            talk
        }

        /// The display decides when the window gets its new size.
        fn wait_for_width(&self, width: i32) {
            let end = Instant::now() + Duration::from_secs(30);
            while self.window.width() != width {
                assert!(Instant::now() < end, "the window stays {} wide", self.window.width());
                frames(&self.window, 1);
            }
        }

        fn rows(&self) -> Vec<Row> {
            self.rows_since(None)
        }

        fn rows_since(&self, seen: Option<i64>) -> Vec<Row> {
            let clock = Clock { zone: glib::TimeZone::utc(), has_24_hours: true };
            rows(&self.items, seen, &HashSet::new(), &clock)
        }

        fn add(&mut self, nick: &str, text: &str) {
            let id = self.last() + 1;
            self.items.push(Item::Line(Line {
                id,
                time: 1_798_488_840_000 + id * 1000,
                nick: nick.to_owned(),
                kind: Kind::Message,
                text: text.to_owned(),
                is_own: nick == "ada",
                is_mention: false,
                delivery: Delivery::Sent,
                note: None,
            }));
        }

        pub(super) fn say(&mut self, nick: &str, text: &str) {
            self.add(nick, text);
            self.conversation.show(0, &self.rows(), true);
        }

        pub(super) fn remove(&mut self, id: i64) {
            self.items.retain(|item| !matches!(item, Item::Line(line) if line.id == id));
            self.conversation.show(0, &self.rows(), true);
        }

        fn last(&self) -> i64 {
            i64::try_from(self.items.len()).unwrap()
        }

        /// The end is visible in each frame, and not only after some of them.
        #[track_caller]
        fn assert_end(&self, count: u32, reason: &str) {
            for frame in 1..=count {
                frames(&self.window, 1);
                let (hidden, last) = (self.conversation.to_end(), self.conversation.last_visible());
                assert!(
                    hidden.abs() < 1.0,
                    "{reason}: {hidden} pixels are hidden in frame {frame}"
                );
                assert_eq!(last, Some(self.last()), "{reason}: the last visible row");
            }
        }
    }

    const LONG: &str = "This text is much longer than the window is wide, so it has more than one row. \
        A row like this one is higher than the distance at which the user still reads the end. \
        It goes on for a while, because a wide window needs a long text for a third row.";

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_end_stays_visible_while_people_write() {
        // The first number fills the window nearly, so the new rows also pass the point where the list starts to scroll.
        for count in [14, 60, 300] {
            let mut talk = Talk::new(count);
            talk.assert_end(1, "at the start");
            for (nick, text) in [
                ("carl", "another person has a space above"),
                ("ben", "so the row is higher than usual"),
                ("ben", "one person writes several lines"),
                ("ben", "and one more"),
                ("carl", LONG),
                ("carl", LONG),
                ("ada", "an own message"),
                ("ben", "an answer"),
            ] {
                talk.say(nick, text);
                talk.assert_end(3, text);
            }
            // In a busy chat, the next row comes before the last one had time to settle.
            for index in 0..20 {
                talk.say(["ben", "carl"][index % 2], if index % 5 == 0 { LONG } else { "text" });
                talk.assert_end(1, "a row in each frame");
            }
            for _ in 0..200 {
                talk.add("ben", "text");
                talk.add("carl", LONG);
            }
            talk.say("ben", "after a lost connection");
            frames(&talk.window, 2);
            talk.assert_end(2, "many rows at once");
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_end_stays_visible_after_a_resize() {
        let mut talk = Talk::new(40);
        for _ in 0..6 {
            talk.say("carl", LONG);
        }
        for (width, height, is_narrow) in
            [(700, 300, false), (400, 300, true), (900, 600, false), (900, 500, false)]
        {
            talk.layout.set_narrow(is_narrow);
            talk.window.set_default_size(width, height);
            talk.assert_end(3, "while the size changes");
            talk.wait_for_width(width);
            talk.assert_end(3, &format!("{width} × {height}"));
            // A click on a message is enough for this.
            talk.conversation.messages.view.queue_allocate();
            talk.assert_end(3, &format!("{width} × {height}, the next layout"));
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_user_can_leave_the_end_of_a_busy_chat() {
        let mut talk = Talk::new(100);
        let place = talk.conversation.scroll.vadjustment();
        let mut above = 0.0;
        for index in 0..30 {
            talk.say(["ben", "carl"][index % 2], "text");
            if index == 10 {
                place.set_value(place.value() - 200.0);
                above = place.value();
            }
            frames(&talk.window, 1);
        }
        assert!((place.value() - above).abs() < 1.0, "the place moved from {above}");
        assert!(!talk.conversation.follows());
        talk.conversation.go_to_end();
        frames(&talk.window, 2);
        talk.assert_end(1, "the End key");
        talk.say("ben", "text");
        talk.assert_end(2, "after the way back");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_line_from_a_notification_is_visible_below_the_one_above_it() {
        let talk = Talk::new(300);
        let place = talk.conversation.scroll.vadjustment();
        for id in [150, 1, 299, 20] {
            talk.conversation.go_to_line(id);
            frames(&talk.window, 10);
            // The first row is the day.
            let row = talk.conversation.row_of(id).unwrap();
            let is_at_end = talk.conversation.to_end() < 1.0;
            assert_eq!(is_at_end, id == 299, "line {id}");
            assert!(is_at_end || talk.conversation.is_at_top(row - 1), "line {id}");
            let before = place.value();
            talk.conversation.go_to_line(1000);
            frames(&talk.window, 10);
            assert!((place.value() - before).abs() < 1.0, "an unknown line changes nothing");
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_line_that_the_user_wants_stands_out_for_a_moment() {
        let talk = Talk::new(300);
        let is_marked = |id| {
            let row = talk.conversation.row_of(id).unwrap();
            let line = talk.conversation.messages.line_of(row);
            line.is_some_and(|line| line.has_css_class("line") && line.has_css_class("target"))
        };
        for id in [150, 299] {
            talk.conversation.go_to_line(id);
            frames(&talk.window, 10);
            assert!(is_marked(id), "line {id}");
            assert!(!is_marked(id - 1), "the line above {id}");
        }
        let end = Instant::now() + 2 * ATTENTION;
        while is_marked(299) && Instant::now() < end {
            frames(&talk.window, 1);
        }
        assert!(!is_marked(299));
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn an_old_part_of_a_chat_never_follows_new_rows() {
        let mut talk = Talk::new(300);
        let place = talk.conversation.scroll.vadjustment();
        talk.conversation.set_end(false);
        talk.conversation.go_to_line(299);
        frames(&talk.window, 10);
        assert!(talk.conversation.is_near_end());
        assert!(!talk.conversation.shows_end(), "newer messages are only in the history");
        talk.conversation.show_news(News::default());
        assert!(talk.conversation.news.is_visible(), "the way back to them");
        let before = place.value();
        for _ in 0..50 {
            talk.add("ben", "text");
        }
        talk.conversation.show(0, &talk.rows(), true);
        frames(&talk.window, 5);
        assert!((place.value() - before).abs() < 1.0, "{} is not {before}", place.value());
        assert_eq!(talk.wishes.get(), 0);
        talk.conversation.go_to_end();
        talk.conversation.news.emit_clicked();
        assert_eq!(talk.wishes.get(), 2);
        // The rest has come, so the end is the end of the chat again.
        talk.conversation.set_end(true);
        talk.conversation.go_to_end();
        frames(&talk.window, 5);
        assert!(talk.conversation.shows_end());
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn changed_lines_keep_the_place_of_the_visible_ones() {
        let mut talk = Talk::new(300);
        let adjustment = talk.conversation.scroll.vadjustment();
        adjustment.set_value(adjustment.upper() / 2.0);
        frames(&talk.window, 2);
        let top_of =
            |talk: &Talk, row| talk.conversation.messages.top_of(row, &talk.conversation.scroll);
        // The row in the middle of the window.
        let is_there = |row: &usize| top_of(&talk, *row).is_some_and(|top| top > 200.0);
        let row = (0..300).find(is_there).unwrap();
        let top = top_of(&talk, row).unwrap();
        // The row of a line is one further down, below the day.
        for lines in [row - 1..row, row - 5..row - 2, row..row + 1, row - 60..row + 40, 0..299] {
            for item in &mut talk.items[lines.clone()] {
                let Item::Line(line) = item else { continue };
                line.is_mention = !line.is_mention;
            }
            talk.conversation.show(0, &talk.rows(), true);
            for frame in 1..4 {
                frames(&talk.window, 1);
                let moved = top_of(&talk, row).unwrap_or(f64::MAX) - top;
                assert!(moved.abs() < 1.0, "{lines:?} moved it by {moved} in frame {frame}");
            }
        }
        assert!(!talk.conversation.follows());
    }

    /// The window shows a problem in a line above the messages.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_line_above_the_messages_does_not_move_them() {
        let talk = Talk::new(300);
        let above = gtk::Box::builder().height_request(40).visible(false).build();
        talk.conversation.column.prepend(&above);
        for part in [0.5, 1.0] {
            let adjustment = talk.conversation.scroll.vadjustment();
            adjustment.set_value(adjustment.upper() * part);
            frames(&talk.window, 3);
            let window = talk.window.upcast_ref::<gtk::Widget>();
            let top_of = |row| talk.conversation.messages.top_of(row, window);
            // A row near the end, which the line does not cover.
            let row = (0..302).rev().find(|row| top_of(*row).is_some()).unwrap() - 4;
            let top = top_of(row).unwrap();
            for is_visible in [true, false, true, false] {
                above.set_visible(is_visible);
                for frame in 1..4 {
                    frames(&talk.window, 1);
                    let moved = top_of(row).unwrap_or(f64::MAX) - top;
                    assert!(moved.abs() < 1.5, "it moved by {moved} in frame {frame} at {part}");
                }
            }
        }
    }

    /// The shapes stand where the messages come.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_skeleton_has_the_columns_of_the_messages() {
        let mut talk = Talk::new(0);
        talk.window.set_default_size(1000, 680);
        talk.wait_for_width(1000);
        talk.add("ben", "text");
        talk.conversation.show(0, &talk.rows(), true);
        frames(&talk.window, 5);
        let area = &talk.conversation.skeleton.area;
        assert!(!area.is_visible());
        let left = |class: &str| {
            let mut parts = vec![talk.conversation.messages.view.clone().upcast::<gtk::Widget>()];
            while let Some(part) = parts.pop() {
                if part.has_css_class(class) && part.is_mapped() {
                    return part.compute_bounds(&talk.conversation.column).unwrap().x();
                }
                parts.extend(std::iter::successors(part.first_child(), WidgetExt::next_sibling));
            }
            panic!("no {class}")
        };
        let real = ["time", "nick", "content"].map(|class| f64::from(left(class)));
        let shapes = skeleton::columns_of(area);
        for (real, shape) in real.iter().zip(shapes) {
            assert!((real - shape).abs() < 2.0, "{real} {shape}");
        }
    }

    /// The server confirms the waiting messages, and these are the last ones.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_end_stays_visible_when_the_last_lines_change() {
        for count in [1, 2, 26, 100] {
            for nicks in [["ben", "ben"], ["ben", "carl"]] {
                let mut talk = Talk::new(0);
                for index in 0..300 {
                    talk.add(nicks[index % 2], "text");
                }
                talk.conversation.show(0, &talk.rows(), true);
                talk.assert_end(3, "at the start");
                for (delivery, text) in [
                    (Delivery::Waiting, "text"),
                    (Delivery::Sent, "text"),
                    (Delivery::Failed { reason: "Muted".to_owned() }, "text"),
                    (Delivery::Sent, LONG),
                    (Delivery::Sent, "text"),
                ] {
                    let start = talk.items.len() - count;
                    for item in &mut talk.items[start..] {
                        let Item::Line(line) = item else { continue };
                        line.delivery = delivery.clone();
                        text.clone_into(&mut line.text);
                    }
                    talk.conversation.show(0, &talk.rows(), true);
                    let case = format!("{count} lines of {nicks:?} are {delivery:?}");
                    if matches!(delivery, Delivery::Failed { .. }) {
                        // The row with the reason is the last one.
                        frames(&talk.window, 3);
                        assert!(talk.conversation.to_end().abs() < 1.0, "{case}");
                    } else {
                        talk.assert_end(3, &case);
                    }
                }
            }
        }
    }

    /// A new window can get its size while the chat opens, and a narrow one shows the chat only after a click.
    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_chat_opens_at_the_first_new_message_while_the_window_changes() {
        // In the narrow window, everything after line 11 fits, and what comes after line 5 does not.
        for (seen, fits) in [(5, false), (11, true)] {
            // After how many frames the window becomes narrow, and after how many more the rows do.
            for (wait, delay) in (0..5).flat_map(|wait| (0..2).map(move |delay| (wait, delay))) {
                for hides in [false, true] {
                    let mut talk = Talk::new(0);
                    talk.window.set_default_size(1000, 680);
                    talk.wait_for_width(1000);
                    for index in 0..16 {
                        let text = if index % 3 == 0 { LONG } else { "text" };
                        talk.add(["ben", "carl"][index % 2], text);
                    }
                    let rows = talk.rows_since(Some(seen));
                    let mark = rows.iter().position(|row| *row == Row::Unread).unwrap();
                    talk.conversation.open(&rows);
                    frames(&talk.window, wait);
                    talk.window.set_default_size(360, 680);
                    talk.conversation.column.set_visible(!hides);
                    frames(&talk.window, delay);
                    talk.layout.set_narrow(true);
                    talk.conversation.column.set_visible(true);
                    talk.wait_for_width(360);
                    frames(&talk.window, 16);
                    talk.conversation.messages.view.queue_allocate();
                    frames(&talk.window, 2);
                    let talk = &talk.conversation;
                    let is_at_end = talk.to_end() < 1.0;
                    let place = format!(
                        "seen {seen}, narrow after {wait} and {delay} frames, hidden: {hides}: {} pixels are below",
                        talk.to_end()
                    );
                    assert!(is_at_end || (!fits && talk.is_at_top(mark - 1)), "{place}");
                    assert!(talk.aim.get().is_none() && talk.follows() == is_at_end, "{place}");
                }
            }
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_hidden_chat_opens_and_counts_as_read_once_it_is_visible() {
        let mut talk = Talk::new(0);
        let page = gtk::Stack::new();
        talk.window.set_child(gtk::Widget::NONE);
        page.add_named(&gtk::Label::new(Some("The list of chats")), Some("list"));
        page.add_named(&talk.conversation.column, Some("chat"));
        talk.window.set_child(Some(&page));
        frames(&talk.window, 3);
        talk.reports.set(0);
        for _ in 0..100 {
            talk.add("ben", "text");
        }
        let rows = talk.rows_since(Some(40));
        talk.conversation.open(&rows);
        talk.conversation.report();
        frames(&talk.window, 10);
        assert_eq!(talk.reports.get(), 0, "nobody sees the chat");
        page.set_visible_child_name("chat");
        frames(&talk.window, 10);
        assert!(talk.reports.get() > 0);
        let mark = rows.iter().position(|row| *row == Row::Unread).unwrap();
        assert!(talk.conversation.is_at_top(mark - 1) && !talk.conversation.follows());
    }
}
