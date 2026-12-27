//! The bar above a chat, with its name and its topic.

use std::cell::RefCell;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};

use crate::color::Theme;
use crate::menu::Menu;
use crate::shortcuts::{Changes, hint, of};
use crate::{address, lists, text};

#[derive(Debug)]
pub struct Header {
    pub bar: adw::HeaderBar,
    /// Shows or hides the members.
    pub people: gtk::ToggleButton,
    /// Shows the search in the place of the chat.
    pub search: gtk::ToggleButton,
    menu: gtk::MenuButton,
    /// What the menu was made for.
    shown: RefCell<Option<Menu>>,
    count: adw::ButtonContent,
    name: gtk::Label,
    topic: gtk::MenuButton,
    /// The narrowest window hides the topic, so that the name has enough space.
    pub topic_place: adw::Bin,
    topic_line: gtk::Label,
    full_topic: gtk::Label,
}

impl Header {
    pub fn new() -> Self {
        let name = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["name"])
            .build();
        lists::explain_cut(&name);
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
        address::guard(&full_topic);
        let topic = gtk::MenuButton::builder()
            .child(&topic_line)
            .css_classes(["flat", "topic"])
            .tooltip_text(gettext("Show the whole topic"))
            .popover(&gtk::Popover::builder().child(&full_topic).build())
            .build();
        let count =
            adw::ButtonContent::builder().icon_name("system-users-symbolic").label("0").build();
        let people = gtk::ToggleButton::builder()
            .child(&count)
            .css_classes(["flat", "people"])
            .visible(false)
            .tooltip_text(gettext("Members"))
            .build();
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .visible(false)
            .tooltip_text(gettext("Chat Menu"))
            .build();
        menu.update_property(&[gtk::accessible::Property::Label(&gettext("Chat Menu"))]);
        let search = gtk::ToggleButton::builder()
            .icon_name("system-search-symbolic")
            .tooltip_text(gettext("Search"))
            .build();
        search.update_property(&[gtk::accessible::Property::Label(&gettext("Search"))]);
        let bar = adw::HeaderBar::builder().show_title(false).build();
        let content = gtk::Box::builder().spacing(6).margin_start(18).build();
        content.append(&name);
        let topic_place = adw::Bin::builder().child(&topic).build();
        content.append(&topic_place);
        bar.pack_start(&content);
        bar.pack_end(&menu);
        bar.pack_end(&people);
        bar.pack_end(&search);
        let shown = RefCell::default();
        Self {
            bar,
            people,
            search,
            menu,
            shown,
            count,
            name,
            topic,
            topic_place,
            topic_line,
            full_topic,
        }
    }

    /// Shows the menu of the open chat, or of the network on its page.
    pub fn show_menu(&self, menu: Option<Menu>) {
        // Another model would close a menu that is open.
        if *self.shown.borrow() == menu {
            return;
        }
        self.menu.set_visible(menu.is_some());
        if let Some(menu) = &menu {
            self.menu.set_menu_model(Some(&menu.model()));
            self.menu.set_tooltip_text(Some(&menu.title()));
            self.menu.update_property(&[gtk::accessible::Property::Label(&menu.title())]);
        }
        self.shown.replace(menu);
    }

    /// Names the keys of the user in the hints.
    pub fn show_keys(&self, changes: &Changes) {
        let people = hint(&gettext("Members"), of(changes, "members").as_ref());
        self.people.set_tooltip_text(Some(&people));
        let search = hint(&gettext("Search"), of(changes, "search").as_ref());
        self.search.set_tooltip_text(Some(&search));
    }

    /// Shows how many people are there. A place without people has no button for them.
    pub fn show_people(&self, count: usize) {
        let text = count.to_string();
        let number = u32::try_from(count).unwrap_or(u32::MAX);
        let spoken = ngettext("%d member", "%d members", number).replace("%d", &text);
        self.people.update_property(&[gtk::accessible::Property::Label(&spoken)]);
        self.count.set_label(&text);
        self.people.set_visible(count > 0);
    }

    pub fn show(&self, name: &str, topic: &str) {
        self.name.set_text(name);
        self.full_topic.set_markup(&text::markup(topic, Theme::current()));
        self.topic_line.set_text(&self.full_topic.text());
        self.topic.set_visible(!topic.is_empty());
    }
}
