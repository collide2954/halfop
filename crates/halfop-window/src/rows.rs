//! Decides which rows a chat shows for its lines.

use std::collections::HashSet;

use gettextrs::{gettext, ngettext};
use gtk::glib;
use halfop_link::{Delivery, Kind, Line};

/// A nick returns after this time, although the same person still writes.
const NICK_PAUSE: i64 = 5 * 60 * 1000;

/// Something in a chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Line(Line),
    /// An error about something that the user did here. Nothing stores it.
    Problem {
        time: i64,
        text: String,
    },
}

impl Item {
    const fn time(&self) -> i64 {
        match self {
            Self::Line(line) => line.time,
            Self::Problem { time, .. } => *time,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The lines below are from this day.
    Day(String),
    /// The lines below are new.
    Unread,
    Message {
        /// Empty if the row above has the same minute.
        time: String,
        exact_time: String,
        /// Empty if the row above is from the same person.
        nick: String,
        line: Line,
    },
    /// People who came, left or changed their nick, in one row.
    People {
        time: String,
        exact_time: String,
        text: String,
        /// The ID of the first line, which names the row.
        first: i64,
        is_start: bool,
    },
    Note {
        time: String,
        exact_time: String,
        text: String,
        is_problem: bool,
        /// No other event is directly above, so a space divides the row from the messages.
        is_start: bool,
    },
    /// The messages above did not arrive, and the user decides about them.
    Unsent { text: String, lines: Vec<i64> },
}

/// Writes times as the user reads them.
#[derive(Clone, Debug)]
pub struct Clock {
    pub zone: glib::TimeZone,
    pub has_24_hours: bool,
}

impl Clock {
    fn format(&self, time: i64, format: &str) -> String {
        glib::DateTime::from_unix_utc(time.div_euclid(1000))
            .and_then(|time| time.to_timezone(&self.zone))
            .and_then(|time| time.format(format))
            .map_or_default(|text| text.trim().to_owned())
    }

    pub fn minute(&self, time: i64) -> String {
        self.format(time, if self.has_24_hours { "%H:%M" } else { "%l:%M %p" })
    }

    fn exact(&self, time: i64) -> String {
        self.format(time, if self.has_24_hours { "%x %H:%M:%S" } else { "%x %l:%M:%S %p" })
    }

    fn day(&self, time: i64) -> String {
        // Translators: The day above the first message of that day, such as "Monday, 28 December 2026".
        self.format(time, &gettext("%A, %e %B %Y"))
    }
}

/// The rows for the items, which are in the order of their time.
///
/// `seen` is the last line that the user saw before the word "New". `opened` has the rows of people
/// whose names the user wants to see.
pub fn rows(items: &[Item], seen: Option<i64>, opened: &HashSet<i64>, clock: &Clock) -> Vec<Row> {
    let mut rows = Vec::with_capacity(items.len());
    let (mut day, mut minute) = (String::new(), String::new());
    // The person and the time of the last nick that is visible.
    let mut writer: Option<(&str, i64)> = None;
    let mut needs_mark = seen.is_some();
    let mut unsent = Vec::new();
    let mut rest = items;
    while let Some(item) = rest.first() {
        let people = rest.iter().map_while(as_people).collect::<Vec<_>>();
        let time = item.time();
        let this_day = clock.day(time);
        if this_day != day {
            rows.push(Row::Day(this_day.clone()));
            day = this_day;
            minute.clear();
            writer = None;
        }
        if let (true, Some(seen), Item::Line(line)) = (needs_mark, seen, item)
            && is_new(line, seen)
        {
            rows.push(Row::Unread);
            needs_mark = false;
            writer = None;
        }
        let this_minute = clock.minute(time);
        let shown_time = if this_minute == minute { String::new() } else { this_minute.clone() };
        minute = this_minute;
        let exact_time = clock.exact(time);
        let is_start = !matches!(rows.last(), Some(Row::People { .. } | Row::Note { .. }));
        // A row of people ends with its day.
        let people: Vec<_> =
            people.into_iter().take_while(|line| clock.day(line.time) == day).collect();
        if let Some(first) = people.first() {
            rest = &rest[people.len()..];
            writer = None;
            let text = if opened.contains(&first.id) { names(&people) } else { summary(&people) };
            rows.push(Row::People {
                time: shown_time,
                exact_time,
                text,
                first: first.id,
                is_start,
            });
            continue;
        }
        rest = &rest[1..];
        match item {
            Item::Line(line) if line.kind.is_text() || line.kind == Kind::Service => {
                let is_same = writer
                    .is_some_and(|(nick, start)| nick == line.nick && time - start < NICK_PAUSE);
                // An action reads as a sentence, so it always has its nick.
                let nick = if is_same && line.kind != Kind::Action {
                    String::new()
                } else {
                    writer = Some((&line.nick, time));
                    line.nick.clone()
                };
                rows.push(Row::Message { time: shown_time, exact_time, nick, line: line.clone() });
                let Some(failed) = failure(item) else { continue };
                unsent.push(line.id);
                // Messages with the same reason share one row.
                if rest.first().and_then(failure) != Some(failed) {
                    writer = None;
                    let lines = std::mem::take(&mut unsent);
                    rows.push(Row::Unsent { text: not_sent(lines.len(), failed), lines });
                }
            }
            Item::Line(line) => {
                writer = None;
                let text = note(line);
                rows.push(Row::Note {
                    time: shown_time,
                    exact_time,
                    text,
                    is_problem: false,
                    is_start,
                });
            }
            Item::Problem { text, .. } => {
                writer = None;
                let text = text.clone();
                rows.push(Row::Note {
                    time: shown_time,
                    exact_time,
                    text,
                    is_problem: true,
                    is_start,
                });
            }
        }
    }
    rows
}

/// Whether the word "New" belongs above a line, if it is the first such line after the last one that the user saw.
pub const fn is_new(line: &Line, seen: i64) -> bool {
    line.id > seen && line.kind.is_text() && !line.is_own
}

/// The state of a message when the user has to decide about it.
const fn failure(item: &Item) -> Option<&Delivery> {
    match item {
        Item::Line(Line { delivery: Delivery::Sent | Delivery::Waiting, .. })
        | Item::Problem { .. } => None,
        Item::Line(line) => Some(&line.delivery),
    }
}

fn not_sent(count: usize, failure: &Delivery) -> String {
    let number = u32::try_from(count).unwrap_or(u32::MAX);
    let text = if let Delivery::Failed { reason } = failure {
        // Translators: {reason} is a sentence, such as "You are muted".
        ngettext("Not sent: {reason}", "%d messages were not sent: {reason}", number)
            .replace("{reason}", reason)
    } else {
        ngettext(
            "Perhaps not sent, because the server did not confirm it",
            "%d messages were perhaps not sent, because the server did not confirm them",
            number,
        )
    };
    text.replace("%d", &count.to_string())
}

const fn as_people(item: &Item) -> Option<&Line> {
    match item {
        Item::Line(line)
            if matches!(line.kind, Kind::Join | Kind::Leave | Kind::Quit | Kind::Nick) =>
        {
            Some(line)
        }
        _ => None,
    }
}

/// The people who joined, who left and who have a new nick. A person who joins twice in a row counts once.
fn split<'a>(people: &[&'a Line]) -> (Vec<&'a Line>, Vec<&'a Line>, Vec<&'a Line>) {
    let (mut joined, mut left, mut renamed) = (Vec::new(), Vec::new(), Vec::new());
    for line in people {
        let group: &mut Vec<&Line> = match line.kind {
            Kind::Join => &mut joined,
            Kind::Nick => {
                renamed.push(*line);
                continue;
            }
            _ => &mut left,
        };
        if group.iter().all(|other| other.nick != line.nick) {
            group.push(*line);
        }
    }
    (joined, left, renamed)
}

/// A text such as "3 joined, 2 left". One or two events have their names at once.
fn summary(people: &[&Line]) -> String {
    if people.len() <= 2 {
        return names(people);
    }
    let count = |lines: &[&Line], one: &str, many: &str| {
        let number = u32::try_from(lines.len()).unwrap_or(u32::MAX);
        (number > 0).then(|| ngettext(one, many, number).replace("%d", &number.to_string()))
    };
    let (joined, left, renamed) = split(people);
    let parts = [
        count(&joined, "%d joined", "%d joined"),
        count(&left, "%d left", "%d left"),
        count(&renamed, "%d changed the nick", "%d changed their nicks"),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

fn names(people: &[&Line]) -> String {
    let list = |lines: &[&Line], text: String| {
        let names: Vec<_> = lines.iter().map(|line| line.nick.as_str()).collect();
        (!names.is_empty()).then(|| text.replace("%s", &names.join(", ")))
    };
    let (joined, left, renamed) = split(people);
    let mut parts: Vec<_> = [list(&joined, gettext("%s joined")), list(&left, gettext("%s left"))]
        .into_iter()
        .flatten()
        .collect();
    for line in renamed {
        // Translators: A person changed the nick from {old} to {new}.
        parts.push(
            gettext("{old} is now {new}").replace("{old}", &line.nick).replace("{new}", &line.text),
        );
    }
    parts.join(", ")
}

fn note(line: &Line) -> String {
    let fill = |text: String| text.replace("{nick}", &line.nick);
    match &line.kind {
        Kind::Kick { who } => {
            let text = fill(gettext("{nick} removed {who}")).replace("{who}", who);
            if line.text.is_empty() { text } else { format!("{text}: {}", line.text) }
        }
        Kind::Mode => fill(gettext("{nick} set the mode {mode}")).replace("{mode}", &line.text),
        Kind::Topic if line.text.is_empty() => fill(gettext("{nick} removed the topic")),
        Kind::Topic => {
            fill(gettext("{nick} changed the topic: {topic}")).replace("{topic}", &line.text)
        }
        _ => line.text.clone(),
    }
}

/// The part of a list that changed: where it starts, how many old rows go, and the new ones.
pub fn change<'a, T: PartialEq>(old: &[T], new: &'a [T]) -> (usize, usize, &'a [T]) {
    let start = old.iter().zip(new).take_while(|(old, new)| old == new).count();
    let (old, new) = (&old[start..], &new[start..]);
    let end = old.iter().rev().zip(new.iter().rev()).take_while(|(old, new)| old == new).count();
    (start, old.len() - end, &new[..new.len() - end])
}

#[cfg(test)]
mod tests {
    use halfop_link::Delivery;

    use super::*;

    const MINUTE: i64 = 60_000;
    /// 28 December 2026, 20:14 in UTC.
    const START: i64 = 1_798_488_840_000;

    fn clock() -> Clock {
        Clock { zone: glib::TimeZone::utc(), has_24_hours: true }
    }

    fn line(id: i64, time: i64, nick: &str, kind: Kind, text: &str) -> Item {
        Item::Line(Line {
            id,
            time: START + time,
            nick: nick.to_owned(),
            kind,
            text: text.to_owned(),
            is_own: false,
            is_mention: false,
            delivery: Delivery::Sent,
        })
    }

    fn message(id: i64, time: i64, nick: &str) -> Item {
        line(id, time, nick, Kind::Message, "text")
    }

    /// The rows as short texts, without the day at the start.
    fn show(items: &[Item], seen: Option<i64>, opened: &[i64]) -> Vec<String> {
        let opened = opened.iter().copied().collect();
        rows(items, seen, &opened, &clock())
            .into_iter()
            .map(|row| match row {
                Row::Day(day) => day,
                Row::Unread => "unread".to_owned(),
                Row::Message { time, nick, line, .. } => format!("{time}|{nick}|{}", line.text),
                Row::People { time, text, .. } | Row::Note { time, text, .. } => {
                    format!("{time}||{text}")
                }
                Row::Unsent { text, lines } => format!("{text} {lines:?}"),
            })
            .skip(1)
            .collect()
    }

    #[test]
    fn messages_with_the_same_reason_share_one_row() {
        let own = |id, delivery| {
            let Item::Line(line) = message(id, 0, "ada") else { unreachable!() };
            Item::Line(Line { is_own: true, delivery, ..line })
        };
        let muted = Delivery::Failed { reason: "Muted".to_owned() };
        let items = [
            own(1, muted.clone()),
            own(2, muted),
            own(3, Delivery::Unconfirmed),
            message(4, 0, "ada"),
        ];
        let expected = [
            "20:14|ada|text",
            "||text",
            "2 messages were not sent: Muted [1, 2]",
            "|ada|text",
            "Perhaps not sent, because the server did not confirm it [3]",
            "|ada|text",
        ];
        assert_eq!(show(&items, None, &[]), expected);
    }

    #[test]
    fn a_time_appears_when_the_minute_changes() {
        let items = [
            message(1, 0, "adam"),
            message(2, 1000, "kevin"),
            message(3, MINUTE, "beth"),
            message(4, 3 * MINUTE, "dana"),
        ];
        assert_eq!(
            show(&items, None, &[]),
            ["20:14|adam|text", "|kevin|text", "20:15|beth|text", "20:17|dana|text"]
        );
    }

    #[test]
    fn a_nick_returns_after_another_person_or_five_minutes() {
        let items = [
            message(1, 0, "adam"),
            message(2, 1000, "adam"),
            message(3, 2000, "beth"),
            message(4, 3000, "adam"),
            message(5, 4 * MINUTE, "adam"),
            message(6, 6 * MINUTE, "adam"),
            line(7, 6 * MINUTE, "adam", Kind::Action, "waves"),
        ];
        let nicks: Vec<_> = show(&items, None, &[])
            .iter()
            .map(|row| row.split('|').nth(1).unwrap().to_owned())
            .collect();
        assert_eq!(nicks, ["adam", "", "beth", "adam", "", "adam", "adam"]);
    }

    #[test]
    fn a_person_who_joins_twice_counts_once() {
        let twice = [line(1, 0, "ada", Kind::Join, ""), line(2, 1, "ada", Kind::Join, "")];
        assert_eq!(show(&twice, None, &[]), ["20:14||ada joined"]);
        let more = [
            line(1, 0, "ada", Kind::Join, ""),
            line(2, 1, "ada", Kind::Quit, ""),
            line(3, 2, "ada", Kind::Join, ""),
        ];
        assert_eq!(show(&more, None, &[]), ["20:14||1 joined, 1 left"]);
    }

    #[test]
    fn people_who_come_and_go_share_a_row() {
        let items = [
            line(1, 0, "erin", Kind::Join, ""),
            line(2, 1, "carl", Kind::Quit, "bye"),
            line(3, 2, "dana", Kind::Join, ""),
            line(4, 3, "finn", Kind::Nick, "fynn"),
            message(5, 4, "adam"),
            line(6, 5, "gus", Kind::Leave, ""),
        ];
        assert_eq!(
            show(&items, None, &[]),
            ["20:14||2 joined, 1 left, 1 changed the nick", "|adam|text", "||gus left"]
        );
        assert_eq!(
            show(&items, None, &[1])[0],
            "20:14||erin, dana joined, carl left, finn is now fynn"
        );
    }

    #[test]
    fn the_mark_is_above_the_first_new_message_of_another_person() {
        let mut own = message(3, 2, "ada");
        if let Item::Line(line) = &mut own {
            line.is_own = true;
        }
        let items = [
            message(1, 0, "adam"),
            line(2, 1, "erin", Kind::Join, ""),
            own,
            message(4, 3, "adam"),
            message(5, 4, "adam"),
        ];
        let rows = show(&items, Some(1), &[]);
        assert_eq!(rows[3..], ["unread", "|adam|text", "||text"]);
        assert!(!show(&items, Some(5), &[]).contains(&"unread".to_owned()));
        assert!(!show(&items, None, &[]).contains(&"unread".to_owned()));
    }

    #[test]
    fn a_new_day_starts_with_its_name() {
        let day = 24 * 60 * MINUTE;
        let items = [
            line(1, 0, "erin", Kind::Join, ""),
            line(2, day, "erin", Kind::Quit, ""),
            message(3, day, "adam"),
        ];
        assert_eq!(
            show(&items, None, &[]),
            ["20:14||erin joined", "Tuesday, 29 December 2026", "20:14||erin left", "|adam|text"]
        );
    }

    #[test]
    fn other_events_are_sentences() {
        let kick = Kind::Kick { who: "dana".to_owned() };
        let items = [
            line(1, 0, "adam", kick.clone(), "spam"),
            line(2, 0, "adam", kick, ""),
            line(3, 0, "adam", Kind::Mode, "+o beth"),
            line(4, 0, "adam", Kind::Topic, "Hello"),
            line(5, 0, "adam", Kind::Topic, ""),
            Item::Problem { time: START, text: "Not sent".to_owned() },
        ];
        assert_eq!(
            show(&items, None, &[]),
            [
                "20:14||adam removed dana: spam",
                "||adam removed dana",
                "||adam set the mode +o beth",
                "||adam changed the topic: Hello",
                "||adam removed the topic",
                "||Not sent",
            ]
        );
    }

    #[test]
    fn a_clock_with_twelve_hours_has_no_space_at_the_start() {
        let clock = Clock { has_24_hours: false, ..clock() };
        assert_eq!(clock.minute(START), "8:14 PM");
    }

    #[test]
    fn only_the_changed_part_of_a_list_is_replaced() {
        assert_eq!(change(&[1, 2, 3], &[1, 2, 3, 4]), (3, 0, &[4][..]));
        assert_eq!(change(&[3, 4], &[1, 2, 3, 4]), (0, 0, &[1, 2][..]));
        assert_eq!(change(&[1, 2, 3], &[1, 5, 3]), (1, 1, &[5][..]));
        assert_eq!(change(&[1, 1], &[1]), (1, 1, &[][..]));
        assert_eq!(change::<i32>(&[], &[]), (0, 0, &[][..]));
    }

    #[test]
    fn a_service_has_its_nick_and_is_never_new() {
        let items = [
            message(1, 0, "adam"),
            line(2, 1, "ChanServ", Kind::Service, "Welcome"),
            line(3, 2, "ChanServ", Kind::Service, "Read the rules"),
        ];
        let rows = rows(&items, Some(1), &HashSet::new(), &clock());
        let nicks = rows.iter().filter_map(|row| match row {
            Row::Message { nick, .. } => Some(nick.as_str()),
            Row::Day(_) => None,
            row => panic!("{row:?}"),
        });
        assert_eq!(nicks.collect::<Vec<_>>(), ["adam", "ChanServ", ""]);
    }
}
