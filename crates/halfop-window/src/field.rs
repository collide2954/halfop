//! The field for a new message.

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::person;

#[derive(Clone, Debug)]
pub struct Field {
    pub area: gtk::Box,
    nick: gtk::Label,
    view: gtk::TextView,
    hint: gtk::Label,
}

impl Field {
    /// `send` runs when the user presses Enter.
    pub fn new(send: impl Fn() + 'static) -> Self {
        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .accepts_tab(false)
            .hexpand(true)
            .build();
        let hint = gtk::Label::builder()
            .xalign(0.0)
            .can_target(false)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["quiet"])
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            // A bar would need more height than one line has.
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(140)
            .child(&view)
            .build();
        let text = gtk::Overlay::builder().child(&scroll).build();
        text.add_overlay(&hint);
        // The nick stands at the edge, and a long one leaves space for the text.
        let nick = gtk::Label::builder()
            .valign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(16)
            .build();
        let area = gtk::Box::builder().spacing(12).build();
        area.add_css_class("field");
        area.append(&nick);
        area.append(&text);
        let shown = hint.clone();
        view.buffer().connect_changed(move |buffer| shown.set_visible(buffer.char_count() == 0));
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            // Shift and Enter start a new line.
            let is_enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
            if !is_enter || state.contains(gdk::ModifierType::SHIFT_MASK) {
                return glib::Propagation::Proceed;
            }
            send();
            glib::Propagation::Stop
        });
        view.add_controller(keys);
        Self { area, nick, view, hint }
    }

    pub fn text(&self) -> String {
        let buffer = self.view.buffer();
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).into()
    }

    pub fn clear(&self) {
        self.view.buffer().set_text("");
    }

    /// Shows the draft of another chat. Undo cannot bring back the text of the last one, which can be private.
    pub fn set_text(&self, text: &str) {
        let buffer = self.view.buffer();
        buffer.begin_irreversible_action();
        buffer.set_text(text);
        buffer.end_irreversible_action();
    }

    pub fn connect_changed(&self, run: impl Fn() + 'static) {
        self.view.buffer().connect_changed(move |_| run());
    }

    pub fn focus(&self) {
        self.view.grab_focus();
    }

    /// Names the field, and shows the nick that writes in it.
    pub fn set_chat(&self, hint: &str, nick: &str) {
        self.nick.set_text(nick);
        self.nick.set_css_classes(&["nick", &person::style(nick, true)]);
        self.hint.set_text(hint);
        self.view.update_property(&[gtk::accessible::Property::Label(hint)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen;

    #[gtk::test]
    #[ignore = "needs a display"]
    fn undo_stays_in_its_chat() {
        screen::start();
        let field = Field::new(|| ());
        let buffer = field.view.buffer();
        buffer.insert_at_cursor("a private word");
        assert!(buffer.can_undo());
        field.set_text("the draft of another chat");
        buffer.undo();
        assert_eq!(field.text(), "the draft of another chat");
        buffer.insert_at_cursor(", and more");
        assert_eq!(field.text(), "the draft of another chat, and more", "the cursor is at the end");
    }
}
