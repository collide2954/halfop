//! The shortcuts that the user can change. The settings file writes them as people do, such as `Ctrl+K`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

/// The names of the actions, and their usual keys.
pub const ACTIONS: [(&str, &str); 20] = [
    ("jump", "Ctrl+K"),
    ("next-unread", "Alt+A"),
    ("next-chat", "Alt+Down"),
    ("previous-chat", "Alt+Up"),
    ("search", "Ctrl+F"),
    ("members", "F9"),
    ("mark-all-as-read", "Shift+Escape"),
    ("move-chat-up", "Alt+Shift+Up"),
    ("move-chat-down", "Alt+Shift+Down"),
    ("bold", "Ctrl+B"),
    ("italic", "Ctrl+I"),
    ("monospace", "Ctrl+E"),
    ("larger-text", "Ctrl++"),
    ("smaller-text", "Ctrl+-"),
    ("usual-text", "Ctrl+0"),
    ("wider-list", "Alt+Shift+Right"),
    ("narrower-list", "Alt+Shift+Left"),
    ("settings", "Ctrl+,"),
    ("shortcuts", "Ctrl+?"),
    ("close", "Ctrl+W"),
];

/// These keys always do the same, mostly in the message field. The pinned chats have `Alt` and a number.
const FIXED: [&str; 14] = [
    "Ctrl+A",
    "Ctrl+C",
    "Ctrl+V",
    "Ctrl+X",
    "Ctrl+Z",
    "Ctrl+Shift+Z",
    "Ctrl+.",
    "Ctrl+Q",
    "Alt+F4",
    "F10",
    "Shift+F10",
    "Ctrl+Up",
    "Ctrl+Down",
    "Alt+Enter",
];

/// The keys without a letter, and their names in GTK.
const NAMED: [(&str, &str); 15] = [
    ("Up", "Up"),
    ("Down", "Down"),
    ("Left", "Left"),
    ("Right", "Right"),
    ("Page Up", "Page_Up"),
    ("Page Down", "Page_Down"),
    ("Home", "Home"),
    ("End", "End"),
    ("Enter", "Return"),
    ("Escape", "Escape"),
    ("Tab", "Tab"),
    ("Space", "space"),
    ("Backspace", "BackSpace"),
    ("Delete", "Delete"),
    ("Insert", "Insert"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Modifier {
    Ctrl,
    Alt,
    Shift,
    Super,
}

impl Modifier {
    pub const ALL: [Self; 4] = [Self::Ctrl, Self::Alt, Self::Shift, Self::Super];

    const fn name(self) -> &'static str {
        match self {
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
            Self::Shift => "Shift",
            Self::Super => "Super",
        }
    }
}

/// Keys that are pressed together.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Keys {
    pub modifiers: BTreeSet<Modifier>,
    /// A letter or sign, or the name of another key.
    key: String,
}

/// Why keys cannot be a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No keyboard has such a key.
    Unknown,
    /// The keys type a text or move the cursor.
    Types,
    /// The keys always do something else.
    Fixed,
}

impl Keys {
    /// The key has the name that GTK gives it, or is a letter or sign.
    pub fn new(modifiers: BTreeSet<Modifier>, key: &str) -> Result<Self, Refusal> {
        let named = NAMED.iter().find(|(name, of_gtk)| {
            name.eq_ignore_ascii_case(key) || of_gtk.eq_ignore_ascii_case(key)
        });
        let mut letters = key.chars();
        let is_function = is_function_key(key);
        let key = match (named, letters.next(), letters.next()) {
            (Some((name, _)), ..) => (*name).to_owned(),
            _ if is_function => key.to_uppercase(),
            (None, Some(letter), None) if !letter.is_control() && !letter.is_whitespace() => {
                letter.to_uppercase().collect()
            }
            _ => return Err(Refusal::Unknown),
        };
        let keys = Self { modifiers, key };
        let is_with = |modifier| keys.modifiers.contains(&modifier);
        let is_free = is_function
            || (keys.key == "Escape" && is_with(Modifier::Shift))
            || [Modifier::Ctrl, Modifier::Alt, Modifier::Super].into_iter().any(is_with);
        if !is_free {
            return Err(Refusal::Types);
        }
        let text = keys.to_string();
        let number = text.strip_prefix("Alt+").and_then(|key| key.parse::<u8>().ok());
        if FIXED.contains(&text.as_str()) || number.is_some_and(|number| number > 0) {
            return Err(Refusal::Fixed);
        }
        Ok(keys)
    }

    /// The name of the key in GTK. A letter or sign stands for itself.
    pub fn key(&self) -> &str {
        NAMED.iter().find(|(name, _)| *name == self.key).map_or(&self.key, |(_, of_gtk)| of_gtk)
    }
}

fn is_function_key(key: &str) -> bool {
    let number = key.strip_prefix(['F', 'f']).filter(|number| !number.starts_with(['0', '+']));
    number.and_then(|number| number.parse::<u8>().ok()).is_some_and(|number| number <= 35)
}

impl Display for Keys {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for modifier in &self.modifiers {
            write!(f, "{}+", modifier.name())?;
        }
        f.write_str(&self.key)
    }
}

impl FromStr for Keys {
    type Err = Refusal;

    fn from_str(text: &str) -> Result<Self, Refusal> {
        // The last plus sign can be the key itself.
        let end = text.len() - usize::from(text.ends_with('+'));
        let start = text[..end].rfind('+').map_or(0, |place| place + 1);
        let modifiers = text[..start]
            .split_terminator('+')
            .map(|name| {
                let is_this =
                    |modifier: &Modifier| modifier.name().eq_ignore_ascii_case(name.trim());
                Modifier::ALL.into_iter().find(is_this).ok_or(Refusal::Unknown)
            })
            .collect::<Result<_, _>>()?;
        Self::new(modifiers, text[start..].trim())
    }
}

/// A mistake in the shortcuts of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrong {
    pub action: String,
    pub text: String,
}

/// The keys of all actions, with the changes of the user. An empty text takes the shortcut away.
///
/// The keys that the user chose win over the usual keys of another action, because a later Halfop can bring actions
/// with keys that the user already needs.
pub fn all(changes: &BTreeMap<String, String>) -> Result<Vec<(&'static str, Option<Keys>)>, Wrong> {
    let wrong = |action: &str, text: String| Wrong { action: action.to_owned(), text };
    let mut chosen: Vec<(&str, Keys)> = Vec::new();
    for (action, text) in changes {
        if !ACTIONS.iter().any(|(name, _)| name == action) {
            return Err(wrong(action, format!("Halfop has no shortcut “{action}”")));
        }
        if text.trim().is_empty() {
            continue;
        }
        let keys = text.parse::<Keys>().map_err(|refusal| {
            wrong(
                action,
                match refusal {
                    Refusal::Unknown => format!("No keyboard has the keys “{text}”"),
                    Refusal::Types => format!("“{text}” needs Ctrl, Alt or Super"),
                    Refusal::Fixed => format!("“{text}” always does something else"),
                },
            )
        })?;
        if let Some((other, _)) = chosen.iter().find(|(_, taken)| *taken == keys) {
            return Err(wrong(action, format!("“{keys}” is also the shortcut of “{other}”")));
        }
        chosen.push((action, keys));
    }
    let keys = |action: &str, usual: &str| {
        if changes.contains_key(action) {
            return chosen.iter().find(|(name, _)| *name == action).map(|(_, keys)| keys.clone());
        }
        let usual = usual.parse().ok()?;
        (!chosen.iter().any(|(_, taken)| *taken == usual)).then_some(usual)
    };
    Ok(ACTIONS.iter().map(|(action, usual)| (*action, keys(action, usual))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys_of(changes: &[(&str, &str)], action: &str) -> Option<String> {
        let changes = changes.iter().map(|(name, keys)| ((*name).to_owned(), (*keys).to_owned()));
        let all = all(&changes.collect()).unwrap();
        all.into_iter().find(|(name, _)| *name == action).unwrap().1.map(|keys| keys.to_string())
    }

    fn mistake(changes: &[(&str, &str)]) -> String {
        let changes = changes.iter().map(|(name, keys)| ((*name).to_owned(), (*keys).to_owned()));
        all(&changes.collect()).unwrap_err().text
    }

    #[test]
    fn the_usual_keys_are_possible_and_differ() {
        let all = all(&BTreeMap::new()).unwrap();
        let mut keys: Vec<_> = all.into_iter().map(|(_, keys)| keys.unwrap().to_string()).collect();
        let usual: Vec<_> = ACTIONS.iter().map(|(_, usual)| (*usual).to_owned()).collect();
        assert_eq!(keys, usual);
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), ACTIONS.len());
    }

    #[test]
    fn keys_can_be_written_in_several_ways() {
        for (text, shown, of_gtk) in [
            ("ctrl+k", "Ctrl+K", "K"),
            ("Shift + Ctrl + page up", "Ctrl+Shift+Page Up", "Page_Up"),
            ("Ctrl++", "Ctrl++", "+"),
            ("Ctrl+return", "Ctrl+Enter", "Return"),
            ("Alt+0", "Alt+0", "0"),
            ("f12", "F12", "F12"),
            ("Alt+ä", "Alt+Ä", "Ä"),
            ("Super+space", "Super+Space", "space"),
        ] {
            let keys: Keys = text.parse().unwrap();
            assert_eq!((keys.to_string().as_str(), keys.key()), (shown, of_gtk));
        }
        for (text, refusal) in [
            ("", Refusal::Unknown),
            ("+", Refusal::Types),
            ("Ctrl+", Refusal::Unknown),
            ("Hyper+K", Refusal::Unknown),
            ("Ctrl+F0", Refusal::Unknown),
            ("Ctrl+F36", Refusal::Unknown),
            ("k", Refusal::Types),
            ("Shift+K", Refusal::Types),
            ("Escape", Refusal::Types),
            ("Ctrl+c", Refusal::Fixed),
            ("alt+return", Refusal::Fixed),
            ("Alt+9", Refusal::Fixed),
        ] {
            assert_eq!(text.parse::<Keys>(), Err(refusal), "{text}");
        }
    }

    #[test]
    fn the_keys_of_the_user_win() {
        assert_eq!(keys_of(&[("jump", "Ctrl+J")], "jump").as_deref(), Some("Ctrl+J"));
        assert_eq!(keys_of(&[("jump", "")], "jump"), None);
        let taken = [("jump", "Ctrl+F")];
        assert_eq!(keys_of(&taken, "jump").as_deref(), Some("Ctrl+F"));
        assert_eq!(keys_of(&taken, "search"), None, "the usual keys have another use now");
        let swapped = [("jump", "Ctrl+F"), ("search", "Ctrl+K")];
        assert_eq!(keys_of(&swapped, "search").as_deref(), Some("Ctrl+K"));
    }

    #[test]
    fn a_mistake_says_what_is_wrong() {
        let twice = [("jump", "Ctrl+J"), ("search", "ctrl+j")];
        assert_eq!(mistake(&twice), "“Ctrl+J” is also the shortcut of “jump”");
        assert_eq!(mistake(&[("fly", "Ctrl+J")]), "Halfop has no shortcut “fly”");
        assert_eq!(mistake(&[("jump", "J")]), "“J” needs Ctrl, Alt or Super");
        assert_eq!(mistake(&[("jump", "Ctrl+V")]), "“Ctrl+V” always does something else");
        assert_eq!(mistake(&[("jump", "Ctrl+Nose")]), "No keyboard has the keys “Ctrl+Nose”");
    }
}
