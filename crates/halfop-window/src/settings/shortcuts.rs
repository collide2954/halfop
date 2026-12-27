//! The page with the shortcuts in the settings window, and the question for new keys.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::accessible::Property;
use gtk::{gdk, glib};
use halfop_link::shortcuts::{ACTIONS, Keys, Refusal};

use super::{Rows, add_advanced, group};
use crate::announce::announce;
use crate::dialogs;
use crate::shortcuts::{Changes, all, hint, of, pressed, title, trigger};

const SET: &str = "set";

/// The page with a row for each action.
pub(super) fn page(rows: &Rc<Rows>) -> adw::PreferencesPage {
    let page = super::page(&gettext("_Shortcuts"), "input-keyboard-symbolic");
    let of = |actions: &[&'static str]| -> Vec<_> {
        actions.iter().map(|action| row(rows, action)).collect()
    };
    let chats = of(&[
        "jump",
        "next-unread",
        "next-chat",
        "previous-chat",
        "search",
        "members",
        "mark-all-as-read",
    ]);
    page.add(&group(&gettext("Chats"), &widgets(&chats)));
    let field = of(&["bold", "italic", "monospace"]);
    page.add(&group(&gettext("Message Field"), &widgets(&field)));
    let window =
        of(&["larger-text", "smaller-text", "usual-text", "settings", "shortcuts", "close"]);
    page.add(&group(&gettext("Window"), &widgets(&window)));
    let list = of(&["move-chat-up", "move-chat-down", "wider-list", "narrower-list"]);
    add_advanced(rows, &page, &widgets(&list));
    page
}

fn widgets(rows: &[adw::ActionRow]) -> Vec<&gtk::Widget> {
    rows.iter().map(Cast::upcast_ref).collect()
}

fn row(rows: &Rc<Rows>, action: &'static str) -> adw::ActionRow {
    let name = title(action);
    let row = adw::ActionRow::builder().title(&name).use_markup(false).activatable(true).build();
    let usual = ACTIONS.iter().find(|(known, _)| *known == action).map(|(_, usual)| *usual);
    let reset = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text(gettext("Back to {keys}").replace("{keys}", usual.unwrap_or_default()))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    // Several rows have such a button.
    let label = gettext("Usual keys for “{action}”").replace("{action}", &name);
    reset.update_property(&[Property::Label(&label)]);
    let weak = Rc::downgrade(rows);
    reset.connect_clicked(move |_| {
        if let Some(rows) = weak.upgrade() {
            rows.change(|preferences| drop(preferences.shortcuts.remove(action)));
        }
    });
    let keys = adw::ShortcutLabel::new("");
    keys.set_disabled_text(&gettext("None"));
    keys.set_valign(gtk::Align::Center);
    row.add_suffix(&reset);
    row.add_suffix(&keys);
    let weak = Rc::downgrade(rows);
    row.connect_activated(move |row| {
        if let Some(rows) = weak.upgrade() {
            ask(&rows, row, action);
        }
    });
    let shown = row.clone();
    rows.follow(move |preferences| {
        let now = of(&preferences.shortcuts, action);
        keys.set_accelerator(&now.as_ref().map_or_default(trigger));
        let text = now.map_or_else(|| gettext("None"), |keys| keys.to_string());
        shown.upcast_ref::<gtk::Widget>().update_property(&[Property::Description(&text)]);
        reset.set_visible(preferences.shortcuts.contains_key(action));
    });
    row
}

/// The changes after an action got new keys, or none. The action that had them loses them.
fn with(mut changes: Changes, action: &str, keys: Option<&Keys>) -> Changes {
    if let Some(other) = keys.and_then(|keys| user(&changes, action, keys)) {
        changes.insert(other.to_owned(), String::new());
    }
    let text = keys.map_or_default(ToString::to_string);
    if ACTIONS.contains(&(action, &text)) {
        changes.remove(action);
    } else {
        changes.insert(action.to_owned(), text);
    }
    changes
}

/// The other action that has these keys now.
fn user(changes: &Changes, action: &str, keys: &Keys) -> Option<&'static str> {
    let mut others = all(changes).into_iter().filter(|(name, _)| *name != action);
    others.find(|(_, taken)| taken.as_ref() == Some(keys)).map(|(name, _)| name)
}

fn refusal(refusal: Refusal) -> String {
    match refusal {
        Refusal::Unknown => gettext("This key cannot be a shortcut"),
        Refusal::Types => gettext("A shortcut needs Ctrl, Alt or Super"),
        Refusal::Fixed => gettext("These keys always do something else"),
    }
}

/// Waits for new keys, and sets them once the user confirms them.
fn ask(rows: &Rc<Rows>, parent: &impl IsA<gtk::Widget>, action: &'static str) {
    let changes = rows.current.borrow().shortcuts.clone();
    let name = title(action);
    let press = gettext("Press new keys for “{action}”, or Backspace to have none");
    let label = adw::ShortcutLabel::new("");
    label.set_accelerator(&of(&changes, action).as_ref().map_or_default(trigger));
    label.set_disabled_text(&gettext("None"));
    label.set_halign(gtk::Align::Center);
    let question = adw::AlertDialog::builder()
        .heading(gettext("Set Shortcut"))
        .body(press.replace("{action}", &name))
        .extra_child(&label)
        .close_response("cancel")
        .default_response(SET)
        .build();
    question.add_responses(&[("cancel", &gettext("_Cancel")), (SET, &gettext("_Set"))]);
    question.set_response_appearance(SET, adw::ResponseAppearance::Suggested);
    question.set_response_enabled(SET, false);
    let chosen: Rc<RefCell<Option<Option<Keys>>>> = Rc::default();

    let controller = gtk::EventControllerKey::new();
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    let (weak, taken, known) = (question.downgrade(), Rc::clone(&chosen), changes.clone());
    controller.connect_key_pressed(move |_, key, _, state| {
        let state = state & gtk::accelerator_get_default_mod_mask();
        // The keys that move between the buttons and press them.
        let is_for_dialog = matches!(
            key,
            gdk::Key::Tab
                | gdk::Key::ISO_Left_Tab
                | gdk::Key::Escape
                | gdk::Key::Return
                | gdk::Key::KP_Enter
                | gdk::Key::space
        ) && (state - gdk::ModifierType::SHIFT_MASK).is_empty();
        let is_shift_escape = key == gdk::Key::Escape && !state.is_empty();
        let Some(question) = weak.upgrade() else { return glib::Propagation::Proceed };
        if is_for_dialog && !is_shift_escape {
            return glib::Propagation::Proceed;
        }
        let keys = if key == gdk::Key::BackSpace && state.is_empty() {
            None
        } else {
            match pressed(key, state) {
                None => return glib::Propagation::Proceed,
                Some(Ok(keys)) => Some(keys),
                Some(Err(reason)) => {
                    let text = refusal(reason);
                    announce(&question, &text, gtk::AccessibleAnnouncementPriority::Medium);
                    question.set_body(&text);
                    return glib::Propagation::Stop;
                }
            }
        };
        let other = keys.as_ref().and_then(|keys| user(&known, action, keys));
        let text = other.map_or_else(
            || press.replace("{action}", &name),
            |other| gettext("“{action}” then has no shortcut").replace("{action}", &title(other)),
        );
        question.set_body(&text);
        let button = if other.is_some() { gettext("_Replace") } else { gettext("_Set") };
        question.set_response_label(SET, &button);
        question.set_response_enabled(SET, true);
        label.set_accelerator(&keys.as_ref().map_or_default(trigger));
        let spoken = keys.as_ref().map_or_else(|| gettext("None"), ToString::to_string);
        announce(&question, &hint(&spoken, None), gtk::AccessibleAnnouncementPriority::Medium);
        taken.replace(Some(keys));
        if let Some(button) = question.default_widget() {
            button.grab_focus();
        }
        glib::Propagation::Stop
    });
    question.add_controller(controller);
    let weak = Rc::downgrade(rows);
    question.connect_response(Some(SET), move |_, _| {
        if let (Some(rows), Some(keys)) = (weak.upgrade(), chosen.take()) {
            rows.change(|preferences| {
                preferences.shortcuts =
                    with(std::mem::take(&mut preferences.shortcuts), action, keys.as_ref());
            });
        }
    });
    (rows.handlers.pause_shortcuts)(true);
    let handlers = Rc::clone(&rows.handlers);
    question.connect_closed(move |_| (handlers.pause_shortcuts)(false));
    dialogs::ask(&question, parent);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Keys {
        text.parse().unwrap()
    }

    #[test]
    fn new_keys_take_them_from_the_other_action() {
        let changes = with(Changes::new(), "jump", Some(&keys("Ctrl+F")));
        assert_eq!(of(&changes, "jump"), Some(keys("Ctrl+F")));
        assert_eq!(of(&changes, "search"), None);
        // With the usual keys again, the file has nothing about this action.
        let changes = with(changes, "jump", Some(&keys("Ctrl+K")));
        assert_eq!(changes, Changes::from([("search".to_owned(), String::new())]));
        let changes = with(changes, "search", Some(&keys("Ctrl+F")));
        assert_eq!(changes, Changes::new());
        assert_eq!(of(&with(changes, "jump", None), "jump"), None);
    }
}
