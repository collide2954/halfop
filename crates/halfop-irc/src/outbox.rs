use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::{Key, Message};

/// A server ends the connection of a client that sends too fast.
const BURST: u32 = 5;
const PAUSE: Duration = Duration::from_secs(2);
/// The answers that strangers get in this time. Without a limit, they could keep the client busy.
const ANSWERS: usize = 3;
const ANSWER_TIME: Duration = Duration::from_secs(30);
/// The length of a line that joins more than one channel.
const JOIN_LENGTH: usize = 400;

/// Lines that wait for the limit of the server.
#[derive(Clone, Debug)]
pub(crate) struct Outbox {
    /// The messages and commands of the user in their order.
    own: VecDeque<Entry>,
    /// The channels that the client joins by itself. They wait until the user has nothing to send.
    joins: VecDeque<(String, Option<Key>)>,
    /// The answers to other people come last.
    answers: VecDeque<String>,
    /// When the last answers were asked for.
    asked: VecDeque<Instant>,
    /// The most channels in one line.
    pub most_joins: usize,
    /// The number of lines that can go out at once.
    free: u32,
    /// When the last free place came back.
    filled: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    /// The number of the message that the caller follows.
    pub ticket: Option<i64>,
    pub line: String,
}

impl Default for Outbox {
    fn default() -> Self {
        Self {
            own: VecDeque::new(),
            joins: VecDeque::new(),
            answers: VecDeque::new(),
            asked: VecDeque::new(),
            most_joins: usize::MAX,
            free: BURST,
            filled: None,
        }
    }
}

impl Outbox {
    pub fn push(&mut self, ticket: Option<i64>, line: String) {
        self.own.push_back(Entry { ticket, line });
    }

    pub fn push_join(&mut self, channel: String, key: Option<Key>) {
        self.joins.push_back((channel, key));
    }

    /// Takes a channel back that still waits.
    pub fn remove_join(&mut self, is_it: impl Fn(&str) -> bool) -> bool {
        let count = self.joins.len();
        self.joins.retain(|(channel, _)| !is_it(channel));
        self.joins.len() < count
    }

    /// Adds an answer to someone else, or nothing when there were too many.
    pub fn push_answer(&mut self, line: String, now: Instant) {
        self.asked.retain(|asked| now.duration_since(*asked) < ANSWER_TIME);
        if self.asked.len() < ANSWERS {
            self.asked.push_back(now);
            self.answers.push_back(line);
        }
    }

    /// Takes a message back that still waits.
    pub fn remove(&mut self, ticket: i64) -> bool {
        let count = self.own.len();
        self.own.retain(|entry| entry.ticket != Some(ticket));
        self.own.len() < count
    }

    /// Takes a free place for a line that nobody misses. The last places stay for the messages of the user.
    pub fn take_spare(&mut self, now: Instant) -> bool {
        self.fill(now);
        let is_empty = self.own.is_empty() && self.joins.is_empty() && self.answers.is_empty();
        let can_go = is_empty && self.free > BURST / 2;
        if can_go {
            self.free -= 1;
        }
        can_go
    }

    /// The next line that can go out now.
    pub fn pop(&mut self, now: Instant) -> Option<Entry> {
        self.fill(now);
        if self.free == 0 {
            return None;
        }
        let line = |line| Entry { ticket: None, line };
        let entry = (self.own.pop_front())
            .or_else(|| self.join().map(line))
            .or_else(|| self.answers.pop_front().map(line))?;
        self.free -= 1;
        Some(entry)
    }

    /// Gives the places back whose time has come.
    fn fill(&mut self, now: Instant) {
        let mut filled = *self.filled.get_or_insert(now);
        while self.free < BURST && now.duration_since(filled) >= PAUSE {
            filled += PAUSE;
            self.free += 1;
        }
        if self.free == BURST {
            filled = now;
        }
        self.filled = Some(filled);
    }

    /// One line for as many channels as it can hold.
    fn join(&mut self) -> Option<String> {
        let (channel, key) = self.joins.pop_front()?;
        if let Some(Key(key)) = key {
            // In a line for more channels, those with a password would have to be first.
            return Some(Message::new("JOIN", [channel, key]).to_string());
        }
        let mut line = format!("JOIN {channel}");
        let mut count = 1;
        let fits = |line: &str, (channel, key): &(String, Option<Key>)| {
            key.is_none() && line.len() + channel.len() < JOIN_LENGTH
        };
        while count < self.most_joins
            && let Some((channel, _)) = self.joins.pop_front_if(|join| fits(&line, join))
        {
            line.push(',');
            line.push_str(&channel);
            count += 1;
        }
        Some(line)
    }

    /// When the next line can go out, if one waits.
    pub fn next(&self) -> Option<Instant> {
        let is_empty = self.own.is_empty() && self.joins.is_empty() && self.answers.is_empty();
        if is_empty { None } else { self.filled.map(|filled| filled + PAUSE) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(outbox: &mut Outbox, now: Instant) -> Vec<String> {
        std::iter::from_fn(|| outbox.pop(now)).map(|entry| entry.line).collect()
    }

    #[test]
    fn five_lines_go_out_at_once_and_the_rest_waits() {
        let start = Instant::now();
        let mut outbox = Outbox::default();
        for line in 0..8 {
            outbox.push(None, line.to_string());
        }
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(lines(&mut outbox, at(0)), ["0", "1", "2", "3", "4"]);
        assert_eq!(outbox.next(), Some(start + PAUSE));
        assert_eq!(lines(&mut outbox, at(1)), Vec::<String>::new());
        assert_eq!(lines(&mut outbox, at(2)), ["5"]);
        assert_eq!(lines(&mut outbox, at(7)), ["6", "7"]);
        assert_eq!(outbox.next(), None);
    }

    #[test]
    fn a_long_pause_gives_no_more_than_one_burst() {
        let start = Instant::now();
        let mut outbox = Outbox::default();
        outbox.push(None, "first".to_owned());
        assert!(outbox.pop(start).is_some());
        for line in 0..9 {
            outbox.push(None, line.to_string());
        }
        assert_eq!(lines(&mut outbox, start + Duration::from_secs(3600)).len(), 5);
    }

    #[test]
    fn channels_share_a_line_and_wait_for_the_user() {
        let start = Instant::now();
        let mut outbox = Outbox::default();
        for channel in 0..60 {
            outbox.push_join(format!("#channel-{channel}"), None);
        }
        outbox.push(Some(1), "hello".to_owned());
        let sent = lines(&mut outbox, start);
        assert_eq!(sent[0], "hello");
        assert_eq!(sent.len(), 3);
        assert!(sent[1..].iter().all(|line| line.len() <= JOIN_LENGTH), "{sent:?}");
        assert_eq!(sent[1..].iter().map(|line| line.matches('#').count()).sum::<usize>(), 60);
        outbox.most_joins = 2;
        for channel in ["#a", "#b", "#c"] {
            outbox.push_join(channel.to_owned(), None);
        }
        assert_eq!(lines(&mut outbox, start + PAUSE * 9), ["JOIN #a,#b", "JOIN #c"]);
        for (channel, key) in [("#a", None), ("#b", Some("secret")), ("#c", None), ("#d", None)] {
            outbox.push_join(channel.to_owned(), key.map(|key| Key(key.to_owned())));
        }
        let sent = lines(&mut outbox, start + PAUSE * 99);
        assert_eq!(sent, ["JOIN #a", "JOIN #b secret", "JOIN #c,#d"]);
    }

    #[test]
    fn a_stranger_gets_few_answers_and_never_delays_the_user() {
        let start = Instant::now();
        let mut outbox = Outbox::default();
        for _ in 0..200 {
            outbox.push_answer("answer".to_owned(), start);
        }
        outbox.push(None, "hello".to_owned());
        assert_eq!(lines(&mut outbox, start), ["hello", "answer", "answer", "answer"]);
        outbox.push_answer("answer".to_owned(), start + ANSWER_TIME / 2);
        assert_eq!(outbox.next(), None);
        outbox.push_answer("answer".to_owned(), start + ANSWER_TIME);
        assert!(outbox.next().is_some());
    }

    #[test]
    fn a_message_can_be_taken_back_until_it_goes_out() {
        let mut outbox = Outbox::default();
        for ticket in 0..7 {
            outbox.push(Some(ticket), ticket.to_string());
        }
        let start = Instant::now();
        assert_eq!(lines(&mut outbox, start).len(), 5);
        assert!(outbox.remove(5) && !outbox.remove(1));
        assert_eq!(lines(&mut outbox, start + PAUSE * 9), ["6"]);
    }
}
