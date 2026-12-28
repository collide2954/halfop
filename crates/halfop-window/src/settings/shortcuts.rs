//! The page with the shortcuts in the settings window, and the page that waits for new keys.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::accessible::Property;
use gtk::{gdk, glib};
use halfop_link::shortcuts::{ACTIONS, Keys, Refusal};

use super::{Rows, add_advanced, group};
use crate::announce::announce;
use crate::form::{Fields, Form};
use crate::shortcuts::{Changes, all, hint, of, pressed, title, trigger};
use crate::steps;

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

/// Waits for new keys on a page of their own, and sets them once the user confirms them.
fn ask(rows: &Rc<Rows>, row: &adw::ActionRow, action: &'static str) {
    let changes = rows.current.borrow().shortcuts.clone();
    let label = adw::ShortcutLabel::new("");
    label.set_accelerator(&of(&changes, action).as_ref().map_or_default(trigger));
    label.set_disabled_text(&gettext("None"));
    label.set_valign(gtk::Align::Center);
    let shown = adw::ActionRow::builder().title(title(action)).use_markup(false).build();
    shown.add_suffix(&label);
    let form = Form::new(&[Fields::new(&[shown.upcast_ref()])], &gettext("_Set"));
    let press = gettext("Press the new keys, or Backspace for none");
    form.describe(&press);
    form.button.set_sensitive(false);
    let chosen: Rc<RefCell<Option<Option<Keys>>>> = Rc::default();

    let controller = gtk::EventControllerKey::new();
    controller.set_propagation_phase(gtk::PropagationPhase::Capture);
    // The form has this controller, so it cannot hold the form.
    let (view, button) = (form.view.downgrade(), form.button.downgrade());
    let page = form.page(&gettext("Set Shortcut"));
    let (describe, taken, known) = (form.describer(), Rc::clone(&chosen), changes.clone());
    controller.connect_key_pressed(move |_, key, _, state| {
        let state = state & gtk::accelerator_get_default_mod_mask();
        // The keys that move between the buttons, press them and go back.
        let is_for_page = matches!(
            key,
            gdk::Key::Tab
                | gdk::Key::ISO_Left_Tab
                | gdk::Key::Escape
                | gdk::Key::Return
                | gdk::Key::KP_Enter
                | gdk::Key::space
        ) && (state - gdk::ModifierType::SHIFT_MASK).is_empty();
        let is_shift_escape = key == gdk::Key::Escape && !state.is_empty();
        let (Some(view), Some(button)) = (view.upgrade(), button.upgrade()) else {
            return glib::Propagation::Proceed;
        };
        if is_for_page && !is_shift_escape {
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
                    announce(&view, &text, gtk::AccessibleAnnouncementPriority::Medium);
                    describe(&text);
                    return glib::Propagation::Stop;
                }
            }
        };
        let other = keys.as_ref().and_then(|keys| user(&known, action, keys));
        describe(&other.map_or_else(
            || press.clone(),
            |other| gettext("“{action}” then has no shortcut").replace("{action}", &title(other)),
        ));
        button.set_label(&if other.is_some() { gettext("_Replace") } else { gettext("_Set") });
        button.set_sensitive(true);
        label.set_accelerator(&keys.as_ref().map_or_default(trigger));
        let spoken = keys.as_ref().map_or_else(|| gettext("None"), ToString::to_string);
        announce(&view, &hint(&spoken, None), gtk::AccessibleAnnouncementPriority::Medium);
        taken.replace(Some(keys));
        button.grab_focus();
        glib::Propagation::Stop
    });
    form.view.add_controller(controller);
    let weak = Rc::downgrade(rows);
    form.button.connect_clicked(move |button| {
        if let (Some(rows), Some(keys)) = (weak.upgrade(), chosen.take()) {
            rows.change(|preferences| {
                preferences.shortcuts =
                    with(std::mem::take(&mut preferences.shortcuts), action, keys.as_ref());
            });
        }
        steps::leave(button);
    });
    (rows.handlers.pause_shortcuts)(true);
    let handlers = Rc::clone(&rows.handlers);
    steps::go_on(row, &page, move || (handlers.pause_shortcuts)(false));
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
