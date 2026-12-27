//! Works with the messages through the keyboard. The focus stays in the field, where the next letter goes.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::AccessibleAnnouncementPriority as Priority;
use gtk::gdk::{Key, ModifierType};
use halfop_link::Line;

use super::Conversation;
use crate::announce::announce;
use crate::lists::Way;
use crate::message::{self, Deed};
use crate::selection::Selection;
use crate::{text, typing};

impl Conversation {
    pub(super) fn follow_keys(self: &Rc<Self>) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let shortcuts = gtk::accelerator_get_default_mod_mask();
            weak.upgrade()
                .is_some_and(|conversation| conversation.take_key(key, state & shortcuts))
                .into()
        });
        self.column.add_controller(keys);
    }

    /// Does what a key means for the messages, if it means something.
    pub(super) fn take_key(self: &Rc<Self>, key: Key, state: ModifierType) -> bool {
        let is_control = state == ModifierType::CONTROL_MASK;
        match key {
            Key::c | Key::C if is_control => return self.copy(),
            Key::s | Key::S if is_control => return self.save(),
            Key::Menu if state.is_empty() => return self.open_menu_with_key(),
            Key::F10 if state == ModifierType::SHIFT_MASK => return self.open_menu_with_key(),
            Key::Escape if state.is_empty() => {
                let has_selection = self.messages.selection().is_some();
                self.unselect();
                return has_selection;
            }
            Key::Up | Key::KP_Up if is_control && !self.selecting.is_stepping.get() => {
                return self.start_steps();
            }
            _ => {}
        }
        self.selecting.is_stepping.get() && self.take_step(key, state)
    }

    fn take_step(self: &Rc<Self>, key: Key, state: ModifierType) -> bool {
        let extends = state == ModifierType::SHIFT_MASK;
        let is_arrow = extends || state.is_empty() || state == ModifierType::CONTROL_MASK;
        match key {
            Key::Up | Key::KP_Up if is_arrow => self.step(Way::Back, extends),
            Key::Down | Key::KP_Down if is_arrow => self.step(Way::On, extends),
            // The user cannot mean the text in the field, which would go to everyone.
            Key::Return | Key::KP_Enter => {
                let selected = self.messages.selected();
                self.unselect();
                if let [line] = &selected[..]
                    && message::is_from_person(line)
                {
                    (self.person)(line.nick.clone());
                }
            }
            Key::space | Key::BackSpace | Key::Tab => {
                self.unselect();
                return false;
            }
            _ => {
                if typing::starts_text(key, state) {
                    self.unselect();
                }
                return false;
            }
        }
        true
    }

    /// Selects the newest visible message, which is the last one for a user at the end of the chat.
    fn start_steps(self: &Rc<Self>) -> bool {
        let bottom = f64::from(self.messages.view.height());
        let Some((line, _)) = self.messages.message_at(bottom) else { return false };
        self.field.focus();
        self.step_to(&line, Selection::one(line.position()));
        self.selecting.is_stepping.set(true);
        // Translators: Keys, each with what it does.
        let keys = gettext("Ctrl+C Copy  ·  Ctrl+S Save  ·  Shift+F10 Menu  ·  Esc Back");
        self.field.show_hint(Some(&keys));
        announce(&self.messages.view, &keys, Priority::Low);
        true
    }

    /// Goes to the next message in a direction. Below the newest one is the field.
    fn step(self: &Rc<Self>, way: Way, extends: bool) {
        let Some(selection) = self.messages.selection() else { return };
        if let Some(line) = self.messages.next_message(selection.end, way) {
            let place = line.position();
            let selection = if extends { selection.to(place) } else { Selection::one(place) };
            self.step_to(&line, selection);
        } else if way == Way::On && !extends && self.has_end.get() {
            self.unselect();
        }
    }

    fn step_to(&self, line: &Line, selection: Selection) {
        self.messages.select(Some(selection));
        if let Some(row) = self.row_of(line.id).and_then(|row| u32::try_from(row).ok()) {
            self.messages.view.scroll_to(row, gtk::ListScrollFlags::NONE, None);
        }
        let shown = text::copy(&line.text, 0, usize::MAX);
        announce(&self.messages.view, &format!("{}: {shown}", line.nick), Priority::Medium);
    }

    /// Goes on from a message that has just disappeared.
    pub(super) fn keep_step(&self) {
        let Some(selection) = self.messages.selection() else { return };
        if !self.selecting.is_stepping.get() || !self.messages.selected().is_empty() {
            return;
        }
        let next = |way| self.messages.next_message(selection.end, way);
        match next(Way::On).or_else(|| next(Way::Back)) {
            Some(line) => self.step_to(&line, Selection::one(line.position())),
            None => self.unselect(),
        }
    }

    /// Ends each selection of whole messages, also that of the keyboard.
    pub(super) fn unselect(&self) {
        self.messages.select(None);
        if self.selecting.is_stepping.take() {
            self.field.show_hint(None);
        }
    }

    /// Saves the selected messages, or opens the note of a saved one.
    fn save(&self) -> bool {
        let lines = self.messages.selected();
        let deed = message::deed_of_save_key(&lines).filter(|_| !lines.is_empty());
        if let Some(deed) = deed {
            (self.act)(deed, lines);
        }
        deed.is_some()
    }

    /// Copies what the user selected in the messages, unless the part with the focus has a selection of its own.
    fn copy(&self) -> bool {
        let focus = self.column.root().and_then(|root| root.focus());
        let field = focus.and_downcast::<gtk::TextView>();
        let has_text = field.is_some_and(|field| field.buffer().has_selection());
        // The keyboard is with the messages now, whatever the field still has.
        if has_text && !self.selecting.is_stepping.get() {
            return false;
        }
        let lines = self.messages.selected();
        if !lines.is_empty() {
            (self.act)(Deed::Copy, lines);
            return true;
        }
        let text = self.messages.selected_text();
        if let Some((_, text)) = &text {
            self.column.clipboard().set_text(text);
        }
        text.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Talk;
    use super::*;
    use crate::screen::frames;

    const NONE: ModifierType = ModifierType::empty();
    const CONTROL: ModifierType = ModifierType::CONTROL_MASK;
    const SHIFT: ModifierType = ModifierType::SHIFT_MASK;

    impl Talk {
        fn press_key(&self, key: Key, state: ModifierType) -> bool {
            let is_taken = self.conversation.take_key(key, state);
            frames(&self.window, 2);
            is_taken
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_arrows_go_through_the_messages() {
        let talk = Talk::new(60);
        assert!(!talk.press_key(Key::Up, NONE), "the arrows belong to the field");
        assert!(talk.press_key(Key::Up, CONTROL));
        assert_eq!(talk.marked(), [60]);
        assert!(talk.conversation.field.is_focused());
        assert!(talk.conversation.field.text_above().starts_with("Ctrl+C"));
        // Each message comes into the window, and the list no longer follows new ones.
        for id in (20..60).rev() {
            assert!(talk.press_key(Key::Up, NONE));
            assert_eq!(talk.marked(), [id]);
            let list = &talk.conversation.messages;
            let bounds = list.row_of(id).unwrap().compute_bounds(&list.view).unwrap();
            assert!(bounds.y() > -1.0, "message {id} is hidden by {} pixels", -bounds.y());
        }
        assert!(!talk.conversation.follows());
        assert!(talk.press_key(Key::Down, SHIFT) && talk.press_key(Key::Down, SHIFT));
        assert_eq!(talk.marked(), [20, 21, 22]);
        assert!(talk.press_key(Key::c, CONTROL));
        assert_eq!(talk.acts.take(), [(Deed::Copy, vec![20, 21, 22])]);
        assert!(talk.press_key(Key::Down, NONE));
        assert_eq!(talk.marked(), [23], "the arrow goes on from the end of the selection");
        // Below the newest message is the field.
        for _ in 23..60 {
            assert!(talk.press_key(Key::Down, NONE));
        }
        assert_eq!(talk.marked(), [60]);
        assert!(talk.press_key(Key::Down, NONE));
        assert_eq!(talk.marked(), [0; 0]);
        assert_eq!(talk.conversation.field.text_above(), "");
        assert!(!talk.press_key(Key::Down, NONE));
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn text_goes_from_the_messages_to_the_field() {
        let talk = Talk::new(20);
        for (key, state, is_taken) in [
            (Key::a, NONE, false),
            (Key::A, SHIFT, false),
            (Key::space, NONE, false),
            // The field could have a text that the user does not want to send now.
            (Key::Return, NONE, true),
            (Key::Escape, NONE, true),
        ] {
            talk.press_key(Key::Up, CONTROL);
            talk.press_key(Key::Up, NONE);
            assert_eq!(talk.marked(), [19]);
            for other in [Key::Shift_L, Key::Control_L, Key::F9] {
                assert!(!talk.press_key(other, NONE));
                assert_eq!(talk.marked(), [19], "{other:?} is not a text");
            }
            assert_eq!(talk.press_key(key, state), is_taken, "{key:?}");
            assert_eq!(talk.marked(), [0; 0], "{key:?}");
            assert!(!talk.press_key(Key::Up, NONE), "{key:?} ends the way through the messages");
        }
        assert_eq!(talk.people.take(), ["ben"], "Enter is about the person");
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_next_message_takes_the_place_of_a_deleted_one() {
        let mut talk = Talk::new(20);
        talk.press_key(Key::Up, CONTROL);
        for _ in 0..5 {
            talk.press_key(Key::Up, NONE);
        }
        assert_eq!(talk.marked(), [15]);
        talk.remove(15);
        frames(&talk.window, 2);
        assert_eq!(talk.marked(), [16]);
    }
}
