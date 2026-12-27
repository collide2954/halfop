//! The settings that belong to no network, as this window uses and shows them.

use std::mem;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Request, TEXT_SIZES};

use super::Window;
use crate::announce::announce;
use crate::menu::Choice;
use crate::settings::{Handlers, Settings};
use crate::shortcuts;

impl Window {
    pub(super) fn settings(window: &Weak<Self>) -> Settings {
        let (sender, adder, editor) = (window.clone(), window.clone(), window.clone());
        let pauser = window.clone();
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
            pause_shortcuts: Box::new(move |is_paused| {
                let Some(window) = pauser.upgrade() else { return };
                let Some(app) = window.frame.application() else { return };
                if is_paused {
                    shortcuts::pause(&app);
                } else {
                    window.apply_shortcuts();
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

    /// Gives the actions the keys of the user, and names them in the hints.
    fn apply_shortcuts(&self) {
        let model = self.model.borrow();
        let Some(preferences) = &model.preferences else { return };
        if let Some(app) = self.frame.application() {
            shortcuts::apply(&app, &preferences.shortcuts);
        }
        self.header.show_keys(&preferences.shortcuts);
    }

    /// Changes the size of the messages to the one that follows from the current one.
    pub(super) fn change_text_size(&self, next: impl Fn(u16) -> u16) {
        let Some(mut preferences) = self.model.borrow().preferences.clone() else { return };
        let size = next(preferences.messages.text_size);
        let text = gettext("Text size {number}%").replace("{number}", &size.to_string());
        announce(&self.frame, &text, gtk::AccessibleAnnouncementPriority::Medium);
        if mem::replace(&mut preferences.messages.text_size, size) != size {
            self.link.send(Request::ChangePreferences { preferences });
        }
    }

    pub(super) fn show_preferences(&self) {
        self.apply_shortcuts();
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
        let size = messages.text_size.clamp(TEXT_SIZES[0], TEXT_SIZES[TEXT_SIZES.len() - 1]);
        self.text_size.load_from_string(&text_style(size));
        self.settings.show(preferences);
    }
}

/// The messages, the found ones and the field have this size. The line above the field stays smaller than they are.
fn text_style(size: u16) -> String {
    let small = f64::from(size) * 0.82;
    format!(
        ".messages, .results, .field {{ font-size: {size}%; }} .above {{ font-size: {small:.0}%; }}"
    )
}

/// The next larger size of the text, or the largest one.
pub(super) fn larger(size: u16) -> u16 {
    TEXT_SIZES.into_iter().find(|next| *next > size).unwrap_or(size)
}

/// The next smaller size of the text, or the smallest one.
pub(super) fn smaller(size: u16) -> u16 {
    TEXT_SIZES.into_iter().rev().find(|next| *next < size).unwrap_or(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_of_the_text_has_steps_and_ends() {
        assert_eq!((larger(100), smaller(100)), (110, 90));
        assert_eq!((larger(105), smaller(105)), (110, 100), "a size from the settings file");
        assert_eq!((larger(200), smaller(70)), (200, 70));
    }
}
