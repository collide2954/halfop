//! Decides how the window shows what a search found.

use std::ops::Range;
use std::rc::Rc;

use halfop_link::{Hit, Line, Query, Request};

use crate::model::Place;
use crate::rows::Clock;
use crate::search;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The hits below are from this chat.
    Chat(Place),
    Hit {
        /// The time of a line from today, and the day of an older one.
        time: String,
        exact_time: String,
        place: Place,
        line: Line,
        /// The texts that the row marks.
        marks: Rc<[String]>,
    },
    /// There are older hits, which the window can load.
    More,
}

/// The number of hits in one answer.
const LIMIT: u32 = 100;
/// A search goes on by itself until it has so many hits, which fill a window.
const ENOUGH: usize = 30;

/// A search and what it has found so far.
#[derive(Clone, Debug, Default)]
pub struct Search {
    /// Counts the searches, so that an answer to an older one is known.
    number: u64,
    query: Query,
    pub hits: Vec<Hit>,
    /// Where the search can go on.
    next: Option<i64>,
    pub is_running: bool,
}

impl Search {
    /// Starts another search. The hits of the old one stay until the first answer, so the list does not flicker.
    pub fn start(&mut self, query: Query) -> Request {
        self.number = self.number.wrapping_add(1);
        self.query = query;
        self.next = None;
        self.ask()
    }

    /// Forgets the search. An answer that still comes changes nothing.
    pub fn stop(&mut self) {
        *self = Self { number: self.number.wrapping_add(1), ..Self::default() };
    }

    /// Asks for older hits.
    pub fn go_on(&mut self) -> Option<Request> {
        (self.has_more() && !self.is_running).then(|| self.ask())
    }

    pub const fn has_more(&self) -> bool {
        self.next.is_some()
    }

    fn ask(&mut self) -> Request {
        self.is_running = true;
        let (number, query) = (self.number, self.query.clone());
        Request::Search { number, query, before: self.next, limit: LIMIT }
    }

    /// Takes an answer. One to an older search changes nothing and returns `false`.
    pub fn add(&mut self, number: u64, hits: Vec<Hit>, next: Option<i64>) -> bool {
        if number != self.number || !self.is_running {
            return false;
        }
        if self.next.is_none() {
            self.hits.clear();
        }
        self.hits.extend(hits);
        // A search that gets nowhere would never end.
        self.next = next.filter(|next| self.next.is_none_or(|last| *next < last));
        self.is_running = false;
        true
    }

    /// Asks for older hits while there are too few.
    pub fn fill(&mut self) -> Option<Request> {
        if self.hits.len() < ENOUGH { self.go_on() } else { None }
    }
}

/// The rows for the hits, with the newest first. The hits of a chat stay together below its name.
///
/// In one chat, the names would only repeat what the user knows.
pub fn rows(search: &Search, clock: &Clock, now: i64) -> Vec<Row> {
    let marks: Rc<[String]> = search::marks(&search.query).into();
    let is_one_chat = search.query.place.is_some();
    let mut chats: Vec<(Place, Vec<Row>)> = Vec::new();
    for Hit { network, chat, line } in &search.hits {
        let place = Place { network: network.clone(), chat: chat.clone() };
        let row = Row::Hit {
            time: clock.short(line.time, now),
            exact_time: clock.exact(line.time),
            place: place.clone(),
            line: line.clone(),
            marks: Rc::clone(&marks),
        };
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
        };
        Hit { network: "Test".to_owned(), chat: chat.to_owned(), line }
    }

    fn shown(hits: &[Hit], has_more: bool, is_one_chat: bool) -> Vec<String> {
        let clock = Clock { zone: glib::TimeZone::utc(), has_24_hours: true };
        let place = is_one_chat.then(|| ("Test".to_owned(), "#rust".to_owned()));
        let query = Query { place, ..Query::default() };
        let next = has_more.then_some(1);
        let search = Search { hits: hits.to_vec(), query, next, ..Search::default() };
        let rows = rows(&search, &clock, 3_600_000);
        let text = |row: &Row| match row {
            Row::Chat(place) => place.chat.clone(),
            Row::Hit { time, line, .. } => format!("{time} {}", line.text),
            Row::More => "more".to_owned(),
        };
        rows.iter().map(text).collect()
    }

    #[test]
    fn a_search_goes_on_until_it_has_enough() {
        let mut search = Search::default();
        let before = |request: Request| match request {
            Request::Search { number, before, .. } => (number, before),
            other => panic!("{other:?}"),
        };
        assert_eq!(before(search.start(Query::default())), (1, None));
        assert!(search.go_on().is_none(), "it waits for the answer");
        assert!(search.add(1, vec![hit("#rust", 9)], Some(9)));
        assert_eq!(before(search.fill().unwrap()), (1, Some(9)));
        assert!(search.is_running);
        let many = (0..40).map(|id| hit("#rust", id)).collect();
        assert!(search.add(1, many, Some(5)));
        assert_eq!(search.fill(), None, "the window is full");
        assert_eq!((search.hits.len(), search.has_more(), search.is_running), (41, true, false));
        assert_eq!(before(search.go_on().unwrap()), (1, Some(5)));
        assert!(search.add(1, vec![], Some(5)));
        assert!(!search.has_more(), "it gets nowhere");
    }

    #[test]
    fn an_answer_to_an_older_search_changes_nothing() {
        let mut search = Search::default();
        search.start(Query::default());
        search.add(1, vec![hit("#rust", 9)], None);
        search.start(Query::default());
        assert_eq!(search.hits.len(), 1, "the old hits stay for the moment");
        assert!(!search.add(1, vec![hit("#rust", 8)], None));
        assert!(search.add(2, vec![], None));
        assert_eq!(search.hits, []);
        search.start(Query::default());
        search.stop();
        assert!(!search.add(3, vec![hit("#rust", 8)], None));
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
