//! Finds lines in the history.

use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use halfop_link::{Hit, Line, Query, Term};
use jiff::civil::Date;
use jiff::tz::Offset;
use jiff::{Timestamp, ToSpan as _};
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension as _, Result, params};

use super::{LINE, SHOWN, Store, case_mapping, read_line};
use crate::notifications::plain;

/// A window never shows more hits at once.
const MOST_HITS: usize = 200;
/// The time after which a search shows what it has. The next one continues there.
const PATIENCE: Duration = Duration::from_millis(150);
/// A long text needs only some of its parts for the index, because each hit is compared with the whole text. The index
/// reads the lines of all parts, so more of them take longer than the comparison of some lines that do not fit.
const MOST_PARTS: usize = 3;
/// The search names at most so many chats or months to the index. More of them are compared line by line.
const MOST_KEYS: usize = 240;

/// The hits of a search, with the newest line first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub hits: Vec<Hit>,
    /// Older lines can fit too, and the search continues before this ID.
    pub next: Option<i64>,
}

/// Adds the functions that build the index.
pub fn add_functions(database: &Connection) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    database.create_scalar_function("search_text", 1, flags, |context| {
        Ok(fold(context.get_raw(0).as_str()?))
    })?;
    database.create_scalar_function("search_link", 1, flags, |context| {
        Ok(has_link(context.get_raw(0).as_str()?))
    })?;
    // The numbers are those of `Store::fold_again`.
    database.create_scalar_function("fold_name", 2, flags, |context| {
        let case_mapping = case_mapping(context.get(0)?);
        Ok(context.get_raw(1).as_str_or_null()?.map(|name| case_mapping.fold(name)))
    })?;
    database.create_scalar_function("search_key", 2, flags, |context| {
        let kind = context.get_raw(0).as_str()?;
        let value = context.get_raw(1);
        Ok(match value.as_i64() {
            Ok(number) => key(kind, &number.to_string()),
            Err(_) => key(kind, value.as_str()?),
        })
    })
}

/// The visible letters of a text, all of them small.
fn fold(text: &str) -> String {
    // This is not the same as `str::to_lowercase`, which looks at the letters around a sigma.
    plain(text).chars().flat_map(char::to_lowercase).collect()
}

fn has_link(text: &str) -> bool {
    let text = fold(text);
    text.contains("https://") || text.contains("http://")
}

/// Three letters for a fact about a line. They are private in Unicode, so they are in almost no text.
fn key(kind: &str, value: &str) -> String {
    const FIRST: u32 = 0xe000;
    const COUNT: u64 = 6400;
    let value = value.chars().flat_map(char::to_lowercase).collect::<String>();
    // FNV-1a, which gives the same number on each computer and in each version.
    let bytes = kind.bytes().chain(*b":").chain(value.bytes());
    let mut number = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |number, byte| {
        (number ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    });
    let mut letters = String::new();
    for _ in 0..3 {
        let place = u32::try_from(number % COUNT).unwrap_or_default();
        letters.extend(char::from_u32(FIRST + place));
        number /= COUNT;
    }
    letters
}

/// A chat whose lines can fit.
struct Place {
    network: String,
    name: String,
    /// The last line that the user has read. In a closed chat, nothing is new.
    seen: i64,
}

/// A query in the form in which each line is compared with it.
struct Filter {
    texts: Vec<String>,
    excluded_texts: Vec<String>,
    /// The nicks in small letters. Without one, each nick fits.
    nicks: Vec<String>,
    excluded_nicks: Vec<String>,
    /// The condition for each line in the database.
    rule: &'static str,
    chats: HashMap<i64, Place>,
    has_all_chats: bool,
    /// Whether a line has to have a link or a mention, or must not have it.
    link: Option<bool>,
    mention: Option<bool>,
    saved: Option<bool>,
    unread: Option<bool>,
    has_neighbors: bool,
    start: i64,
    end: i64,
}

impl Filter {
    fn new(database: &Connection, query: &Query, rule: &'static str) -> Result<Self> {
        let texts = |terms: &[Term]| {
            let texts = terms.iter().filter_map(|term| match term {
                Term::Text(text) => Some(fold(text)).filter(|text| !text.is_empty()),
                _ => None,
            });
            texts.collect::<Vec<_>>()
        };
        let nicks = |terms: &[Term]| {
            let nicks = terms.iter().filter_map(|term| match term {
                Term::Nick(nick) => Some(fold(nick)),
                _ => None,
            });
            nicks.collect::<Vec<_>>()
        };
        let state = |term: Term| {
            let is_wanted = query.wanted.contains(&term);
            (is_wanted || query.excluded.contains(&term)).then_some(is_wanted)
        };
        let mut chats = HashMap::new();
        let mut has_all_chats = true;
        let mut statement = database.prepare_cached(
            "SELECT chat.id, network.name, chat.name, is_channel, is_open, seen FROM chat
             JOIN network ON network.id = chat.network",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let (network, name): (String, String) = (row.get(1)?, row.get(2)?);
            if fits_chat(query, &network, &name, row.get(3)?) {
                let seen = if row.get(4)? { row.get(5)? } else { i64::MAX };
                chats.insert(row.get(0)?, Place { network, name, seen });
            } else {
                has_all_chats = false;
            }
        }
        Ok(Self {
            texts: texts(&query.wanted),
            excluded_texts: texts(&query.excluded),
            nicks: nicks(&query.wanted),
            excluded_nicks: nicks(&query.excluded),
            rule,
            chats,
            has_all_chats,
            link: state(Term::Link),
            mention: state(Term::Mention),
            saved: state(Term::Saved),
            unread: state(Term::Unread),
            has_neighbors: query.has_neighbors,
            start: query.start.unwrap_or(i64::MIN),
            end: query.end.unwrap_or(i64::MAX),
        })
    }

    /// The question for the index. It finds each line that fits, and some others.
    fn question(&self) -> Option<String> {
        let mut parts = BTreeSet::new();
        for text in &self.texts {
            let letters: Vec<char> = text.chars().collect();
            let all = letters.windows(3).map(|part| part.iter().collect::<String>());
            let step = letters.len().div_ceil(MOST_PARTS).max(1);
            parts.extend(all.step_by(step).map(|part| quote(&part)));
        }
        let mut parts = Vec::from_iter(parts);
        let any = |kind: &str, values: Vec<String>| {
            let keys: Vec<_> = values.iter().map(|value| quote(&key(kind, value))).collect();
            format!("({})", keys.join(" OR "))
        };
        if !self.nicks.is_empty() {
            parts.push(any("nick", self.nicks.clone()));
        }
        if !self.has_all_chats && self.chats.len() <= MOST_KEYS {
            parts.push(any("chat", self.chats.keys().map(i64::to_string).collect()));
        }
        for (name, state) in [("link", self.link), ("mention", self.mention)] {
            if state == Some(true) {
                parts.push(any("has", vec![name.to_owned()]));
            }
        }
        (!parts.is_empty()).then(|| parts.join(" AND "))
    }

    /// The first and the last ID of the lines in this time, with other lines between them. Most lines are in the order
    /// of their time, so these IDs leave out most of the history. A time without a start or an end needs only one.
    fn ids(&self, database: &Connection) -> Result<(i64, i64)> {
        let (mut first, mut last) = (i64::MIN, i64::MAX);
        if self.start == i64::MIN && self.end == i64::MAX {
            return Ok((first, last));
        }
        let mut oldest = database.prepare_cached("SELECT min(time) FROM line WHERE chat = ?1")?;
        let mut start = i64::MAX;
        for chat in self.chats.keys() {
            start = start.min(oldest.query_row([chat], |row| row.get(0)).unwrap_or(i64::MAX));
        }
        let Some(months) = months(start.max(self.start), self.end) else {
            return Ok((first, last));
        };
        let mut ends = Vec::new();
        if self.start != i64::MIN {
            first = i64::MAX;
            ends.push(("ASC", &mut first));
        }
        if self.end != i64::MAX {
            last = i64::MIN;
            ends.push(("DESC", &mut last));
        }
        for month in months {
            for (order, end) in &mut ends {
                let id: Option<i64> = database
                    .prepare_cached(&format!(
                        "SELECT rowid FROM search WHERE search MATCH ?1 ORDER BY rowid {order} LIMIT 1"
                    ))?
                    .query_row([quote(&key("month", &month))], |row| row.get(0))
                    .optional()?;
                if let Some(id) = id {
                    **end = if *order == "ASC" { id.min(**end) } else { id.max(**end) };
                }
            }
        }
        Ok((first, last))
    }

    fn fits(&self, chat: i64, line: &Line) -> bool {
        let is_in_time = (self.start..self.end).contains(&line.time);
        let Some(place) = self.chats.get(&chat).filter(|_| is_in_time) else { return false };
        let is_unread = line.id > place.seen && !line.is_own && line.kind.is_text();
        let (text, nick) = (fold(&line.text), fold(&line.nick));
        let note = line.note.as_deref().map_or_default(fold);
        let has = |part: &String| text.contains(part) || note.contains(part);
        self.texts.iter().all(has)
            && !self.excluded_texts.iter().any(has)
            && (self.nicks.is_empty() || self.nicks.contains(&nick))
            && !self.excluded_nicks.contains(&nick)
            && self.link.is_none_or(|state| state == has_link(&line.text))
            && self.mention.is_none_or(|state| state == line.is_mention)
            && self.saved.is_none_or(|state| state == line.note.is_some())
            && self.unread.is_none_or(|state| state == is_unread)
    }
}

/// A text inside the question for the index.
fn quote(text: &str) -> String {
    format!("\"{}\"", text.replace('"', "\"\""))
}

fn fits_chat(query: &Query, network: &str, chat: &str, is_channel: bool) -> bool {
    if query.place.as_ref().is_some_and(|(net, name)| net != network || name != chat) {
        return false;
    }
    let (network, chat) = (fold(network), fold(chat));
    let fits = |term: &Term| match term {
        Term::Network(name) => fold(name) == network,
        Term::Chat(name) => {
            let name = fold(name);
            name == chat || is_channel && chat.trim_start_matches(['#', '&', '+', '!']) == name
        }
        Term::Private => !is_channel,
        _ => false,
    };
    let fits_kind = |is_kind: fn(&Term) -> bool| {
        let mut terms = query.wanted.iter().filter(|term| is_kind(term)).peekable();
        terms.peek().is_none() || terms.any(fits)
    };
    fits_kind(|term| matches!(term, Term::Network(_)))
        && fits_kind(|term| matches!(term, Term::Chat(_)))
        && fits_kind(|term| matches!(term, Term::Private))
        && !query.excluded.iter().any(fits)
}

fn date(time: i64) -> Option<Date> {
    Some(Offset::UTC.to_datetime(Timestamp::from_millisecond(time).ok()?).date())
}

/// The names of the months from one time to another, which can be later than now. Too many of them give nothing.
fn months(start: i64, end: i64) -> Option<Vec<String>> {
    let now = Offset::UTC.to_datetime(Timestamp::now()).date();
    let last = date(end).or_else(|| now.checked_add(1.month()).ok())?;
    let mut month = date(start)?.first_of_month();
    let mut names = Vec::new();
    while month <= last {
        names.push(month.strftime("%Y-%m").to_string());
        month = month.checked_add(1.month()).ok()?;
    }
    (names.len() <= MOST_KEYS).then_some(names)
}

impl Store {
    /// Finds the newest lines that fit, or those before the line with this ID.
    pub fn search(&self, query: &Query, before: Option<i64>, limit: u32) -> Result<Found> {
        self.find(query, before, limit, SHOWN)
    }

    /// Finds the messages of ignored people too.
    pub fn search_all(&self, query: &Query, before: Option<i64>, limit: u32) -> Result<Found> {
        self.find(query, before, limit, "TRUE")
    }

    fn find(
        &self,
        query: &Query,
        before: Option<i64>,
        limit: u32,
        rule: &'static str,
    ) -> Result<Found> {
        let filter = Filter::new(&self.database, query, rule)?;
        let limit = usize::try_from(limit).unwrap_or(MOST_HITS).clamp(1, MOST_HITS);
        if filter.saved == Some(true) {
            let mut found = Found::default();
            self.add_saved(&filter, before, limit, &mut found)?;
            return Ok(found);
        }
        let question = filter.question();
        let has_time = query.start.is_some() || query.end.is_some();
        if filter.chats.is_empty() || question.is_none() && !has_time {
            return Ok(Found::default());
        }
        let mut found = Found::default();
        let (first, last) = filter.ids(&self.database)?;
        // Only the lines count, so each part of a long search has more than one.
        let started = Instant::now();
        let last = before.map_or(last, |before| last.min(before.saturating_sub(1)));
        let source = if question.is_some() {
            format!(
                "search CROSS JOIN line ON line.id = search.rowid
                 WHERE search MATCH ?3 AND search.rowid BETWEEN ?1 AND ?2 AND {rule}
                 ORDER BY search.rowid"
            )
        } else {
            format!(
                "line WHERE id BETWEEN ?1 AND ?2 AND kind IN (0, 1, 2, 9, 11) AND ?3 IS NULL
                 AND {rule} ORDER BY id"
            )
        };
        let mut statement = self
            .database
            .prepare_cached(&format!("SELECT {LINE}, line.chat FROM {source} DESC"))?;
        let mut rows = statement.query(params![first, last, question])?;
        while let Some(row) = rows.next()? {
            let (line, chat) = (read_line(row)?, row.get("chat")?);
            let id = line.id;
            found.hits.extend(self.hit(&filter, chat, line)?);
            if found.hits.len() == limit || started.elapsed() > PATIENCE {
                found.next = Some(id);
                break;
            }
        }
        if !filter.texts.is_empty() && filter.saved.is_none() {
            self.add_saved(&filter, before, limit, &mut found)?;
        }
        Ok(found)
    }

    /// The line of a chat as a hit, if it fits.
    fn hit(&self, filter: &Filter, chat: i64, line: Line) -> Result<Option<Hit>> {
        let Some(place) = filter.chats.get(&chat).filter(|_| filter.fits(chat, &line)) else {
            return Ok(None);
        };
        let (before, after) = if filter.has_neighbors {
            (
                self.beside(filter, chat, &line, "(time, id) < (?2, ?3)", "DESC")?,
                self.beside(filter, chat, &line, "(time, id) > (?2, ?3)", "ASC")?,
            )
        } else {
            (None, None)
        };
        let (network, chat) = (place.network.clone(), place.name.clone());
        Ok(Some(Hit { network, chat, line, before, after }))
    }

    /// The next message above or below a line in its chat.
    fn beside(
        &self,
        filter: &Filter,
        chat: i64,
        line: &Line,
        side: &str,
        order: &str,
    ) -> Result<Option<Line>> {
        let rule = filter.rule;
        self.database
            .prepare_cached(&format!(
                "SELECT {LINE} FROM line WHERE chat = ?1 AND {side} AND kind IN (0, 1, 2) AND {rule}
                 ORDER BY time {order}, id {order} LIMIT 1"
            ))?
            .query_row([chat, line.time, line.id], read_line)
            .optional()
    }

    /// Adds the saved lines that fit. The index does not know their notes, but a user saves few lines.
    fn add_saved(
        &self,
        filter: &Filter,
        before: Option<i64>,
        limit: usize,
        found: &mut Found,
    ) -> Result<()> {
        let mut statement = self.database.prepare_cached(&format!(
            "SELECT {LINE}, line.chat FROM saved CROSS JOIN line ON line.id = saved.line
             WHERE saved.line >= ?1 AND saved.line < ?2 AND {} ORDER BY saved.line DESC",
            filter.rule
        ))?;
        let first = found.next.unwrap_or(i64::MIN);
        let mut rows = statement.query([first, before.unwrap_or(i64::MAX)])?;
        while let Some(row) = rows.next()? {
            let (line, chat) = (read_line(row)?, row.get("chat")?);
            if !found.hits.iter().any(|hit| hit.line.id == line.id) {
                found.hits.extend(self.hit(filter, chat, line)?);
            }
        }
        found.hits.sort_by_key(|hit| Reverse(hit.line.id));
        if found.hits.len() > limit {
            found.hits.truncate(limit);
            found.next = found.hits.last().map(|hit| hit.line.id);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use halfop_link::{Delivery, Kind};

    use super::*;
    use crate::store::{ChatId, NewLine};

    const DAY: i64 = 24 * 60 * 60 * 1000;
    /// The first of December 2026.
    const DECEMBER: i64 = 1_796_083_200_000;

    fn add(store: &Store, chat: ChatId, time: i64, nick: &str, text: &str) -> i64 {
        let line = NewLine {
            time,
            nick,
            account: None,
            kind: Kind::Message,
            text,
            is_own: false,
            is_mention: text.contains("ada"),
            message: None,
            delivery: Delivery::Sent,
        };
        store.add_line(chat, &line).unwrap().unwrap().id
    }

    fn chat(store: &Store, network: &str, name: &str) -> ChatId {
        store.open_chat(network, &name.to_lowercase(), name, name.starts_with('#')).unwrap().id
    }

    /// A few lines in two networks.
    fn history() -> Store {
        let store = Store::in_memory().unwrap();
        let fedora = chat(&store, "Libera.Chat", "#Fedora");
        let rust = chat(&store, "Libera.Chat", "#rust");
        let ben = chat(&store, "OFTC", "ben");
        add(&store, fedora, DECEMBER - DAY, "ben", "Mesa 26.3 is out");
        add(&store, fedora, DECEMBER, "Cleo", "the \u{2}me\u{2}sa update works, ada");
        add(&store, rust, DECEMBER + DAY, "cleo", "see https://mesa3d.org for more");
        add(&store, ben, DECEMBER + 2 * DAY, "ben", "MÜNCHEN \"quoted\" 100% a_b");
        store
    }

    fn texts(store: &Store, query: &Query) -> Vec<String> {
        let hits = store.search(query, None, 50).unwrap().hits;
        hits.into_iter().map(|hit| plain(&hit.line.text).chars().take(8).collect()).collect()
    }

    fn wanted(terms: impl IntoIterator<Item = Term>) -> Query {
        Query { wanted: terms.into_iter().collect(), ..Query::default() }
    }

    fn text(text: &str) -> Term {
        Term::Text(text.to_owned())
    }

    #[test]
    fn a_text_is_found_in_each_part_of_a_word() {
        let store = history();
        for (part, found) in [
            ("mesa", vec!["see http", "the mesa", "Mesa 26."]),
            ("ESA", vec!["see http", "the mesa", "Mesa 26."]),
            ("mesa update works", vec!["the mesa"]),
            ("münchen", vec!["MÜNCHEN "]),
            ("\"quoted\" 100%", vec!["MÜNCHEN "]),
            ("a_b", vec!["MÜNCHEN "]),
            ("mesa works", vec![]),
            ("nowhere", vec![]),
        ] {
            assert_eq!(texts(&store, &wanted([text(part)])), found, "{part}");
        }
        assert_eq!(texts(&store, &wanted([text("works"), text("mesa")])), ["the mesa"]);
    }

    #[test]
    fn each_filter_leaves_only_its_lines() {
        let store = history();
        let nick = |nick: &str| Term::Nick(nick.to_owned());
        let named = |chat: &str| Term::Chat(chat.to_owned());
        for (terms, found) in [
            (vec![nick("CLEO")], vec!["see http", "the mesa"]),
            (
                vec![nick("ben"), nick("cleo"), text("mesa")],
                vec!["see http", "the mesa", "Mesa 26."],
            ),
            (vec![named("fedora")], vec!["the mesa", "Mesa 26."]),
            (vec![named("#fedora"), named("rust")], vec!["see http", "the mesa", "Mesa 26."]),
            (vec![Term::Network("oftc".to_owned())], vec!["MÜNCHEN "]),
            (vec![Term::Private], vec!["MÜNCHEN "]),
            (vec![Term::Link], vec!["see http"]),
            (vec![Term::Mention], vec!["the mesa"]),
            (vec![text("me"), nick("cleo")], vec!["see http", "the mesa"]),
        ] {
            assert_eq!(texts(&store, &wanted(terms.clone())), found, "{terms:?}");
        }
        assert_eq!(texts(&store, &Query::default()), [""; 0]);
        assert_eq!(texts(&store, &wanted([text("me")])), [""; 0]);
    }

    #[test]
    fn an_excluded_term_removes_its_lines() {
        let store = history();
        for (term, found) in [
            (text("update"), vec!["see http", "Mesa 26."]),
            (Term::Nick("Ben".to_owned()), vec!["see http", "the mesa"]),
            (Term::Chat("#fedora".to_owned()), vec!["see http"]),
            (Term::Network("Libera.Chat".to_owned()), vec![]),
            (Term::Link, vec!["the mesa", "Mesa 26."]),
            (Term::Mention, vec!["see http", "Mesa 26."]),
            (Term::Private, vec!["see http", "the mesa", "Mesa 26."]),
        ] {
            let query = Query { excluded: vec![term.clone()], ..wanted([text("mesa")]) };
            assert_eq!(texts(&store, &query), found, "{term:?}");
        }
    }

    #[test]
    fn saved_lines_are_found_by_their_text_and_their_note() {
        let store = history();
        let save = |line, note| store.save(line, Some(note)).unwrap().unwrap();
        assert_eq!(save(2, "for the laptop").note.as_deref(), Some("for the laptop"));
        save(4, "");
        assert_eq!(texts(&store, &wanted([Term::Saved])), ["MÜNCHEN ", "the mesa"]);
        for (part, found) in [("LAPTOP", 1), ("me", 1), ("mesa laptop", 0), ("nowhere", 0)] {
            let hits = texts(&store, &wanted([Term::Saved, text(part)]));
            assert_eq!(hits.len(), found, "{part}");
        }
        assert_eq!(texts(&store, &wanted([Term::Saved, text("mesa"), text("laptop")])).len(), 1);
        assert_eq!(texts(&store, &wanted([Term::Saved, Term::Private])), ["MÜNCHEN "]);
        // Each search finds a note, and each line only once.
        assert_eq!(texts(&store, &wanted([text("laptop")])), ["the mesa"]);
        save(1, "mesa for ben");
        assert_eq!(texts(&store, &wanted([text("mesa")])), ["see http", "the mesa", "Mesa 26."]);
        let without = Query { excluded: vec![Term::Saved], ..wanted([text("mesa")]) };
        assert_eq!(texts(&store, &without), ["see http"]);
        let without = Query { excluded: vec![text("laptop")], ..wanted([text("mesa")]) };
        assert_eq!(texts(&store, &without), ["see http", "Mesa 26."]);

        // The answers come in parts, also when only the note has the text.
        save(3, "for ben");
        let query = wanted([text("ben")]);
        let first = store.search(&query, None, 1).unwrap();
        let ids = |found: &Found| found.hits.iter().map(|hit| hit.line.id).collect::<Vec<_>>();
        assert_eq!((ids(&first), first.next), (vec![3], Some(3)));
        let second = store.search(&query, first.next, 1).unwrap();
        assert_eq!((ids(&second), second.next), (vec![1], None));

        assert_eq!(store.save(2, None).unwrap().unwrap().note, None);
        store.delete_line(4).unwrap();
        assert_eq!(texts(&store, &wanted([Term::Saved])), ["see http", "Mesa 26."]);
        assert_eq!(store.save(99, Some("")).unwrap(), None);
    }

    #[test]
    fn unread_mentions_come_with_the_messages_around_them() {
        let store = Store::in_memory().unwrap();
        let rust = chat(&store, "Libera.Chat", "#rust");
        let ben = chat(&store, "Libera.Chat", "ben");
        let lines: Vec<_> = ["one", "ada: two", "three", "ada: four"]
            .into_iter()
            .zip(DECEMBER..)
            .map(|(text, time)| add(&store, rust, time, "ben", text))
            .collect();
        let join = NewLine {
            time: DECEMBER + 10,
            nick: "carl",
            account: None,
            kind: Kind::Join,
            text: "",
            is_own: false,
            is_mention: false,
            message: None,
            delivery: Delivery::Sent,
        };
        store.add_line(rust, &join).unwrap();
        add(&store, rust, DECEMBER + 11, "ben", "five");
        add(&store, ben, DECEMBER, "ben", "ada: in private");
        let find = |wanted: &[Term], excluded: &[Term]| {
            let (wanted, excluded) = (wanted.to_vec(), [excluded, &[Term::Private]].concat());
            let query = Query { wanted, excluded, has_neighbors: true, ..Query::default() };
            let text = |line: Option<Line>| line.map_or_else(String::new, |line| line.text);
            let row = |hit: Hit| [text(hit.before), hit.line.text, text(hit.after)].join("|");
            store.search(&query, None, 10).unwrap().hits.into_iter().map(row).collect::<Vec<_>>()
        };
        let unread = [Term::Mention, Term::Unread];
        assert_eq!(find(&unread, &[]), ["three|ada: four|five", "one|ada: two|three"]);
        assert_eq!(find(&[Term::Mention], &[Term::Unread]), [""; 0]);
        store.set_seen(rust, lines[1]).unwrap();
        assert_eq!(find(&unread, &[]), ["three|ada: four|five"]);
        assert_eq!(find(&[Term::Mention], &[Term::Unread]), ["one|ada: two|three"]);
        store.close_chat(rust).unwrap();
        assert_eq!(find(&unread, &[]), [""; 0], "nothing is new in a closed chat");
        assert_eq!(find(&[Term::Mention], &[Term::Unread]).len(), 2);
    }

    #[test]
    fn a_search_can_have_a_place_and_a_time() {
        let store = history();
        let place = Some(("Libera.Chat".to_owned(), "#Fedora".to_owned()));
        let query = Query { place, ..Query::default() };
        assert_eq!(texts(&store, &query), ["the mesa", "Mesa 26."]);
        let mesa = wanted([text("mesa")]);
        let start = Query { start: Some(DECEMBER), ..mesa.clone() };
        assert_eq!(texts(&store, &start), ["see http", "the mesa"]);
        let end = Query { end: Some(DECEMBER), ..mesa.clone() };
        assert_eq!(texts(&store, &end), ["Mesa 26."]);
        let both = Query { start: Some(DECEMBER), end: Some(DECEMBER + DAY), ..mesa };
        assert_eq!(texts(&store, &both), ["the mesa"]);
        // The dates alone are enough.
        let alone = Query { start: Some(DECEMBER + DAY), ..Query::default() };
        assert_eq!(texts(&store, &alone), ["MÜNCHEN ", "see http"]);
    }

    #[test]
    fn a_long_result_comes_in_parts() {
        let store = history();
        let query = wanted([text("mesa")]);
        let first = store.search(&query, None, 2).unwrap();
        assert_eq!(first.hits.len(), 2);
        assert_eq!(
            (first.hits[0].network.as_str(), first.hits[0].chat.as_str()),
            ("Libera.Chat", "#rust")
        );
        let second = store.search(&query, first.next, 2).unwrap();
        assert_eq!((second.hits.len(), second.next), (1, None));
    }

    #[test]
    fn the_index_follows_each_change_of_a_line() {
        let store = history();
        let mesa = wanted([text("mesa")]);
        let line = store.search(&mesa, None, 1).unwrap().hits.remove(0).line.id;
        store.delete_line(line).unwrap();
        assert_eq!(texts(&store, &mesa), ["the mesa", "Mesa 26."]);
        store
            .limit_times(chat(&store, "Libera.Chat", "#Fedora"), DECEMBER - 1, DECEMBER - DAY * 40)
            .unwrap();
        let old = Query { end: Some(DECEMBER - DAY * 30), ..mesa.clone() };
        assert_eq!(texts(&store, &old), ["the mesa"]);
        store.delete_network("Libera.Chat").unwrap();
        assert_eq!(texts(&store, &mesa), [""; 0]);
        let left: i64 = store
            .database
            .query_row("SELECT count(*) FROM search('\"mes\"')", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn an_old_history_gets_its_index_at_the_first_start() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let store = Store::open(&path).unwrap();
        add(&store, chat(&store, "Test", "#a"), DECEMBER, "ben", "an old message");
        super::super::tests::go_back(&store, 4);
        drop(store);
        let store = Store::open(&path).unwrap();
        let reader = store.reader().unwrap().unwrap();
        assert_eq!(texts(&reader, &wanted([text("old")])), ["an old m"]);
        add(&store, chat(&store, "Test", "#a"), DECEMBER, "ben", "another old message");
        assert_eq!(texts(&reader, &wanted([text("old")])), ["another ", "an old m"]);
    }

    #[test]
    fn a_key_never_changes() {
        let letters: Vec<_> = key("nick", "Ben").chars().map(u32::from).collect();
        assert_eq!(letters, key("nick", "ben").chars().map(u32::from).collect::<Vec<_>>());
        assert_eq!(letters, [58233, 62842, 60382]);
    }
}
