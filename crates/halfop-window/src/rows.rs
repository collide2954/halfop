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

    /// Numbers of the day and of the minute, which are cheaper to compare than their texts.
    pub fn day_and_minute(&self, time: i64) -> (i64, i64) {
        let seconds = time.div_euclid(1000);
        let interval = self.zone.find_interval(glib::TimeType::Universal, seconds);
        let seconds = seconds + i64::from(self.zone.offset(interval));
        (seconds.div_euclid(24 * 60 * 60), seconds.div_euclid(60))
    }

    pub fn minute(&self, time: i64) -> String {
        self.format(time, if self.has_24_hours { "%H:%M" } else { "%l:%M %p" })
    }

    /// The day and the minute, both as short as the desktop writes them.
    pub fn dated(&self, time: i64) -> String {
        self.format(time, if self.has_24_hours { "%x %H:%M" } else { "%x %l:%M %p" })
    }

    /// The time of a line from today, and the day of an older one. The year is only there if it is another one.
    pub fn short(&self, time: i64, now: i64) -> String {
        if self.format(time, "%F") == self.format(now, "%F") {
            self.minute(time)
        } else if self.format(time, "%Y") == self.format(now, "%Y") {
            // Translators: The day of an older message in a narrow column, such as "24 Dec".
            self.format(time, &gettext("%e %b"))
        } else {
            // Translators: The day of a message from another year in a narrow column, such as "24 Dec 2025".
            self.format(time, &gettext("%e %b %Y"))
        }
    }

    pub fn exact(&self, time: i64) -> String {
        self.format(time, if self.has_24_hours { "%x %H:%M:%S" } else { "%x %l:%M:%S %p" })
    }

    fn day(&self, time: i64) -> String {
        // Translators: The day above the first message of that day, such as "Monday, 28 December 2026".
        self.format(time, &gettext("%A, %e %B %Y"))
    }
}

/// How the user sees the rows of a chat.
#[derive(Clone, Copy, Debug)]
pub struct View<'a> {
    /// The last line that the user saw before the word "New".
    pub seen: Option<i64>,
    /// The rows of people whose names the user wants to see.
    pub opened: &'a HashSet<i64>,
    pub clock: &'a Clock,
}

/// The rows of a chat. A new line needs the same work in a long chat as in a short one.
#[derive(Debug, Default)]
pub struct Rows {
    list: Vec<Row>,
    /// The places from which the work can go on. No row belongs to items on both sides of such a place.
    starts: Vec<Start>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Start {
    item: usize,
    row: usize,
    state: State,
}

/// What the rows above a place mean for the next one.
#[derive(Clone, Copy, Debug, Default)]
struct State {
    day: Option<i64>,
    minute: Option<i64>,
    /// The item with the last nick that is visible.
    writer: Option<usize>,
    /// The first of the messages directly above that did not arrive and that have no row about it yet.
    unsent: Option<usize>,
    has_mark: bool,
}

impl Rows {
    pub fn list(&self) -> &[Row] {
        &self.list
    }

    /// Follows a change of the items, which are in the order of their time. All items before `first` are as they were.
    /// Returns the number of rows that stay at the top.
    pub fn update(&mut self, items: &[Item], first: usize, view: View<'_>) -> usize {
        // The item before the change can share a row with it.
        let above = self.starts.partition_point(|start| start.item < first).saturating_sub(1);
        let start = self.starts.get(above).copied().unwrap_or_default();
        self.starts.truncate(above);
        self.list.truncate(start.row);
        let (mut place, mut state) = (start.item, start.state);
        while place < items.len() {
            if state.unsent.is_none() {
                self.starts.push(Start { item: place, row: self.list.len(), state });
            }
            place = self.add(items, place, &mut state, view);
        }
        start.row
    }

    /// Adds the rows for one item, or for several that share a row. Returns the place after them.
    fn add(&mut self, items: &[Item], place: usize, state: &mut State, view: View<'_>) -> usize {
        let item = &items[place];
        let time = item.time();
        let (day, minute) = view.clock.day_and_minute(time);
        if state.day != Some(day) {
            self.list.push(Row::Day(view.clock.day(time)));
            state.day = Some(day);
            state.minute = None;
            state.writer = None;
        }
        if let (false, Some(seen), Item::Line(line)) = (state.has_mark, view.seen, item)
            && is_new(line, seen)
        {
            self.list.push(Row::Unread);
            state.has_mark = true;
            state.writer = None;
        }
        let is_same_minute = state.minute.replace(minute) == Some(minute);
        let shown_time = if is_same_minute { String::new() } else { view.clock.minute(time) };
        let exact_time = view.clock.exact(time);
        let is_start = !matches!(self.list.last(), Some(Row::People { .. } | Row::Note { .. }));
        let is_here = |line: &&Line| view.clock.day_and_minute(line.time).0 == day;
        // A row of people ends with its day.
        let people: Vec<_> =
            items[place..].iter().map_while(as_people).take_while(is_here).collect();
        let (text, is_problem) = match item {
            Item::Line(line) if is_message(&line.kind) => {
                self.add_message(items, place, state, (shown_time, exact_time));
                return place + 1;
            }
            Item::Line(line) if !people.is_empty() => {
                let is_open = view.opened.contains(&line.id);
                let text = if is_open { names(&people) } else { summary(&people) };
                self.list.push(Row::People {
                    time: shown_time,
                    exact_time,
                    text,
                    first: line.id,
                    is_start,
                });
                state.writer = None;
                return place + people.len();
            }
            Item::Line(line) => (note(line, view.clock), false),
            Item::Problem { text, .. } => (text.clone(), true),
        };
        self.list.push(Row::Note { time: shown_time, exact_time, text, is_problem, is_start });
        state.writer = None;
        place + 1
    }

    fn add_message(
        &mut self,
        items: &[Item],
        place: usize,
        state: &mut State,
        (time, exact_time): (String, String),
    ) {
        let Item::Line(line) = &items[place] else { return };
        let is_same = state.writer.is_some_and(|writer| match &items[writer] {
            Item::Line(first) => first.nick == line.nick && line.time - first.time < NICK_PAUSE,
            Item::Problem { .. } => false,
        });
        // An action reads as a sentence, so it always has its nick.
        let nick = if is_same && line.kind != Kind::Action {
            String::new()
        } else {
            state.writer = Some(place);
            line.nick.clone()
        };
        self.list.push(Row::Message { time, exact_time, nick, line: line.clone() });
        let Some(failed) = failure(&items[place]) else { return };
        let first = *state.unsent.get_or_insert(place);
        // Messages with the same reason share one row.
        if items.get(place + 1).and_then(failure) != Some(failed) {
            state.unsent = None;
            state.writer = None;
            let id = |item: &Item| match item {
                Item::Line(line) => Some(line.id),
                Item::Problem { .. } => None,
            };
            let lines: Vec<_> = items[first..=place].iter().filter_map(id).collect();
            self.list.push(Row::Unsent { text: not_sent(lines.len(), failed), lines });
        }
    }
}

/// Whether the row of a line has the nick on the left and the text on the right.
const fn is_message(kind: &Kind) -> bool {
    matches!(kind, Kind::Message | Kind::Action | Kind::Notice | Kind::Service)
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
    let (mut known_joined, mut known_left) = (HashSet::new(), HashSet::new());
    for line in people {
        let (group, known): (&mut Vec<&Line>, _) = match line.kind {
            Kind::Join => (&mut joined, &mut known_joined),
            Kind::Nick => {
                renamed.push(*line);
                continue;
            }
            _ => (&mut left, &mut known_left),
        };
        if known.insert(line.nick.as_str()) {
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

fn note(line: &Line, clock: &Clock) -> String {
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
        Kind::Absence { since, is_one } => absence(*since, line.time, *is_one, clock),
        _ => text_of(line),
    }
}

/// The text of a message, or what stands in its place.
pub fn text_of(line: &Line) -> String {
    let fill = |text: String| text.replace("{nick}", &line.nick);
    match &line.kind {
        Kind::Deleted { by } if *by == line.nick => fill(gettext("{nick} deleted a message")),
        Kind::Deleted { by } => {
            fill(gettext("{by} deleted a message from {nick}")).replace("{by}", by)
        }
        Kind::File => {
            let text =
                gettext("{nick} offers the file {file}. Halfop does not take files directly");
            fill(text).replace("{file}", &line.text)
        }
        _ => line.text.clone(),
    }
}

/// A text such as "You were offline from 23:10 to 08:05".
fn absence(since: i64, until: i64, is_one: bool, clock: &Clock) -> String {
    let (start, end) = (clock.day_and_minute(since), clock.day_and_minute(until));
    if start == end {
        return gettext("You were offline for a moment");
    }
    let mut from = clock.minute(since);
    if start.0 != end.0 {
        // Translators: The start of an absence on an earlier day, such as "26 Dec, 23:10".
        let text = gettext("{day}, {time}");
        from = text.replace("{day}", &clock.short(since, until)).replace("{time}", &from);
    }
    let text = if is_one {
        gettext("You were offline from {start} to {end}")
    } else {
        gettext("You were offline several times between {start} and {end}")
    };
    text.replace("{start}", &from).replace("{end}", &clock.minute(until))
}

/// The part of a list with `count` values that changed: where it starts, how many old values go, and the new ones.
/// `is_same` compares the old value at a place with a new one.
pub fn change<T>(
    count: usize,
    new: &[T],
    is_same: impl Fn(usize, &T) -> bool,
) -> (usize, usize, &[T]) {
    let start = new.iter().take(count).enumerate().take_while(|(place, new)| is_same(*place, new));
    let start = start.count();
    let (old, new) = (count - start, &new[start..]);
    let end =
        new.iter().rev().take(old).zip(1..).take_while(|(new, back)| is_same(count - back, new));
    let end = end.count();
    (start, old - end, &new[..new.len() - end])
}

/// All rows for the items.
#[cfg(test)]
pub fn rows(items: &[Item], seen: Option<i64>, opened: &HashSet<i64>, clock: &Clock) -> Vec<Row> {
    let mut rows = Rows::default();
    rows.update(items, 0, View { seen, opened, clock });
    rows.list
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
            note: None,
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
            line(6, 0, "adam", Kind::File, "notes.pdf"),
            line(7, 0, "adam", Kind::Deleted { by: "adam".to_owned() }, ""),
            line(8, 0, "adam", Kind::Deleted { by: "beth".to_owned() }, ""),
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
                "||adam offers the file notes.pdf. Halfop does not take files directly",
                "||adam deleted a message",
                "||beth deleted a message from adam",
                "||Not sent",
            ]
        );
    }

    #[test]
    fn an_absence_says_from_when_to_when() {
        let absence = |minutes, is_one| {
            let kind = Kind::Absence { since: START - minutes * MINUTE, is_one };
            show(&[line(1, 0, "", kind, "")], None, &[]).remove(0)
        };
        assert_eq!(absence(74, true), "20:14||You were offline from 19:00 to 20:14");
        assert_eq!(absence(24 * 60, true), "20:14||You were offline from 27 Dec, 20:14 to 20:14");
        let several = "20:14||You were offline several times between 27 Dec, 19:14 and 20:14";
        assert_eq!(absence(25 * 60, false), several);
        assert_eq!(absence(0, true), "20:14||You were offline for a moment");
    }

    #[test]
    fn a_clock_with_twelve_hours_has_no_space_at_the_start() {
        let clock = Clock { has_24_hours: false, ..clock() };
        assert_eq!(clock.minute(START), "8:14 PM");
    }

    #[test]
    fn only_the_changed_part_of_a_list_is_replaced() {
        fn part<'a>(old: &[i32], new: &'a [i32]) -> (usize, usize, &'a [i32]) {
            change(old.len(), new, |place, new| old[place] == *new)
        }
        assert_eq!(part(&[1, 2, 3], &[1, 2, 3, 4]), (3, 0, &[4][..]));
        assert_eq!(part(&[3, 4], &[1, 2, 3, 4]), (0, 0, &[1, 2][..]));
        assert_eq!(part(&[1, 2, 3], &[1, 5, 3]), (1, 1, &[5][..]));
        assert_eq!(part(&[1, 1], &[1]), (1, 1, &[][..]));
        assert_eq!(part(&[], &[]), (0, 0, &[][..]));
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

    #[test]
    fn a_new_line_leaves_the_rows_of_a_long_chat_alone() {
        let (opened, clock) = (HashSet::new(), clock());
        let view = View { seen: None, opened: &opened, clock: &clock };
        let mut items: Vec<_> = (0..10_000).map(|id| message(id, id * 10_000, "ben")).collect();
        let mut rows = Rows::default();
        rows.update(&items, 0, view);
        for id in 10_000..12_000 {
            items.push(message(id, id * 10_000, "ben"));
            let count = rows.list.len();
            let kept = rows.update(&items, items.len() - 1, view);
            assert!(count - kept <= 2, "{} rows are new", rows.list.len() - kept);
        }
    }

    /// A small generator, so that each run of the test has the same numbers.
    fn numbers() -> impl FnMut(usize) -> usize {
        let mut state = 7_u32;
        move |limit| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as usize % limit
        }
    }

    #[test]
    fn an_update_gives_the_same_rows_as_a_new_start() {
        let (opened, clock) = (HashSet::from([3, 40]), clock());
        let mut next = numbers();
        for _ in 0..200 {
            let view = View { seen: Some(20), opened: &opened, clock: &clock };
            let mut items = Vec::new();
            let mut rows = Rows::default();
            for id in 0..60 {
                let kind = [Kind::Message, Kind::Join, Kind::Quit, Kind::Topic, Kind::Action];
                let time = i64::try_from(items.len()).unwrap() * 5 * 60 * MINUTE / 60;
                let nick = ["ben", "carl"][next(2)];
                let item = line(id, time, nick, kind[next(7).saturating_sub(2)].clone(), "text");
                let Item::Line(line) = item else { unreachable!() };
                let delivery = match next(5) {
                    0 => Delivery::Failed { reason: ["Muted", "Away"][next(2)].to_owned() },
                    1 => Delivery::Unconfirmed,
                    _ => Delivery::Sent,
                };
                let line = Line { delivery, ..line };
                let first = match next(6) {
                    // A line changes, another one goes, and one comes late.
                    0 if !items.is_empty() => {
                        let place = next(items.len());
                        let Item::Line(old) = &items[place] else { unreachable!() };
                        items[place] = Item::Line(Line { id: old.id, time: old.time, ..line });
                        place
                    }
                    1 if !items.is_empty() => {
                        let place = next(items.len());
                        items.remove(place);
                        place
                    }
                    2 if !items.is_empty() => {
                        let place = next(items.len());
                        items.insert(place, Item::Line(Line { time: items[place].time(), ..line }));
                        place
                    }
                    _ => {
                        items.push(Item::Line(line));
                        items.len() - 1
                    }
                };
                let before = rows.list.clone();
                let kept = rows.update(&items, first, view);
                assert_eq!(rows.list, super::rows(&items, view.seen, &opened, &clock));
                assert_eq!(rows.list[..kept], before[..kept]);
            }
        }
    }
}
