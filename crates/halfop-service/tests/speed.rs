//! Measures the history with as many messages as many years of several busy channels.
//!
//! The first run writes the messages into the folder of `HALFOP_SPEED`, and later runs use them again.

#![expect(clippy::unwrap_used, reason = "a measurement ends at the first problem")]

use std::path::Path;
use std::time::{Duration, Instant};

use halfop_link::{Delivery, Extent, Format, Kind, Query, Term};
use halfop_service::store::{ChatId, NewLine, Store, export};
use jiff::tz::TimeZone;

const CHATS: usize = 40;
const LINES: usize = 10_000_000;
/// The time of the first message, and between two of them, in milliseconds.
const START: i64 = 1_500_000_000_000;
const STEP: i64 = 30_000;

/// Numbers that look random and are the same in each run.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 20).unwrap() % limit
    }

    /// A small number far more often than a large one, as with the words of a language.
    fn rank(&mut self, limit: usize) -> usize {
        let part = self.next(limit) + 1;
        (limit / part - 1).min(limit - 1).max(self.next(part.min(200)))
    }
}

fn words(numbers: &mut Numbers, count: usize) -> Vec<String> {
    const LETTERS: &[u8] = b"eeeeeeeeeeeettttttttaaaaaaaaooooooooiiiiiiinnnnnnnsssssshhhhhhrrrrrrddddlllluuucccmmmwwffggyyppbbvkjxqz";
    let word = |_| {
        let length = 2 + numbers.next(4) + numbers.next(5);
        (0..length).map(|_| char::from(LETTERS[numbers.next(LETTERS.len())])).collect()
    };
    (0..count).map(word).collect()
}

fn fill(store: &Store, count: usize) {
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    let words = words(&mut numbers, 60_000);
    let chats: Vec<ChatId> = (0..CHATS)
        .map(|number| {
            let name = format!("#channel{number}");
            store.open_chat("Test", &name, &name, true).unwrap().id
        })
        .collect();
    for first in (0..count).step_by(50_000) {
        store
            .add_many(|store| {
                for number in first..count.min(first + 50_000) {
                    let length = 1 + numbers.next(6) + numbers.next(12);
                    let text: Vec<_> =
                        (0..length).map(|_| words[numbers.rank(words.len())].as_str()).collect();
                    let line = NewLine {
                        time: START + i64::try_from(number).unwrap() * STEP,
                        nick: &words[numbers.rank(3000)],
                        account: None,
                        kind: Kind::Message,
                        text: &text.join(" "),
                        is_own: false,
                        is_mention: number % 1000 == 0,
                        message: None,
                        delivery: Delivery::Sent,
                    };
                    // The first chat is quiet.
                    let chat = if number % 5000 == 0 { 0 } else { 1 + numbers.rank(CHATS - 1) };
                    store.add_line(chats[chat], &line)?;
                }
                Ok(())
            })
            .unwrap();
    }
}

#[test]
#[ignore = "it writes a file of some gigabytes"]
fn a_long_history_stays_fast() {
    let folder = std::env::var("HALFOP_SPEED").unwrap();
    let count = std::env::var("HALFOP_SPEED_LINES").map_or(LINES, |count| count.parse().unwrap());
    let path = Path::new(&folder).join(format!("{count}.db"));
    let is_new = !path.exists();
    let store = Store::open(&path).unwrap();
    if is_new {
        let start = Instant::now();
        fill(&store, count);
        println!(
            "filled in {:?}, {} MB",
            start.elapsed(),
            path.metadata().unwrap().len() / 1_000_000
        );
    }
    let reader = store.reader().unwrap().unwrap();
    let sample = reader
        .search(
            &Query { place: Some(("Test".to_owned(), "#channel1".to_owned())), ..Query::default() },
            None,
            200,
        )
        .unwrap();
    let texts: Vec<_> = sample.hits.iter().map(|hit| hit.line.text.clone()).collect();
    let word = |number: usize| texts[number].split(' ').next().unwrap().to_owned();
    let text = |text: &str| Term::Text(text.to_owned());
    let quiet = Some(("Test".to_owned(), "#channel0".to_owned()));
    let queries = [
        ("a common part", vec![text("the")], None),
        ("a text that nobody wrote", vec![text("etaoinshrdlu")], None),
        ("common parts, never together", vec![text("theratines")], None),
        ("two words", vec![text(&word(1)), text(&word(2))], None),
        ("a whole message", vec![text(&texts[7])], None),
        ("a common part in a quiet chat", vec![text("the")], quiet.clone()),
        ("a rare part in a quiet chat", vec![text("qzx")], quiet),
        ("a common part of a rare person", vec![text("the"), Term::Nick(word(150))], None),
        ("mentions", vec![Term::Mention], None),
        ("only a time", Vec::new(), None),
        ("two letters of a person", vec![text("qz"), Term::Nick(word(3))], None),
    ];
    let end = START + i64::try_from(count).unwrap() * STEP / 10;
    let mut slow = Vec::new();
    for (name, wanted, place) in queries {
        for end in [None, Some(end)] {
            // A start before the first line makes the search look for it.
            let start = wanted.is_empty().then_some(START + 1);
            let query = Query {
                wanted: wanted.clone(),
                place: place.clone(),
                start,
                end,
                ..Query::default()
            };
            let start = Instant::now();
            let found = reader.search(&query, None, 100).unwrap();
            let time = start.elapsed();
            let when = if end.is_some() { ", long ago" } else { "" };
            println!(
                "{time:>10.1?}  {:>3} hits, next {:?}: {name}{when}",
                found.hits.len(),
                found.next
            );
            if time > Duration::from_millis(200) {
                slow.push(name);
            }
        }
    }
    println!("slow: {slow:?}");
}

/// The connections wait during each step of a deletion.
#[test]
#[ignore = "it takes a minute"]
fn a_deletion_has_short_steps() {
    let count = std::env::var("HALFOP_SPEED_LINES").map_or(300_000, |count| count.parse().unwrap());
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("history.db");
    let store = Store::open(&path).unwrap();
    fill(&store, count);
    let size = || path.metadata().unwrap().len() / 1_000_000;
    println!("{count} lines, {} MB", size());
    let all = Extent::default();
    let start = Instant::now();
    println!("{:?} in {:?}", store.count(&all).unwrap(), start.elapsed());
    for format in [Format::Text, Format::Json] {
        let start = Instant::now();
        let mut out = std::io::sink();
        export(&store, &all, format, &TimeZone::UTC, &mut out).unwrap();
        println!("exported as {format:?} in {:?}", start.elapsed());
    }
    // A small part keeps the index of the search, and a large one builds it again.
    let time = |part: usize| Some(START + i64::try_from(count * part / 100).unwrap() * STEP);
    for (name, extent) in [
        ("a fifth", Extent { end: time(20), ..Extent::default() }),
        ("nearly the rest", Extent { end: time(95), ..Extent::default() }),
        ("all", all),
    ] {
        println!("{name}:");
        delete(&store, &extent);
        println!("{} MB", size());
    }
}

/// Deletes a part as the background part does it.
fn delete(store: &Store, extent: &Extent) {
    fn repeat(name: &str, mut step: impl FnMut(bool) -> bool) {
        let (all, mut steps, mut has_more) = (Instant::now(), Vec::new(), true);
        while has_more {
            let start = Instant::now();
            has_more = step(steps.is_empty());
            steps.push(start.elapsed());
        }
        println!("  {name:<8} in {:>8.1?}, {}", all.elapsed(), summary(&mut steps));
    }
    let id = store.start_deletion(extent, i64::MAX).unwrap();
    repeat("prepared", |_| store.prepare_deletion(id, extent).map(|()| false).unwrap());
    repeat("deleted", |_| store.delete_some(extent).unwrap().lines > 0);
    repeat("indexed", |_| store.index_some(id).unwrap());
    repeat("cleaned", |is_first| store.clean_some(is_first).unwrap());
    store.end_deletion(id).unwrap();
}

fn summary(steps: &mut [Duration]) -> String {
    steps.sort();
    let place = steps.len() * 99 / 100;
    let longest = steps[steps.len() - 1];
    format!("{} steps, 99% within {:.1?}, longest {longest:.1?}", steps.len(), steps[place])
}
