//! Finds emoji by the names that GTK brings for its own list of them.

use std::sync::LazyLock;

use gtk::{gio, glib};

/// The English names. GTK has them in its library, for the list that `Ctrl+.` opens.
const NAMES: &str = "/org/gtk/libgtk/emoji/en.data";
/// The letters, the name in English and in another language, the words for a search in both, and the group.
type Entry = (Vec<u32>, String, String, Vec<String>, Vec<String>, u32);
/// GTK puts the color of a skin in the place of this one.
const SKIN: u32 = 0x1f3fb;

/// Short names that people know from other chats, if the names of GTK would show another emoji first.
const KNOWN: [(&str, &str); 24] = [
    ("clap", "clapping hands"),
    ("cry", "crying face"),
    ("facepalm", "person facepalming"),
    ("grin", "beaming face with smiling eyes"),
    ("heart", "red heart"),
    ("hug", "smiling face with open hands"),
    ("joy", "face with tears of joy"),
    ("laughing", "grinning squinting face"),
    ("muscle", "flexed biceps"),
    ("neutral", "neutral face"),
    ("ok", "OK hand"),
    ("ok_hand", "OK hand"),
    ("poop", "pile of poo"),
    ("pray", "folded hands"),
    ("sad", "frowning face"),
    ("shrug", "person shrugging"),
    ("smile", "grinning face with smiling eyes"),
    ("smiley", "grinning face with big eyes"),
    ("sob", "loudly crying face"),
    ("thinking", "thinking face"),
    ("thumbsdown", "thumbs down"),
    ("thumbsup", "thumbs up"),
    ("wave", "waving hand"),
    ("wink", "winking face"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Emoji {
    pub letters: String,
    pub name: String,
    words: Vec<String>,
}

/// All emoji in the order of the list of GTK. It is empty if a new GTK has them in another form.
static ALL: LazyLock<Vec<Emoji>> = LazyLock::new(|| {
    let data = gio::resources_lookup_data(NAMES, gio::ResourceLookupFlags::NONE).ok();
    let entries =
        data.and_then(|data| glib::Variant::from_bytes::<Vec<Entry>>(&data).get::<Vec<Entry>>());
    let read = |(letters, name, _, words, ..): Entry| Emoji {
        letters: letters
            .into_iter()
            .filter(|letter| ![0, SKIN].contains(letter))
            .filter_map(char::from_u32)
            .collect(),
        name,
        words,
    };
    entries.unwrap_or_default().into_iter().map(read).collect()
});

/// The emoji for a name without its colons, such as `smile` or `thumbs_up`, with the best first.
pub fn find(typed: &str) -> Vec<&'static Emoji> {
    let typed = typed.to_lowercase();
    let known: Vec<_> = KNOWN.iter().filter(|(short, _)| short.starts_with(&typed)).collect();
    let same = known.iter().find(|(short, _)| *short == typed).map(|(_, name)| *name);
    let typed = typed.replace(['_', '-'], " ");
    let mut found: Vec<_> =
        ALL.iter().filter_map(|emoji| Some((emoji.rank(&typed, same, &known)?, emoji))).collect();
    // The order of GTK stays between emoji that fit equally well.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, emoji)| emoji).collect()
}

impl Emoji {
    /// How well the emoji fits, with the best at 0.
    fn rank(&self, typed: &str, same: Option<&str>, known: &[&(&str, &str)]) -> Option<usize> {
        let name = self.name.to_lowercase();
        let has = |fits: fn(&str, &str) -> bool| {
            let mut words = name.split([' ', ':', '-']);
            words.any(|word| fits(word, typed))
        };
        let is_same = |word: &str, typed: &str| word == typed;
        let starts = |word: &str, typed: &str| word.starts_with(typed);
        let ranks = [
            same == Some(&*self.name),
            name == typed,
            known.iter().any(|(_, name)| *name == self.name),
            has(is_same),
            self.words.iter().any(|word| word == typed),
            name.starts_with(typed) || has(starts),
            self.words.iter().any(|word| word.starts_with(typed)),
        ];
        ranks.iter().position(|fits| *fits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn first(typed: &str) -> &'static str {
        find(typed).first().map_or("", |emoji| &emoji.letters)
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn names_from_other_chats_find_the_same_emoji() {
        for (typed, emoji) in [
            ("smile", "\u{1f604}"),
            ("joy", "\u{1f602}"),
            ("heart", "\u{2764}\u{fe0f}"),
            ("thumbsup", "\u{1f44d}"),
            ("+1", "\u{1f44d}"),
            ("thumbs_down", "\u{1f44e}"),
            ("tada", "\u{1f389}"),
            ("fire", "\u{1f525}"),
            ("Rocket", "\u{1f680}"),
            ("wave", "\u{1f44b}"),
        ] {
            assert_eq!(first(typed), emoji, "{typed}");
        }
        assert_eq!(find("no such name"), [] as [&Emoji; 0]);
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn each_known_name_is_one_of_gtk() {
        for (short, name) in KNOWN {
            assert!(ALL.iter().any(|emoji| emoji.name == name), "{short} is no {name}");
            assert_eq!(find(short)[0].name, name, "{short}");
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_part_of_a_name_finds_several_emoji() {
        let names: Vec<_> = find("smi").iter().map(|emoji| &*emoji.name).collect();
        assert!(names.len() > 5, "{names:?}");
        assert!(names.contains(&"grinning face with smiling eyes"));
    }
}
