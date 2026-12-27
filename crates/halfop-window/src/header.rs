//! The bar above a chat, with its name and its topic.

use adw::prelude::*;
use gettextrs::gettext;

use crate::text;

#[derive(Clone, Debug)]
pub struct Header {
    pub bar: adw::HeaderBar,
    /// Shows or hides the members.
    pub people: gtk::ToggleButton,
    name: gtk::Label,
    topic: gtk::MenuButton,
    topic_line: gtk::Label,
    full_topic: gtk::Label,
}

impl Header {
    pub fn new() -> Self {
        let name = gtk::Label::builder().css_classes(["name"]).build();
        let topic_line = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.0)
            .css_classes(["quiet"])
            .build();
        let full_topic = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .selectable(true)
            .max_width_chars(60)
            .css_classes(["full-topic"])
            .build();
        let topic = gtk::MenuButton::builder()
            .child(&topic_line)
            .css_classes(["flat", "topic"])
            .tooltip_text(gettext("Show the whole topic"))
            .popover(&gtk::Popover::builder().child(&full_topic).build())
            .build();
        let people = gtk::ToggleButton::builder()
            .icon_name("system-users-symbolic")
            .active(true)
            .visible(false)
            .tooltip_text(gettext("Members (F9)"))
            .build();
        people.update_property(&[gtk::accessible::Property::Label(&gettext("Members"))]);
        let bar = adw::HeaderBar::builder().show_title(false).build();
        let content = gtk::Box::builder().spacing(6).margin_start(18).build();
        content.append(&name);
        content.append(&topic);
        bar.pack_start(&content);
        bar.pack_end(&people);
        Self { bar, people, name, topic, topic_line, full_topic }
    }

    pub fn show(&self, name: &str, topic: &str) {
        self.name.set_text(name);
        self.full_topic.set_markup(&text::markup(topic));
        self.topic_line.set_text(&self.full_topic.text());
        self.topic.set_visible(!topic.is_empty());
    }
}
