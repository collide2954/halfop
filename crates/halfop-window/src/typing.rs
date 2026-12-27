//! Text goes to the message field or to the search, whichever part of the window has the focus.

use adw::prelude::*;
use gtk::gdk::{Key, ModifierType};
use gtk::glib;

/// Gives each letter that no part of the window uses to a field. `enter` moves the focus there, if there is one.
pub fn connect(window: &adw::ApplicationWindow, enter: impl Fn() -> Option<gtk::Widget> + 'static) {
    let keys = gtk::EventControllerKey::new();
    let frame = window.downgrade();
    keys.connect_key_pressed(move |keys, key, _, state| {
        let Some(frame) = frame.upgrade() else { return glib::Propagation::Proceed };
        // Dialogs and menus have letters of their own.
        let is_outside = frame.visible_dialog().is_some()
            || GtkWindowExt::focus(&frame)
                .and_then(|focus| focus.native())
                .is_some_and(|native| native != frame);
        if is_outside || !starts_text(key, state) {
            return glib::Propagation::Proceed;
        }
        let is_taken = enter().is_some_and(|field| keys.forward(&field));
        if is_taken { glib::Propagation::Stop } else { glib::Propagation::Proceed }
    });
    window.add_controller(keys);
}

/// A space presses buttons, and no message starts with one.
pub fn starts_text(key: Key, state: ModifierType) -> bool {
    let shortcuts = ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SUPER_MASK;
    let is_letter =
        key.to_unicode().is_some_and(|letter| !letter.is_control() && !letter.is_whitespace());
    // An accent waits for its letter.
    let is_accent = key.name().is_some_and(|name| name.starts_with("dead_"));
    !state.intersects(shortcuts) && (is_letter || is_accent || key == Key::Multi_key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_start_a_message_and_shortcuts_do_not() {
        let none = ModifierType::empty();
        for key in [Key::a, Key::ssharp, Key::Cyrillic_a, Key::slash, Key::_1, Key::dead_acute] {
            assert!(starts_text(key, none), "{key:?}");
        }
        assert!(starts_text(Key::A, ModifierType::SHIFT_MASK));
        for key in [
            Key::space,
            Key::Return,
            Key::Tab,
            Key::Escape,
            Key::BackSpace,
            Key::Delete,
            Key::Up,
            Key::F9,
            Key::Shift_L,
        ] {
            assert!(!starts_text(key, none), "{key:?}");
        }
        for state in [ModifierType::CONTROL_MASK, ModifierType::ALT_MASK, ModifierType::SUPER_MASK]
        {
            assert!(!starts_text(Key::a, state), "{state:?}");
        }
    }
}
