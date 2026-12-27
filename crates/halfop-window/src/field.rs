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
        // The same columns as in the messages, so that the texts line up.
        let time = gtk::Label::builder().css_classes(["time"]).build();
        let nick = gtk::Label::builder()
            .xalign(1.0)
            .valign(gtk::Align::Start)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(1)
            .build();
        let area = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        area.add_css_class("field");
        area.append(&time);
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

    pub fn focus(&self) {
        self.view.grab_focus();
    }

    /// Names the field, and shows the nick that writes in it.
    pub fn set_chat(&self, hint: &str, nick: &str) {
        self.nick.set_text(nick);
        self.nick.set_css_classes(&["nick", &person::class(nick)]);
        self.hint.set_text(hint);
        self.view.update_property(&[gtk::accessible::Property::Label(hint)]);
    }
}
