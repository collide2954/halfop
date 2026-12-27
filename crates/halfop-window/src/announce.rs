//! Speaks to the user of a screen reader about something that has no focus.

use std::sync::OnceLock;

use adw::prelude::*;
use gtk::AccessibleAnnouncementPriority as Priority;

/// GTK uses this class when the computer has no service for screen readers. In GTK 4.24, it has no function for a text,
/// so a call would crash the program.
const SILENT: &str = "GtkTestATContext";

/// Speaks a text, if the computer has a service for screen readers.
pub fn announce(widget: &impl IsA<gtk::Widget>, text: &str, priority: Priority) {
    static IS_ABLE: OnceLock<bool> = OnceLock::new();
    let widget: &gtk::Widget = widget.upcast_ref();
    let is_able = || {
        // The service can be off, and then there is no context at all.
        gtk::ATContext::create(gtk::AccessibleRole::Generic, widget, &widget.display())
            .is_some_and(|context| context.type_().name() != SILENT)
    };
    if *IS_ABLE.get_or_init(is_able) {
        widget.announce(text, priority);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen;

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_computer_without_a_screen_reader_stays_silent() {
        screen::start();
        let button = gtk::Button::new();
        let window = gtk::Window::builder().child(&button).build();
        window.present();
        screen::frames(&window, 3);
        assert!(button.is_mapped());
        // The tests run without the service, and GTK crashes here without the check.
        announce(&button, "text", Priority::Medium);
    }
}
