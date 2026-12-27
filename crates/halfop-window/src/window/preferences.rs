//! The settings that belong to no network, as this window uses and shows them.

use std::rc::{Rc, Weak};

use adw::prelude::*;

use super::Window;
use crate::menu::Choice;
use crate::settings::{Handlers, Settings};

impl Window {
    pub(super) fn settings(window: &Weak<Self>) -> Settings {
        let (sender, adder, editor) = (window.clone(), window.clone(), window.clone());
        let deleter = window.clone();
        Settings::new(Handlers {
            send: Box::new(move |request| {
                if let Some(window) = sender.upgrade() {
                    window.link.send(request);
                }
            }),
            add_network: Box::new(move || {
                if let Some(window) = adder.upgrade() {
                    window.add_network();
                }
            }),
            delete_all: Box::new(move || {
                if let Some(window) = deleter.upgrade() {
                    window.ask_about_deletion();
                }
            }),
            edit: Box::new(move |network| {
                if let Some(window) = editor.upgrade() {
                    window.networks.choose(network, Choice::Edit);
                }
            }),
        })
    }

    /// Without the settings of the background part, there is nothing to change.
    pub(super) fn open_settings(self: &Rc<Self>) {
        let model = self.model.borrow();
        if let Some(preferences) = &model.preferences {
            self.settings.open(&self.frame, preferences, &model.networks);
        }
    }

    pub(super) fn show_preferences(&self) {
        let model = self.model.borrow();
        let Some(preferences) = &model.preferences else { return };
        let messages = &preferences.messages;
        for (class, is_on) in
            [("code-font", messages.monospace), ("few-colors", messages.few_colors)]
        {
            if is_on {
                self.frame.add_css_class(class);
            } else {
                self.frame.remove_css_class(class);
            }
        }
        self.settings.show(preferences);
    }
}
