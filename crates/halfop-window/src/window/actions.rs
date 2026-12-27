//! What the shortcuts and the main menu do.

use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;

use super::preferences::{larger, smaller};
use super::{Page, Window};
use crate::model::Pane;
use crate::sidebar::Side;
use crate::styles::Style;
use crate::{about, shortcuts, width};

impl Window {
    pub(super) fn add_actions(self: &Rc<Self>) {
        let action = |name: &str, run: fn(&Rc<Self>)| {
            let weak = Rc::downgrade(self);
            let action = gio::ActionEntry::builder(name)
                .activate(move |_: &adw::ApplicationWindow, _, _| {
                    if let Some(window) = weak.upgrade() {
                        run(&window);
                    }
                })
                .build();
            self.frame.add_action_entries([action]);
        };
        action("add-network", Self::add_network);
        action("jump", Self::jump);
        action("mark-all-as-read", |window| window.see_all(None));
        action("move-chat-up", |window| window.move_open(Side::Above));
        action("move-chat-down", |window| window.move_open(Side::Below));
        action("narrower-list", |window| window.change_width(-width::STEP));
        action("wider-list", |window| window.change_width(width::STEP));
        action("next-chat", |window| window.step_pane(1));
        action("next-unread", Self::next_unread);
        action("previous-chat", |window| window.step_pane(-1));
        action("search", |window| {
            let has_place =
                window.model.borrow().open.is_some() || window.shown_page.get().is_some();
            if window.page.get() != Some(Page::Chats) || !has_place {
                return;
            }
            window.split.set_show_content(true);
            if window.header.search.is_active() {
                window.search.focus();
            } else {
                window.header.search.set_active(true);
            }
        });
        action("members", |window| {
            let people = &window.header.people;
            people.set_active(!people.is_active());
        });
        action("settings", Self::open_settings);
        action("shortcuts", |window| shortcuts::show(&window.frame));
        action("bold", |window| window.toggle_style(Style::Bold));
        action("italic", |window| window.toggle_style(Style::Italic));
        action("monospace", |window| window.toggle_style(Style::Monospace));
        action("larger-text", |window| window.change_text_size(larger));
        action("smaller-text", |window| window.change_text_size(smaller));
        action("usual-text", |window| window.change_text_size(|_| 100));
        action("close", |window| window.frame.close());
        action("about", |window| about::show(&window.frame));
    }

    /// Changes the text in the message field with the cursor.
    fn toggle_style(&self, style: Style) {
        let fields = Pane::ALL.map(|pane| &self.talk(pane).0.field);
        if let Some(field) = fields.into_iter().find(|field| field.is_focused()) {
            field.toggle(style);
        }
    }
}
