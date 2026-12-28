//! The settings that belong to no network, as this window uses and shows them.

use std::mem;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Kind, Line, Notice, Reading, Request, TEXT_SIZES};

use super::Window;
use crate::announce::announce;
use crate::menu::Choice;
use crate::model::{Pane, Place};
use crate::settings::{Handlers, Settings};
use crate::{shortcuts, text};

impl Window {
    pub(super) fn settings(window: &Weak<Self>) -> Settings {
        let (sender, adder, editor) = (window.clone(), window.clone(), window.clone());
        let pauser = window.clone();
        let (deleter, historian) = (window.clone(), window.clone());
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
            history: Box::new(move |deed, place| {
                if let Some(window) = historian.upgrade() {
                    window.open_history(deed, place.cloned());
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

    pub(super) fn show_ignored(&self) {
        self.settings.show_ignored(&self.model.borrow().ignored);
    }

    /// Without the settings of the background part, there is nothing to change.
    pub(super) fn open_settings(self: &Rc<Self>) {
        let model = self.model.borrow();
        if let Some(preferences) = &model.preferences {
            self.settings.open(&self.frame, preferences, &model.networks, &model.ignored);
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

    pub(super) fn open_chat_settings(&self, place: &Place) {
        let model = self.model.borrow();
        if let (Some(preferences), Some(chat)) = (&model.preferences, model.chat(place)) {
            self.settings.open_chat(&self.frame, preferences, place, chat.is_channel);
        }
    }

    /// Shows the messages of each chat in the font that the user wants there.
    pub(super) fn show_fonts(&self) {
        let model = self.model.borrow();
        let Some(preferences) = &model.preferences else { return };
        for pane in Pane::ALL {
            if let Some(Place { network, chat }) = model.pane(pane).map(|open| &open.place) {
                let is_on = preferences.is_monospace(network, chat);
                set_class(&self.talk(pane).0.column, "code-chat", is_on);
            }
        }
    }

    /// Reads a new message of the open chat to the user of a screen reader.
    pub(super) fn read_aloud(&self, notice: &Notice) {
        let Notice::Line { network, chat, line } = notice else { return };
        let model = self.model.borrow();
        let place = Place { network: network.clone(), chat: chat.clone() };
        let is_open = model.pane(Pane::Chat).is_some_and(|open| open.place == place);
        if !is_open || !self.frame.is_active() {
            return;
        }
        let own = model.preferences.as_ref().and_then(|all| all.chat(network, chat));
        let reading = own.map_or_else(Reading::default, |own| own.read_aloud);
        let is_channel = model.chat(&place).is_some_and(|chat| chat.is_channel);
        if is_read(reading, line, is_channel) {
            let text = text::copy(&line.text, 0, usize::MAX);
            let colon = if line.kind == Kind::Action { "" } else { ":" };
            let text = format!("{}{colon} {text}", line.nick);
            announce(&self.frame, &text, gtk::AccessibleAnnouncementPriority::Low);
        }
    }

    pub(super) fn show_preferences(&self) {
        self.apply_shortcuts();
        let model = self.model.borrow();
        let Some(preferences) = &model.preferences else { return };
        let messages = &preferences.messages;
        set_class(&self.frame, "code-font", messages.monospace);
        set_class(&self.frame, "few-colors", messages.few_colors);
        self.show_fonts();
        let size = messages.text_size.clamp(TEXT_SIZES[0], TEXT_SIZES[TEXT_SIZES.len() - 1]);
        self.text_size.load_from_string(&text_style(size));
        self.settings.show(preferences);
    }
}

fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, is_on: bool) {
    if is_on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

/// Whether a screen reader says a new message without a question of its user.
const fn is_read(reading: Reading, line: &Line, is_channel: bool) -> bool {
    let is_wanted = match reading {
        Reading::ForUser => line.is_mention || !is_channel,
        Reading::All => true,
        Reading::Nothing => false,
    };
    is_wanted && line.kind.is_text() && !line.is_own
}

/// The messages, the found ones and the field have this size. The line above the field stays smaller than they are.
fn text_style(size: u16) -> String {
    let small = f64::from(size) * 0.82;
    format!(
        ".messages, .results, .field, .talk {{ font-size: {size}%; }} .above {{ font-size: {small:.0}%; }}"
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
    use halfop_link::Delivery;

    use super::*;

    #[test]
    fn the_size_of_the_text_has_steps_and_ends() {
        assert_eq!((larger(100), smaller(100)), (110, 90));
        assert_eq!((larger(105), smaller(105)), (110, 100), "a size from the settings file");
        assert_eq!((larger(200), smaller(70)), (200, 70));
    }

    #[test]
    fn a_screen_reader_says_what_is_for_the_user() {
        let line = |is_own, is_mention, kind| Line {
            id: 1,
            time: 0,
            nick: "beth".to_owned(),
            kind,
            text: "hi".to_owned(),
            is_own,
            is_mention,
            delivery: Delivery::Sent,
            note: None,
        };
        let message = |is_mention| line(false, is_mention, Kind::Message);
        for (reading, in_channel, in_conversation) in [
            (Reading::ForUser, false, true),
            (Reading::All, true, true),
            (Reading::Nothing, false, false),
        ] {
            assert_eq!(is_read(reading, &message(false), true), in_channel);
            assert_eq!(is_read(reading, &message(false), false), in_conversation);
        }
        assert!(is_read(Reading::ForUser, &message(true), true));
        assert!(!is_read(Reading::Nothing, &message(true), true));
        assert!(!is_read(Reading::All, &line(true, false, Kind::Message), true));
        assert!(!is_read(Reading::All, &line(false, false, Kind::Join), true));
    }
}
