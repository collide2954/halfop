//! Selects messages with the pointer, and opens the menu for them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use halfop_link::{Line, Position};

use super::Conversation;
use crate::lists::pixel;
use crate::message::{self, Deed};
use crate::popup::Popup;
use crate::selection::Selection;
use crate::text;

/// Beyond an edge, the list moves by this part of the distance in each frame, up to the most pixels.
const PULL: f64 = 0.25;
const MOST_PULL: f64 = 40.0;

/// What the menu is about.
#[derive(Debug, Default)]
struct Target {
    lines: Vec<Line>,
    /// The letters that the user selected inside the message.
    text: Option<String>,
    link: Option<String>,
}

/// How the user selects messages, and what the menu does with them.
pub struct Selecting {
    popup: Popup,
    target: RefCell<Target>,
    /// The message at which the pointer went down.
    start: Cell<Option<Position>>,
    /// The person on whose nick it went down.
    person: RefCell<Option<String>>,
    /// The height of the pointer in the view. The list moves while it is outside.
    pointer: Cell<f64>,
    pull: RefCell<Option<gtk::TickCallbackId>>,
    /// Only the open menu needs the selection.
    is_for_menu: Cell<bool>,
    /// The arrows go from message to message.
    pub is_stepping: Cell<bool>,
}

impl Selecting {
    pub fn new(parent: &gtk::Overlay) -> Self {
        Self {
            popup: Popup::new(parent),
            target: RefCell::default(),
            start: Cell::default(),
            person: RefCell::default(),
            pointer: Cell::default(),
            pull: RefCell::default(),
            is_for_menu: Cell::default(),
            is_stepping: Cell::default(),
        }
    }
}

impl Conversation {
    pub(super) fn connect_selecting(self: &Rc<Self>) {
        self.select_with_pointer();
        self.open_menus();
        self.add_deeds();
        self.follow_keys();
    }

    /// A pointer that goes down in one message and moves to another one selects both, with all between them. Inside one
    /// message, it selects letters, as in each text.
    fn select_with_pointer(self: &Rc<Self>) {
        // A gesture of the list would end as soon as the text below the pointer has one. A finger sends other events,
        // because it moves the list.
        let pointer = gtk::EventControllerLegacy::new();
        pointer.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        pointer.connect_event(move |_, event| {
            weak.upgrade().is_some_and(|conversation| conversation.follow_pointer(event)).into()
        });
        self.messages.view.add_controller(pointer);
    }

    /// Follows the first button of the pointer, and says whether the text below it gets nothing of this event.
    fn follow_pointer(self: &Rc<Self>, event: &gdk::Event) -> bool {
        let button = event.downcast_ref::<gdk::ButtonEvent>();
        let is_first = button.is_some_and(|button| button.button() == gdk::BUTTON_PRIMARY);
        match event.event_type() {
            gdk::EventType::ButtonPress if is_first => {
                self.start_at(self.point_of(event));
                false
            }
            gdk::EventType::MotionNotify => {
                self.point_of(event).is_some_and(|(_, y)| self.drag_to(y))
            }
            gdk::EventType::ButtonRelease if is_first => {
                self.end_at(self.point_of(event));
                false
            }
            _ => false,
        }
    }

    fn start_at(&self, point: Option<(f64, f64)>) {
        self.unselect();
        let line = point.and_then(|(_, y)| self.messages.message_at(y));
        self.selecting.start.set(line.map(|(line, _)| line.position()));
        self.selecting.person.replace(self.person_at(point));
    }

    /// Ends the way of the pointer. Without one, it was a click, which can be on a nick.
    fn end_at(&self, point: Option<(f64, f64)>) {
        self.end_drag();
        let person = self.selecting.person.take();
        let there = self.person_at(point).filter(|_| self.messages.selection().is_none());
        if let Some(person) = there.filter(|there| Some(there) == person.as_ref()) {
            (self.person)(person);
        }
    }

    fn person_at(&self, point: Option<(f64, f64)>) -> Option<String> {
        point.and_then(|(x, y)| self.messages.person_at(x, y))
    }

    /// The point of an event in the list, whose events come with their place in the window.
    fn point_of(&self, event: &gdk::Event) -> Option<(f64, f64)> {
        let (native, (x, y)) = (self.messages.view.native()?, event.position()?);
        let (left, top) = native.surface_transform();
        #[expect(clippy::cast_possible_truncation, reason = "no screen is that large")]
        let place = gtk::graphene::Point::new((x - left) as f32, (y - top) as f32);
        let point = native.compute_point(&self.messages.view, &place)?;
        Some((point.x().into(), point.y().into()))
    }

    /// Follows the pointer to a height in the view, and says whether whole messages are selected now.
    fn drag_to(self: &Rc<Self>, y: f64) -> bool {
        let Some(start) = self.selecting.start.get() else { return false };
        let Some((line, _)) = self.messages.message_at(y) else { return false };
        let is_first = self.messages.selection().is_none();
        if is_first && line.position() == start {
            return false;
        }
        if is_first {
            self.messages.end_text_selection(start.id);
            // The keyboard works with the selection from there.
            self.field.focus();
        }
        self.messages.select(Some(Selection::one(start).to(line.position())));
        self.selecting.pointer.set(y);
        self.pull();
        true
    }

    /// Moves the list while the pointer is above or below it.
    fn pull(self: &Rc<Self>) {
        if self.pulled_by() == 0.0 || self.selecting.pull.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let pull = self.messages.view.add_tick_callback(move |_, _| {
            let Some(conversation) = weak.upgrade() else { return glib::ControlFlow::Break };
            let distance = conversation.pulled_by();
            if distance != 0.0 {
                let adjustment = conversation.scroll.vadjustment();
                adjustment.set_value(adjustment.value() + distance);
                conversation.drag_to(conversation.selecting.pointer.get());
            }
            glib::ControlFlow::Continue
        });
        self.selecting.pull.replace(Some(pull));
    }

    /// How far the list moves in the next frame.
    fn pulled_by(&self) -> f64 {
        let (y, height) = (self.selecting.pointer.get(), f64::from(self.messages.view.height()));
        let distance = if y < 0.0 { y } else { (y - height).max(0.0) };
        (distance * PULL).clamp(-MOST_PULL, MOST_PULL)
    }

    fn end_drag(&self) {
        self.selecting.start.take();
        if let Some(pull) = self.selecting.pull.take() {
            pull.remove();
        }
    }

    /// A right click, a long press and the menu key open the menu of a message.
    fn open_menus(self: &Rc<Self>) {
        // The texts have a menu of their own, which knows only letters.
        let phase = gtk::PropagationPhase::Capture;
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .propagation_phase(phase)
            .build();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |click, _, x, y| {
            if weak.upgrade().is_some_and(|conversation| conversation.open_menu_at(x, y)) {
                click.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.messages.view.add_controller(click);
        let press =
            gtk::GestureLongPress::builder().touch_only(true).propagation_phase(phase).build();
        let weak = Rc::downgrade(self);
        press.connect_pressed(move |press, x, y| {
            if weak.upgrade().is_some_and(|conversation| conversation.open_menu_at(x, y)) {
                press.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.messages.view.add_controller(press);
        let weak = Rc::downgrade(self);
        self.selecting.popup.connect_closed(move || {
            if let Some(conversation) = weak.upgrade()
                && conversation.selecting.is_for_menu.take()
            {
                conversation.unselect();
            }
        });
    }

    /// Opens the menu of the message at a point of the view.
    fn open_menu_at(&self, x: f64, y: f64) -> bool {
        let Some((line, true)) = self.messages.message_at(y) else { return false };
        let links = self.messages.links_at(x, y);
        let scale = |value: f64| pixel(value);
        let start = self.messages.view.compute_point(&self.area, &gtk::graphene::Point::zero());
        let (left, top) =
            start.map_or((0.0, 0.0), |start| (f64::from(start.x()), f64::from(start.y())));
        let area = gdk::Rectangle::new(scale(x + left), scale(y + top), 1, 1);
        self.open_menu(line, links, &area);
        true
    }

    /// Opens the menu of the selected messages, or of the one whose text has the focus.
    pub(super) fn open_menu_with_key(&self) -> bool {
        let end = self.messages.selection().map(|selection| selection.end);
        let selected = end.and_then(|end| {
            let row = self.messages.row_of(end.id)?;
            Some((row, self.messages.selected().into_iter().find(|line| line.id == end.id)?))
        });
        let Some((row, line)) = selected.or_else(|| self.messages.focused()) else { return false };
        let Some(bounds) = row.compute_bounds(&self.area) else { return false };
        let [x, y, width, height] = [bounds.x(), bounds.y(), bounds.width(), bounds.height()]
            .map(|value| pixel(value.into()));
        let links = text::links(&line.text, None);
        self.open_menu(line, links, &gdk::Rectangle::new(x, y, width, height));
        true
    }

    fn open_menu(&self, line: Line, mut addresses: Vec<String>, area: &gdk::Rectangle) {
        let is_selected =
            self.messages.selection().is_some_and(|selection| selection.has(line.position()));
        let text = self.messages.selected_text().filter(|(other, _)| other.id == line.id);
        let text = text.map(|(_, text)| text);
        if !is_selected && text.is_none() {
            // The user sees which message the menu is about.
            self.messages.select(Some(Selection::one(line.position())));
            self.selecting.is_for_menu.set(true);
        }
        let nick = line.nick.clone();
        let lines = if text.is_some() { vec![line] } else { self.messages.selected() };
        // One entry cannot say which of several addresses it is about.
        let address = addresses.pop().filter(|_| addresses.is_empty());
        let deeds = (self.deeds)(&lines, address.is_some());
        self.selecting.target.replace(Target { lines, text, link: address });
        self.selecting.popup.open(&message::menu(&deeds, &nick), area);
    }

    /// The entries of the menu work with what it was opened for.
    fn add_deeds(self: &Rc<Self>) {
        let group = gio::SimpleActionGroup::new();
        for deed in Deed::ALL {
            let action = gio::SimpleAction::new(deed.name(), None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(conversation) = weak.upgrade() {
                    let target = conversation.selecting.target.take();
                    conversation.do_with(deed, target);
                }
            });
            group.add_action(&action);
        }
        self.column.insert_action_group("message", Some(&group));
    }

    fn do_with(&self, deed: Deed, target: Target) {
        let text = match deed {
            Deed::Copy => target.text,
            Deed::CopyLink => target.link,
            Deed::Unsee | Deed::Delete | Deed::Person | Deed::Talk => None,
        };
        match text {
            Some(text) => self.column.clipboard().set_text(&text),
            None => (self.act)(deed, target.lines),
        }
    }

    /// Shows the message of a question until its answer.
    pub fn show_until_closed(self: &Rc<Self>, line: &Line, question: &impl IsA<adw::Dialog>) {
        // The keyboard goes on from its message after the question.
        if self.selecting.is_stepping.get() {
            return;
        }
        let selection = Some(Selection::one(line.position()));
        self.selecting.is_for_menu.set(false);
        self.messages.select(selection);
        let weak = Rc::downgrade(self);
        question.connect_closed(move |_| {
            if let Some(conversation) = weak.upgrade()
                && conversation.messages.selection() == selection
            {
                conversation.unselect();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Talk;
    use super::*;
    use crate::screen::frames;

    const NONE: gdk::ModifierType = gdk::ModifierType::empty();
    const CONTROL: gdk::ModifierType = gdk::ModifierType::CONTROL_MASK;

    impl Talk {
        /// The middle of a visible message.
        fn middle_of(&self, id: i64) -> f64 {
            let list = &self.conversation.messages;
            let bounds = list.row_of(id).unwrap().compute_bounds(&list.view).unwrap();
            f64::from(bounds.y() + bounds.height() / 2.0)
        }

        /// Presses the button of the pointer on a message.
        fn press(&self, id: i64) {
            let (line, is_there) =
                self.conversation.messages.message_at(self.middle_of(id)).unwrap();
            assert_eq!((line.id, is_there), (id, true));
            self.conversation.selecting.start.set(Some(line.position()));
        }

        fn selected(&self) -> Vec<i64> {
            self.conversation.messages.selected().iter().map(|line| line.id).collect()
        }

        /// The visible messages that look selected.
        pub(in crate::conversation) fn marked(&self) -> Vec<i64> {
            let list = &self.conversation.messages;
            let is_marked = |id: &i64| {
                let shown = list.row_of(*id).and_then(|row| row.first_child());
                shown.is_some_and(|shown| shown.has_css_class("selected"))
            };
            (1..=60).filter(is_marked).collect()
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_pointer_that_leaves_its_message_selects_whole_messages() {
        let talk = Talk::new(60);
        let conversation = &talk.conversation;
        talk.press(58);
        assert!(!conversation.drag_to(talk.middle_of(58)), "the text selects its letters");
        assert!(conversation.drag_to(talk.middle_of(56)));
        assert_eq!((talk.selected(), talk.marked()), (vec![56, 57, 58], vec![56, 57, 58]));
        assert!(conversation.drag_to(talk.middle_of(58)), "it does not go back to letters");
        assert_eq!(talk.marked(), [58]);
        conversation.drag_to(talk.middle_of(60));
        assert_eq!(talk.selected(), [58, 59, 60]);

        // Above the list, older messages come into the window.
        conversation.drag_to(-120.0);
        frames(&talk.window, 40);
        let first = talk.selected()[0];
        assert!(first < 40 && talk.selected().last() == Some(&58), "from {first}");
        conversation.end_drag();
        frames(&talk.window, 5);
        let first = talk.selected()[0];
        frames(&talk.window, 20);
        assert_eq!(talk.selected()[0], first, "the list stands still again");

        assert!(conversation.take_key(gdk::Key::c, CONTROL));
        assert_eq!(talk.acts.take(), [(Deed::Copy, (first..=58).collect())]);
        assert!(conversation.take_key(gdk::Key::Escape, NONE));
        assert_eq!((talk.selected(), talk.marked()), (Vec::new(), Vec::new()));
        assert!(!conversation.take_key(gdk::Key::Escape, NONE), "the key has other uses");
        assert!(!conversation.take_key(gdk::Key::c, CONTROL));
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_click_on_a_nick_is_about_its_person() {
        let mut talk = Talk::new(6);
        talk.say("irc.example.net", "a message of the server");
        frames(&talk.window, 5);
        let conversation = &talk.conversation;
        // Only the first message of a person has the nick beside it.
        let nick = |id: i64| {
            let list = &conversation.messages;
            let line = list.row_of(id).and_then(|row| row.first_child()).unwrap();
            let nick = line.last_child().and_then(|body| body.first_child()).unwrap();
            let bounds = nick.compute_bounds(&list.view).unwrap();
            Some((f64::from(bounds.x()) + 5.0, f64::from(bounds.y() + bounds.height() / 2.0)))
        };
        let click = |start, end| {
            conversation.start_at(start);
            conversation.end_at(end);
            talk.people.take()
        };
        assert_eq!(click(nick(1), nick(1)), ["ben"]);
        assert_eq!(click(nick(2), nick(2)), [""; 0], "no nick is there");
        assert_eq!(click(nick(1), nick(2)), [""; 0]);
        assert_eq!(click(nick(7), nick(7)), [""; 0], "a server is not a person");
        conversation.start_at(nick(1));
        conversation.drag_to(talk.middle_of(2));
        conversation.drag_to(talk.middle_of(1));
        conversation.end_at(nick(1));
        assert_eq!(talk.people.take(), [""; 0], "the user selected messages");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_menu_shows_its_message_until_it_closes() {
        let talk = Talk::new(60);
        let conversation = &talk.conversation;
        conversation.field.focus();
        assert!(!conversation.open_menu_at(200.0, -50.0), "nothing is there");
        assert!(!conversation.take_key(gdk::Key::Menu, NONE), "the field has a menu too");
        assert!(conversation.open_menu_at(200.0, talk.middle_of(57)));
        frames(&talk.window, 5);
        assert_eq!(talk.marked(), [57]);
        conversation.column.activate_action("message.delete", None).unwrap();
        assert_eq!(talk.acts.take(), [(Deed::Delete, vec![57])]);
        conversation.selecting.popup.close();
        frames(&talk.window, 20);
        assert_eq!(talk.marked(), [0; 0]);

        // The menu of a selection is about all its messages, and the selection stays.
        talk.press(55);
        conversation.drag_to(talk.middle_of(56));
        conversation.end_drag();
        assert!(conversation.take_key(gdk::Key::Menu, NONE));
        frames(&talk.window, 5);
        conversation.column.activate_action("message.copy", None).unwrap();
        assert_eq!(talk.acts.take(), [(Deed::Copy, vec![55, 56])]);
        conversation.selecting.popup.close();
        frames(&talk.window, 20);
        assert_eq!(talk.marked(), [55, 56]);
    }
}
