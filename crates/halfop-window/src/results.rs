//! Decides how the window shows the messages that a search found.

use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use halfop_link::{Extent, Hit, Kind, Line, Query, Request};

use crate::model::Place;
use crate::rows::Clock;
use crate::search;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The hits below are from this chat.
    Chat(Place),
    Hit(Box<Entry>),
    /// There are older hits, which the window can load.
    More,
}

/// A message outside of its chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The time of a line from today, and the day of an older one.
    pub time: String,
    pub exact_time: String,
    pub place: Place,
    pub line: Line,
    /// The messages above and below it in its chat, if the page wants them.
    pub before: Option<Line>,
    pub after: Option<Line>,
    /// The texts that the row marks.
    pub marks: Rc<[String]>,
    /// The user has read it, and it is below the unread ones.
    pub is_old: bool,
}

/// The number of hits in one answer.
const LIMIT: u32 = 100;
/// A search goes on by itself until it has so many hits, which fill a window.
const ENOUGH: usize = 30;

/// The number of the next request. All searches of the window share it, so each knows its own answers.
static NUMBER: AtomicU64 = AtomicU64::new(1);

/// A request whose answer has not come yet.
#[derive(Clone, Copy, Debug)]
struct Asked {
    number: u64,
    /// The query, by its place among all of them.
    query: usize,
    /// The search looks for new hits, and later goes on where it was.
    is_again: bool,
}

/// A search and what it has found so far. It can have several queries, one after the other.
#[derive(Clone, Debug, Default)]
pub struct Search {
    queries: Vec<Query>,
    /// The newest line is first.
    pub hits: Vec<Hit>,
    asked: Option<Asked>,
    /// The query that goes on, and the line before which it does.
    next: Option<(usize, Option<i64>)>,
    /// The hits are from an older search.
    is_replaced: bool,
    /// There can be new hits, but another answer comes first.
    looks_again: bool,
}

impl Search {
    /// Starts another search. The hits of the old one stay until the first answer, so the list does not flicker.
    pub fn start(&mut self, queries: Vec<Query>) -> Option<Request> {
        self.queries = queries;
        self.next = Some((0, None));
        (self.is_replaced, self.looks_again) = (true, false);
        self.ask(0, None, false)
    }

    /// Forgets the search. An answer that still comes changes nothing.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Stops asking, but keeps the hits.
    pub const fn pause(&mut self) {
        self.asked = None;
        self.looks_again = false;
    }

    pub fn awaits(&self, number: u64) -> bool {
        self.asked.is_some_and(|asked| asked.number == number)
    }

    /// Asks for older hits.
    pub fn go_on(&mut self) -> Option<Request> {
        let (query, before) = self.next.filter(|_| !self.is_running())?;
        self.ask(query, before, false)
    }

    /// Looks for new hits of the first query. The others stay.
    pub fn look_again(&mut self) -> Option<Request> {
        self.looks_again = self.is_running();
        if self.looks_again { None } else { self.ask(0, None, true) }
    }

    /// Whether the user can ask for older hits. The search fills the window by itself before that.
    pub const fn has_more(&self) -> bool {
        let fills = self.is_replaced || self.is_running() && self.hits.len() < ENOUGH;
        self.next.is_some() && !fills
    }

    pub const fn is_running(&self) -> bool {
        self.asked.is_some()
    }

    fn ask(&mut self, index: usize, before: Option<i64>, is_again: bool) -> Option<Request> {
        let query = self.queries.get(index)?.clone();
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        self.asked = Some(Asked { number, query: index, is_again });
        Some(Request::Search { number, query, before, limit: LIMIT })
    }

    /// Takes an answer. One to an older search changes nothing and returns `false`.
    pub fn add(&mut self, number: u64, hits: Vec<Hit>, next: Option<i64>) -> bool {
        let Some(asked) = self.asked.take_if(|asked| asked.number == number) else { return false };
        if std::mem::take(&mut self.is_replaced) {
            self.hits.clear();
        }
        for hit in hits {
            self.put(hit);
        }
        if !asked.is_again {
            let last = self.next.and_then(|(_, before)| before);
            // A search that gets nowhere would never end.
            let next = next.filter(|next| last.is_none_or(|last| *next < last));
            self.next = match next {
                Some(next) => Some((asked.query, Some(next))),
                None => {
                    Some((asked.query + 1, None)).filter(|(next, _)| *next < self.queries.len())
                }
            };
        }
        true
    }

    /// Asks for new hits if there can be some, and for older ones while there are too few.
    pub fn fill(&mut self) -> Option<Request> {
        if std::mem::take(&mut self.looks_again) {
            self.look_again()
        } else if self.hits.len() < ENOUGH {
            self.go_on()
        } else {
            None
        }
    }

    /// Adds a hit at its place, or replaces the one with the same line.
    pub fn put(&mut self, hit: Hit) {
        let id = hit.line.id;
        match self.hits.binary_search_by(|other| id.cmp(&other.line.id)) {
            Ok(place) => self.hits[place] = hit,
            Err(place) => self.hits.insert(place, hit),
        }
    }

    /// Shows the new state of a line, and says whether the search has it.
    pub fn change(&mut self, line: &Line) -> bool {
        let mut is_changed = false;
        for hit in &mut self.hits {
            let beside = [hit.before.as_mut(), hit.after.as_mut()].into_iter().flatten();
            for old in beside.chain([&mut hit.line]).filter(|old| old.id == line.id) {
                old.clone_from(line);
                is_changed = true;
            }
        }
        is_changed
    }

    pub fn has(&self, line: i64) -> bool {
        self.hits.iter().any(|hit| hit.line.id == line)
    }

    /// Puts a new line below the hit after which it came, and says whether there is one.
    pub fn follow(&mut self, network: &str, chat: &str, line: &Line) -> bool {
        let is_last =
            |hit: &&mut Hit| hit.network == network && hit.chat == chat && hit.after.is_none();
        let is_message = matches!(line.kind, Kind::Message | Kind::Action | Kind::Notice);
        let last = self.hits.iter_mut().find(is_last);
        let last = last.filter(|hit| is_message && hit.line.position() < line.position());
        let is_there = last.is_some();
        if let Some(hit) = last {
            hit.after = Some(line.clone());
        }
        is_there
    }

    /// Removes a line, and says whether the search had it.
    pub fn remove(&mut self, line: i64) -> bool {
        self.remove_all(|_, other| other.id == line)
    }

    /// Removes a deleted part of the history. A saved message stays.
    pub fn erase(&mut self, extent: &Extent) -> bool {
        self.remove_all(|place, line| {
            line.note.is_none() && extent.has(&place.network, &place.chat, line.time)
        })
    }

    fn remove_all(&mut self, is_gone: impl Fn(&Place, &Line) -> bool) -> bool {
        let count = self.hits.len();
        self.hits.retain(|hit| !is_gone(&place_of(hit), &hit.line));
        let mut is_changed = self.hits.len() < count;
        for hit in &mut self.hits {
            let place = place_of(hit);
            for beside in [&mut hit.before, &mut hit.after] {
                is_changed |= beside.take_if(|other| is_gone(&place, other)).is_some();
            }
        }
        is_changed
    }
}

fn place_of(hit: &Hit) -> Place {
    Place { network: hit.network.clone(), chat: hit.chat.clone() }
}

fn entry(hit: &Hit, marks: &Rc<[String]>, is_old: bool, clock: &Clock, now: i64) -> Row {
    Row::Hit(Box::new(Entry {
        time: clock.short(hit.line.time, now),
        exact_time: clock.exact(hit.line.time),
        place: place_of(hit),
        line: hit.line.clone(),
        before: hit.before.clone(),
        after: hit.after.clone(),
        marks: Rc::clone(marks),
        is_old,
    }))
}

/// The rows for the hits, with the newest first. The hits of a chat stay together below its name.
///
/// In one chat, the names would only repeat what the user knows.
pub fn rows(search: &Search, clock: &Clock, now: i64) -> Vec<Row> {
    let marks: Rc<[String]> = search.queries.first().map_or_default(search::marks).into();
    let is_one_chat = search.queries.iter().any(|query| query.place.is_some());
    let mut chats: Vec<(Place, Vec<Row>)> = Vec::new();
    for hit in &search.hits {
        let place = place_of(hit);
        let row = entry(hit, &marks, false, clock, now);
        match chats.iter_mut().find(|(other, _)| *other == place) {
            Some((_, rows)) => rows.push(row),
            None => chats.push((place, vec![row])),
        }
    }
    let mut rows = Vec::with_capacity(search.hits.len() + chats.len() + 1);
    for (place, hits) in chats {
        if !is_one_chat {
            rows.push(Row::Chat(place));
        }
        rows.extend(hits);
    }
    if search.has_more() {
        rows.push(Row::More);
    }
    rows
}

/// The rows of a page, on which the old hits are below the others. The name of a chat stands above each group of its hits.
pub fn page_rows(
    search: &Search,
    is_old: impl Fn(&Hit) -> bool,
    clock: &Clock,
    now: i64,
) -> Vec<Row> {
    let marks: Rc<[String]> = Rc::default();
    let (old, new): (Vec<_>, Vec<_>) = search.hits.iter().partition(|hit| is_old(hit));
    let mut rows = Vec::with_capacity(search.hits.len() + 1);
    for (hits, is_old) in [(new, false), (old, true)] {
        let mut last = None;
        for hit in hits {
            let place = place_of(hit);
            if last.as_ref() != Some(&place) {
                rows.push(Row::Chat(place.clone()));
                last = Some(place);
            }
            rows.push(entry(hit, &marks, is_old, clock, now));
        }
    }
    if search.has_more() {
        rows.push(Row::More);
    }
    rows
}

/// The rows of a page without the old hits.
pub fn without_old(rows: Vec<Row>) -> Vec<Row> {
    let is_old = |row: &Row| matches!(row, Row::Hit(entry) if entry.is_old);
    let Some(first) = rows.iter().position(is_old) else { return rows };
    // The name of the chat stands above the first of them, and "Show Older Messages" below the last one.
    let more = rows.last().filter(|row| **row == Row::More).cloned();
    rows.into_iter().take(first - 1).chain(more).collect()
}

/// The places of the searched texts in a visible text, in bytes. They do not overlap.
pub fn places(text: &str, wanted: &[String]) -> Vec<Range<usize>> {
    // A letter can become longer or shorter, so each small letter knows where it comes from.
    let mut small = String::with_capacity(text.len());
    let mut origins = Vec::with_capacity(text.len() + 1);
    for (place, letter) in text.char_indices() {
        for letter in letter.to_lowercase() {
            small.push(letter);
            origins.extend(std::iter::repeat_n(place, letter.len_utf8()));
        }
    }
    origins.push(text.len());
    let end_of = |place: usize| {
        let origin = origins[place - 1];
        text[origin..].chars().next().map_or(text.len(), |letter| origin + letter.len_utf8())
    };
    let mut found = Vec::new();
    for wanted in wanted.iter().map(|wanted| wanted.to_lowercase()).filter(|text| !text.is_empty())
    {
        for (start, _) in small.match_indices(&wanted) {
            found.push(origins[start]..end_of(start + wanted.len()));
        }
    }
    found.sort_by_key(|range| (range.start, range.end));
    let mut places: Vec<Range<usize>> = Vec::with_capacity(found.len());
    for range in found {
        match places.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => places.push(range),
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use gtk::glib;
    use halfop_link::{Delivery, Kind};

    use super::*;

    fn hit(chat: &str, id: i64) -> Hit {
        let line = Line {
            id,
            time: id * 60_000,
            nick: "ben".to_owned(),
            kind: Kind::Message,
            text: format!("text {id}"),
            is_own: false,
            is_mention: false,
            delivery: Delivery::Sent,
            note: None,
        };
        Hit { network: "Test".to_owned(), chat: chat.to_owned(), line, before: None, after: None }
    }

    fn clock() -> Clock {
        Clock { zone: glib::TimeZone::utc(), has_24_hours: true }
    }

    fn texts(rows: &[Row]) -> Vec<String> {
        let text = |row: &Row| match row {
            Row::Chat(place) => place.chat.clone(),
            Row::Hit(entry) if entry.is_old => format!("({})", entry.line.text),
            Row::Hit(entry) => format!("{} {}", entry.time, entry.line.text),
            Row::More => "more".to_owned(),
        };
        rows.iter().map(text).collect()
    }

    fn shown(hits: &[Hit], has_more: bool, is_one_chat: bool) -> Vec<String> {
        let place = is_one_chat.then(|| ("Test".to_owned(), "#rust".to_owned()));
        let queries = vec![Query { place, ..Query::default() }];
        let next = has_more.then_some((0, Some(1)));
        let search = Search { hits: hits.to_vec(), queries, next, ..Search::default() };
        texts(&rows(&search, &clock(), 3_600_000))
    }

    /// The number of a request, the text that it looks for, and the line before which it does.
    fn asked(request: Option<Request>) -> (u64, String, Option<i64>) {
        match request {
            Some(Request::Search { number, query, before, .. }) => {
                (number, search::marks(&query).concat(), before)
            }
            other => panic!("{other:?}"),
        }
    }

    fn query(text: &str) -> Query {
        Query { wanted: vec![halfop_link::Term::Text(text.to_owned())], ..Query::default() }
    }

    #[test]
    fn a_search_goes_on_until_it_has_enough() {
        let mut search = Search::default();
        let (number, _, before) = asked(search.start(vec![Query::default()]));
        assert_eq!(before, None);
        assert!(search.go_on().is_none(), "it waits for the answer");
        assert!(search.add(number, vec![hit("#rust", 50)], Some(50)));
        let (number, _, before) = asked(search.fill());
        assert_eq!(before, Some(50));
        assert!(search.is_running());
        let many = (5..45).rev().map(|id| hit("#rust", id)).collect();
        assert!(search.add(number, many, Some(5)));
        assert_eq!(search.fill(), None, "the window is full");
        assert_eq!((search.hits.len(), search.has_more(), search.is_running()), (41, true, false));
        let (number, _, before) = asked(search.go_on());
        assert_eq!(before, Some(5));
        assert!(search.add(number, vec![], Some(5)));
        assert!(!search.has_more(), "it gets nowhere");
    }

    #[test]
    fn an_answer_to_an_older_search_changes_nothing() {
        let mut search = Search::default();
        let (first, ..) = asked(search.start(vec![Query::default()]));
        search.add(first, vec![hit("#rust", 9)], None);
        let (second, ..) = asked(search.start(vec![Query::default()]));
        assert_eq!(search.hits.len(), 1, "the old hits stay for the moment");
        assert!(!search.add(first, vec![hit("#rust", 8)], None));
        assert!(search.add(second, vec![], None));
        assert_eq!(search.hits, []);
        let (third, ..) = asked(search.start(vec![Query::default()]));
        search.stop();
        assert!(!search.add(third, vec![hit("#rust", 8)], None));
        // Another list of the same window never takes the answer.
        let mut other = Search::default();
        assert!(asked(other.start(vec![Query::default()])).0 > third);
    }

    #[test]
    fn one_query_follows_the_other_and_new_hits_come_in_between() {
        let mut search = Search::default();
        let (number, text, _) = asked(search.start(vec![query("unread"), query("read")]));
        assert_eq!(text, "unread");
        assert!(search.look_again().is_none(), "only one request at a time");
        search.add(number, vec![hit("#rust", 9)], None);
        // The answer can be older than the change that made it necessary.
        let (number, text, before) = asked(search.fill());
        assert_eq!((text.as_str(), before), ("unread", None));
        search.add(number, vec![hit("#rust", 10), hit("#rust", 9)], None);
        let (number, text, before) = asked(search.fill());
        assert_eq!((text.as_str(), before), ("read", None));
        search.add(number, vec![hit("#gtk", 4)], Some(4));
        let (number, text, _) = asked(search.look_again());
        assert_eq!(text, "unread");
        search.add(number, vec![hit("#rust", 11)], None);
        let (_, text, before) = asked(search.fill());
        assert_eq!((text.as_str(), before), ("read", Some(4)), "it goes on where it was");
        let ids: Vec<_> = search.hits.iter().map(|hit| hit.line.id).collect();
        assert_eq!(ids, [11, 10, 9, 4]);
    }

    #[test]
    fn the_hits_follow_what_happens_to_their_messages() {
        let line = |id| hit("#rust", id).line;
        let found = Hit { before: Some(line(7)), ..hit("#rust", 8) };
        let mut search = Search { hits: vec![hit("#gtk", 9), found], ..Search::default() };
        assert!(!search.change(&line(6)));
        assert!(search.change(&Line { text: "changed".to_owned(), ..line(7) }));
        assert_eq!(search.hits[1].before.as_ref().unwrap().text, "changed");
        assert!(search.follow("Test", "#rust", &line(12)));
        assert!(!search.follow("Test", "#rust", &line(13)), "only the next one stands below");
        assert_eq!(search.hits[1].after, Some(line(12)));
        assert!(search.remove(7) && search.hits[1].before.is_none());
        assert!(search.remove(9) && !search.remove(9));
        assert_eq!(search.hits.len(), 1);
    }

    #[test]
    fn the_hits_of_a_chat_stay_together() {
        let hits = [hit("#rust", 9), hit("#gtk", 8), hit("#rust", 7)];
        let wanted = ["#rust", "00:09 text 9", "00:07 text 7", "#gtk", "00:08 text 8", "more"];
        assert_eq!(shown(&hits, true, false), wanted);
        assert_eq!(shown(&hits[..1], false, true), ["00:09 text 9"]);
        assert_eq!(shown(&[], false, false), [""; 0]);
    }

    #[test]
    fn a_page_has_the_old_hits_below_the_new_ones() {
        let hits = [("#rust", 9), ("#gtk", 8), ("#gtk", 7), ("#rust", 6), ("#rust", 5)];
        let hits = hits.map(|(chat, id)| hit(chat, id)).to_vec();
        let search = Search { hits, next: Some((0, None)), ..Search::default() };
        let is_old = |hit: &Hit| hit.chat == "#rust" && hit.line.id < 9 || hit.line.id == 8;
        let rows = page_rows(&search, is_old, &clock(), 3_600_000);
        let new = ["#rust", "00:09 text 9", "#gtk", "00:07 text 7"];
        let old = ["#gtk", "(text 8)", "#rust", "(text 6)", "(text 5)", "more"];
        assert_eq!(texts(&rows), [&new[..], &old[..]].concat());
        assert_eq!(texts(&without_old(rows)), [&new[..], &["more"]].concat());
        let rows = page_rows(&search, |_| true, &clock(), 0);
        assert_eq!(texts(&without_old(rows)), ["more"]);
        let rows = page_rows(&search, |_| false, &clock(), 0);
        assert_eq!(without_old(rows.clone()), rows);
    }

    #[test]
    fn each_place_of_a_text_is_marked_once() {
        let marked = |text: &str, wanted: &[&str]| {
            let wanted: Vec<_> = wanted.iter().map(|text| (*text).to_owned()).collect();
            places(text, &wanted)
                .into_iter()
                .map(|range| text[range].to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(marked("Mesa and mesa", &["mesa"]), ["Mesa", "mesa"]);
        assert_eq!(marked("mesa update", &["sa up", "mesa"]), ["mesa up"], "they overlap");
        assert_eq!(marked("GRÖẞE", &["größe", "ö"]), ["GRÖẞE"]);
        // The small form of this letter is longer than the letter.
        assert_eq!(marked("İstanbul is", &["stan", "is"]), ["stan", "is"]);
        assert_eq!(marked("İx", &["i"]), ["İ"]);
        assert_eq!(marked("nothing", &["else", ""]), [""; 0]);
    }
}
