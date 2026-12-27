//! Reads what the user types into the search field.

use gettextrs::gettext;
use gtk::glib;
use halfop_link::{Query, Term};

/// The search finds each part of a word from this number of letters.
const FEWEST_LETTERS: usize = 3;

/// The words before a colon that filter the lines, with an example for each.
pub fn filters() -> [(&'static str, String); 10] {
    // Translators: These are examples for filters of the search. The words before the colons stay in English.
    [
        ("from:adam", gettext("Messages of a person")),
        ("in:#fedora", gettext("Messages in a chat")),
        ("on:Libera.Chat", gettext("Messages on a network")),
        ("after:2026-12-24", gettext("From this day on")),
        ("before:2026-12", gettext("Before this month")),
        ("has:link", gettext("Messages with a link")),
        ("is:mention", gettext("Messages that mention you")),
        ("is:private", gettext("Messages in private chats")),
        ("is:saved", gettext("Messages that you saved, also by their notes")),
        ("-from:adam", gettext("Without the messages of a person")),
    ]
}

/// The names of the filters. One without a value is not complete yet.
const NAMES: [&str; 7] = ["from", "in", "on", "has", "is", "before", "after"];

/// The user has to change something before a search is possible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mistake {
    /// There is nothing to look for yet.
    Empty,
    Short,
    Date(String),
}

impl Mistake {
    /// What is wrong, and what the user can do about it.
    pub fn texts(&self) -> (String, String) {
        match self {
            Self::Empty => (String::new(), String::new()),
            Self::Short => (
                gettext("Too Short"),
                gettext("A search needs three letters or a filter such as from:adam."),
            ),
            Self::Date(date) => {
                let text = gettext(
                    "{date} is not a date. Write a day as 2026-12-24, a month as 2026-12, or a year as 2026.",
                );
                (gettext("Unknown Date"), text.replace("{date}", date))
            }
        }
    }
}

/// Reads a query. Words can stand in any order, and quotation marks keep them together.
pub fn read(text: &str) -> Result<Query, Mistake> {
    let mut query = Query::default();
    for word in words(text) {
        let (is_excluded, rest) = match word.text.strip_prefix('-') {
            Some(rest) if !word.is_quoted && !rest.is_empty() => (true, rest),
            _ => (false, word.text.as_str()),
        };
        let is_name = |name: &str| NAMES.iter().any(|known| name.eq_ignore_ascii_case(known));
        if !word.is_quoted && rest.strip_suffix(':').is_some_and(is_name) {
            continue;
        }
        let filter = rest.split_once(':').filter(|(_, value)| !word.is_quoted && !value.is_empty());
        let term = match filter.map(|(name, value)| (name.to_ascii_lowercase(), value)) {
            Some((name, value)) => match (name.as_str(), value) {
                ("from", nick) => Term::Nick(nick.to_owned()),
                ("in", chat) => Term::Chat(chat.to_owned()),
                ("on", network) => Term::Network(network.to_owned()),
                ("has", "link") => Term::Link,
                ("is", "mention") => Term::Mention,
                ("is", "private") => Term::Private,
                ("is", "saved") => Term::Saved,
                ("before" | "after", date) => {
                    let time = start_of(date).ok_or_else(|| Mistake::Date(date.to_owned()))?;
                    // Everything except the lines before a day is the same as the lines from that day on.
                    if (name == "before") == is_excluded {
                        query.start = Some(query.start.map_or(time, |start| start.max(time)));
                    } else {
                        query.end = Some(query.end.map_or(time, |end| end.min(time)));
                    }
                    continue;
                }
                // Other words can have a colon too, as in "std::fs" or in a link.
                _ => Term::Text(rest.to_owned()),
            },
            None => Term::Text(rest.to_owned()),
        };
        if is_excluded { &mut query.excluded } else { &mut query.wanted }.push(term);
    }
    let is_long = |term: &Term| match term {
        Term::Text(text) => text.chars().count() >= FEWEST_LETTERS,
        _ => true,
    };
    let has_time = query.start.is_some() || query.end.is_some();
    if has_time || query.wanted.iter().any(is_long) {
        Ok(query)
    } else if query.wanted.is_empty() {
        Err(Mistake::Empty)
    } else {
        Err(Mistake::Short)
    }
}

/// The names that fit to the filter that the user types at the end, such as `from:ad`, each with the whole text.
///
/// The best names are first in `people` and `chats`.
pub fn complete(
    text: &str,
    people: &[String],
    chats: &[String],
    most: usize,
) -> Vec<(String, String)> {
    let start = text.rfind(char::is_whitespace).map_or(0, |space| space + 1);
    let Some((name, typed)) = text[start..].split_once(':') else { return Vec::new() };
    let names = match name.trim_start_matches('-').to_ascii_lowercase().as_str() {
        "from" => people,
        "in" => chats,
        _ => return Vec::new(),
    };
    let typed_small = typed.to_lowercase();
    let bare = |name: &str| name.trim_start_matches(['#', '&', '+', '!']).to_lowercase();
    let fits = |other: &&String| {
        let is_start =
            other.to_lowercase().starts_with(&typed_small) || bare(other).starts_with(&typed_small);
        is_start && !other.eq_ignore_ascii_case(typed)
    };
    let whole = |other: &String| (other.clone(), format!("{}{name}:{other} ", &text[..start]));
    names.iter().filter(fits).take(most).map(whole).collect()
}

/// The texts that the window marks in each hit.
pub fn marks(query: &Query) -> Vec<String> {
    let texts = query.wanted.iter().filter_map(|term| match term {
        Term::Text(text) => Some(text.clone()),
        _ => None,
    });
    texts.collect()
}

struct Word {
    text: String,
    /// The word starts with a quotation mark, so it is a text and no filter.
    is_quoted: bool,
}

/// Splits a text at its spaces, but not between quotation marks.
fn words(text: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut word: Option<Word> = None;
    let mut is_inside = false;
    for letter in text.chars() {
        match letter {
            '"' => {
                is_inside = !is_inside;
                word.get_or_insert(Word { text: String::new(), is_quoted: true });
            }
            _ if letter.is_whitespace() && !is_inside => words.extend(word.take()),
            _ => {
                word.get_or_insert(Word { text: String::new(), is_quoted: false })
                    .text
                    .push(letter);
            }
        }
    }
    words.extend(word);
    words.retain(|word| !word.text.trim().is_empty());
    words
}

/// The start of a day, a month or a year in the time zone of the user, in milliseconds since 1970.
fn start_of(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let year = parts.next().filter(|year| year.len() == 4)?.parse().ok()?;
    let mut part = || match parts.next() {
        None => Some(1),
        Some(part) if part.len() <= 2 => part.parse::<i32>().ok(),
        Some(_) => None,
    };
    let (month, day) = (part()?, part()?);
    if parts.next().is_some() {
        return None;
    }
    let time = glib::DateTime::from_local(year, month, day, 0, 0, 0.0).ok()?;
    Some(time.to_unix() * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Term {
        Term::Text(text.to_owned())
    }

    fn time(year: i32, month: i32, day: i32) -> i64 {
        glib::DateTime::from_local(year, month, day, 0, 0, 0.0).unwrap().to_unix() * 1000
    }

    #[test]
    fn words_and_filters_come_in_any_order() {
        for (typed, wanted) in [
            ("mesa", vec![text("mesa")]),
            ("  mesa   update ", vec![text("mesa"), text("update")]),
            ("\"mesa update\"", vec![text("mesa update")]),
            (
                "from:adam mesa IN:#fedora",
                vec![Term::Nick("adam".to_owned()), text("mesa"), Term::Chat("#fedora".to_owned())],
            ),
            ("on:\"My Network\"", vec![Term::Network("My Network".to_owned())]),
            ("has:link is:mention is:private", vec![Term::Link, Term::Mention, Term::Private]),
            ("is:saved mesa", vec![Term::Saved, text("mesa")]),
            ("std::fs https://a.test/b", vec![text("std::fs"), text("https://a.test/b")]),
            ("\"from:adam\"", vec![text("from:adam")]),
            ("from: adam", vec![text("adam")]),
            ("\"never ends", vec![text("never ends")]),
        ] {
            assert_eq!(read(typed).unwrap().wanted, wanted, "{typed}");
        }
    }

    #[test]
    fn a_minus_sign_excludes() {
        let query = read("mesa -from:adam -update -\"").unwrap();
        assert_eq!(query.wanted, [text("mesa"), text("-")]);
        assert_eq!(query.excluded, [Term::Nick("adam".to_owned()), text("update")]);
        assert_eq!(read("-update"), Err(Mistake::Empty));
        assert_eq!(read("\"-Wall\" gcc").unwrap().wanted, [text("-Wall"), text("gcc")]);
    }

    #[test]
    fn a_date_can_be_a_day_a_month_or_a_year() {
        let limits = |typed: &str| read(typed).map(|query| (query.start, query.end));
        for (typed, start, end) in [
            ("after:2026-12-24", Some(time(2026, 12, 24)), None),
            ("before:2026-12", None, Some(time(2026, 12, 1))),
            ("after:2025 before:2026-1-5", Some(time(2025, 1, 1)), Some(time(2026, 1, 5))),
            ("-before:2026", Some(time(2026, 1, 1)), None),
            ("after:2025 after:2026", Some(time(2026, 1, 1)), None),
        ] {
            assert_eq!(limits(typed), Ok((start, end)), "{typed}");
        }
        for date in ["24.12.2026", "2026-13", "2026-02-30", "26-12", "2026-12-24-1", "soon"] {
            assert_eq!(limits(&format!("before:{date}")), Err(Mistake::Date(date.to_owned())));
        }
    }

    #[test]
    fn a_search_needs_three_letters_or_a_filter() {
        assert_eq!(read(""), Err(Mistake::Empty));
        assert_eq!(read(" \"\" "), Err(Mistake::Empty));
        assert_eq!(read("-from:"), Err(Mistake::Empty), "the name comes next");
        assert_eq!(read("ok"), Err(Mistake::Short));
        assert!(read("ok from:adam").is_ok());
        assert!(read("ok great").is_ok());
        assert_eq!(marks(&read("ok -no from:adam").unwrap()), ["ok"]);
    }

    #[test]
    fn a_name_completes_after_its_filter() {
        let people = ["adam".to_owned(), "Adele".to_owned(), "ben".to_owned()];
        let chats = ["#fedora".to_owned(), "#rust".to_owned()];
        let complete = |text: &str| complete(text, &people, &chats, 5);
        let names =
            |text: &str| complete(text).into_iter().map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names("mesa from:ad"), ["adam", "Adele"]);
        assert_eq!(names("from:"), ["adam", "Adele", "ben"]);
        assert_eq!(names("in:fed"), ["#fedora"]);
        assert_eq!(names("in:#r"), ["#rust"]);
        assert_eq!(names("from:ben"), [""; 0], "the name is complete");
        assert_eq!(names("from:ad "), [""; 0], "the user goes on");
        assert_eq!(names("ad"), [""; 0]);
        assert_eq!(complete("mesa -from:be")[0].1, "mesa -from:ben ");
    }
}
