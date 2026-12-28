//! The shortcuts of the window with the changes of the user, and the dialog that lists all keys.

use std::collections::{BTreeMap, BTreeSet};

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gdk;
use halfop_link::shortcuts::{self, ACTIONS, Keys, Modifier, Refusal};

use crate::dialogs;

/// The keys that the user chose for some actions.
pub type Changes = BTreeMap<String, String>;

/// The keys that an action always has too. A plus sign needs Shift on many keyboards, and some people use the numbers.
const ALWAYS: [(&str, &[&str]); 4] = [
    ("close", &["<Control>q"]),
    ("larger-text", &["<Control>equal", "<Control>KP_Add"]),
    ("smaller-text", &["<Control>KP_Subtract"]),
    ("usual-text", &["<Control>KP_0"]),
];

/// What an action does.
pub fn title(action: &str) -> String {
    match action {
        "jump" => gettext("Go to a Chat by Its Name"),
        "next-unread" => gettext("Next Chat with News"),
        "next-chat" => gettext("Next Chat"),
        "previous-chat" => gettext("Previous Chat"),
        "search" => gettext("Search Messages"),
        "members" => gettext("Show Members"),
        "mark-all-as-read" => gettext("Mark All as Read"),
        "move-chat-up" => gettext("Move Chat Up"),
        "move-chat-down" => gettext("Move Chat Down"),
        "bold" => gettext("Bold"),
        "italic" => gettext("Italic"),
        "monospace" => gettext("Monospace"),
        "larger-text" => gettext("Larger Text"),
        "smaller-text" => gettext("Smaller Text"),
        "usual-text" => gettext("Usual Text Size"),
        "wider-list" => gettext("Wider List of Chats"),
        "narrower-list" => gettext("Narrower List of Chats"),
        "settings" => gettext("Settings"),
        "shortcuts" => gettext("Keyboard Shortcuts"),
        _ => gettext("Close Window"),
    }
}

/// The keys of all actions. The background part has checked the changes.
pub fn all(changes: &Changes) -> Vec<(&'static str, Option<Keys>)> {
    shortcuts::all(changes).or_else(|_| shortcuts::all(&Changes::new())).unwrap_or_default()
}

pub fn of(changes: &Changes, action: &str) -> Option<Keys> {
    all(changes).into_iter().find(|(name, _)| *name == action)?.1
}

/// The text of a hint with the keys, if there are some.
pub fn hint(text: &str, keys: Option<&Keys>) -> String {
    keys.map_or_else(|| text.to_owned(), |keys| format!("{text} ({keys})"))
}

/// The keys as GTK writes them.
pub fn trigger(keys: &Keys) -> String {
    let modifiers = keys.modifiers.iter().map(|modifier| match modifier {
        Modifier::Ctrl => "<Control>",
        Modifier::Alt => "<Alt>",
        Modifier::Shift => "<Shift>",
        Modifier::Super => "<Super>",
    });
    let mut letters = keys.key().chars();
    let name = match (letters.next(), letters.next()) {
        (Some(letter), None) => {
            let small = letter.to_lowercase().next().unwrap_or(letter);
            name(small)
        }
        _ => None,
    };
    modifiers.collect::<String>() + name.as_deref().unwrap_or(keys.key())
}

/// The name of the key with a sign, such as `comma`.
fn name(sign: char) -> Option<String> {
    // GTK has the key only as a number, and a value can turn it into a key.
    let key = gdk::unicode_to_keyval(sign.into()).to_value().get::<gdk::Key>();
    key.ok()?.name().map(String::from)
}

/// The keys that the user presses. A key such as Ctrl alone is none yet.
pub fn pressed(key: gdk::Key, state: gdk::ModifierType) -> Option<Result<Keys, Refusal>> {
    let name = key.name()?;
    let is_modifier = ["Control", "Shift", "Alt", "Super", "Meta", "Hyper", "ISO_Level", "Caps"]
        .iter()
        .any(|start| name.starts_with(start));
    if is_modifier {
        return None;
    }
    let sign = key.to_unicode().filter(|sign| !sign.is_control() && !sign.is_whitespace());
    let mut modifiers: BTreeSet<_> = [
        (Modifier::Ctrl, gdk::ModifierType::CONTROL_MASK),
        (Modifier::Alt, gdk::ModifierType::ALT_MASK),
        (Modifier::Shift, gdk::ModifierType::SHIFT_MASK),
        (Modifier::Super, gdk::ModifierType::SUPER_MASK),
    ]
    .into_iter()
    .filter_map(|(modifier, mask)| state.contains(mask).then_some(modifier))
    .collect();
    // On many keyboards, a sign such as "?" needs Shift itself.
    if sign.is_some_and(|sign| !sign.is_alphabetic()) {
        modifiers.remove(&Modifier::Shift);
    }
    let name = match name.as_str() {
        "ISO_Left_Tab" => "Tab",
        name => name.strip_prefix("KP_").unwrap_or(name),
    };
    Some(Keys::new(modifiers, &sign.map_or_else(|| name.to_owned(), String::from)))
}

/// Gives each action its keys.
pub fn apply(app: &impl IsA<gtk::Application>, changes: &Changes) {
    for (action, keys) in all(changes) {
        let own = keys.as_ref().map(trigger);
        let always =
            ALWAYS.iter().find(|(name, _)| *name == action).map_or(&[][..], |(_, all)| all);
        let triggers: Vec<_> = own.as_deref().into_iter().chain(always.iter().copied()).collect();
        app.set_accels_for_action(&format!("win.{action}"), &triggers);
    }
}

/// Takes the keys away for as long as the user chooses new ones, which could otherwise do something.
pub fn pause(app: &impl IsA<gtk::Application>) {
    for (action, _) in ACTIONS {
        app.set_accels_for_action(&format!("win.{action}"), &[]);
    }
}

/// Lists all keys. The dialog reads those of the actions from the application.
pub fn show(window: &adw::ApplicationWindow) {
    let action = |name: &str| adw::ShortcutsItem::from_action(&title(name), &format!("win.{name}"));
    let fixed = |title: String, keys: &str| adw::ShortcutsItem::new(&title, keys);
    let dialog = adw::ShortcutsDialog::new();
    for (title, items) in [
        (
            gettext("Chats"),
            vec![
                action("jump"),
                action("next-unread"),
                action("next-chat"),
                action("previous-chat"),
                fixed(gettext("Open a Pinned Chat"), "<Alt>1...9"),
                action("search"),
                action("members"),
                action("mark-all-as-read"),
            ],
        ),
        (
            gettext("List of Chats"),
            vec![
                fixed(gettext("Peek at the Chat"), "<Alt>Return"),
                action("move-chat-up"),
                action("move-chat-down"),
                action("wider-list"),
                action("narrower-list"),
            ],
        ),
        (
            gettext("Messages"),
            vec![
                fixed(gettext("Select a Message"), "<Control>Up"),
                fixed(gettext("Select More"), "<Shift>Up <Shift>Down"),
                fixed(gettext("Copy"), "<Control>c"),
                fixed(gettext("Menu"), "<Shift>F10"),
                fixed(gettext("Back to the Message Field"), "Escape"),
            ],
        ),
        (
            gettext("Message Field"),
            vec![
                fixed(gettext("New Line"), "<Shift>Return"),
                fixed(gettext("Complete a Name"), "Tab"),
                fixed(gettext("Emoji"), "<Control>period"),
                action("bold"),
                action("italic"),
                action("monospace"),
            ],
        ),
        (
            gettext("Window"),
            vec![
                action("larger-text"),
                action("smaller-text"),
                action("usual-text"),
                action("settings"),
                action("shortcuts"),
                fixed(gettext("Main Menu"), "F10"),
                action("close"),
            ],
        ),
    ] {
        let section = adw::ShortcutsSection::new(Some(&title));
        for item in items {
            section.add(item);
        }
        dialog.add(section);
    }
    dialogs::open(&dialog, window);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gtk::test]
    #[ignore = "needs a display"]
    fn gtk_understands_all_usual_keys() {
        for (action, keys) in all(&Changes::new()) {
            let trigger = trigger(&keys.unwrap());
            assert!(gtk::accelerator_parse(&trigger).is_some(), "{action}: {trigger}");
        }
        let trigger = |text: &str| trigger(&text.parse().unwrap());
        assert_eq!(trigger("Ctrl+,"), "<Control>comma");
        assert_eq!(trigger("Ctrl+Shift+Page Up"), "<Control><Shift>Page_Up");
        assert_eq!(trigger("Alt+Ä"), "<Alt>adiaeresis");
    }

    #[test]
    fn pressed_keys_have_the_names_that_the_file_has() {
        use gdk::ModifierType as Mask;
        let text = |key, state| pressed(key, state).map(|keys| keys.map(|keys| keys.to_string()));
        let control = Mask::CONTROL_MASK;
        assert_eq!(text(gdk::Key::k, control), Some(Ok("Ctrl+K".to_owned())));
        // Shift is a part of the sign, and the lock of the keyboard does not matter.
        let shifted = control | Mask::SHIFT_MASK | Mask::LOCK_MASK;
        assert_eq!(text(gdk::Key::question, shifted), Some(Ok("Ctrl+?".to_owned())));
        assert_eq!(text(gdk::Key::K, shifted), Some(Ok("Ctrl+Shift+K".to_owned())));
        assert_eq!(text(gdk::Key::ISO_Left_Tab, shifted), Some(Ok("Ctrl+Shift+Tab".to_owned())));
        assert_eq!(text(gdk::Key::KP_Up, Mask::ALT_MASK), Some(Ok("Alt+Up".to_owned())));
        assert_eq!(text(gdk::Key::space, control), Some(Ok("Ctrl+Space".to_owned())));
        assert_eq!(text(gdk::Key::Control_L, Mask::empty()), None);
        assert_eq!(text(gdk::Key::c, control), Some(Err(Refusal::Fixed)));
        assert_eq!(text(gdk::Key::AudioPlay, control), Some(Err(Refusal::Unknown)));
    }

    #[test]
    fn a_hint_names_the_keys_of_the_user() {
        let changes = Changes::from([("search".to_owned(), "Ctrl+J".to_owned())]);
        assert_eq!(hint("Search", of(&changes, "search").as_ref()), "Search (Ctrl+J)");
        let none = Changes::from([("search".to_owned(), String::new())]);
        assert_eq!(hint("Search", of(&none, "search").as_ref()), "Search");
    }
}
