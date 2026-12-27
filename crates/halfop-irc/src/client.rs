use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use jiff::Timestamp;

use crate::outbox::Outbox;
use crate::registration::Registration;
use crate::service::is_service;
use crate::{Channel, Event, Kind, Line, Lines, Message, Settings, Support};

/// A quiet connection gets a question after this time.
const QUIET: Duration = Duration::from_secs(90);
/// A connection without an answer for this time is lost.
const PATIENCE: Duration = Duration::from_secs(30);

/// The time of an input. The caller reads both clocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    /// For pauses and limits.
    pub at: Instant,
    /// For messages without a time from the server.
    pub time: Timestamp,
}

impl Moment {
    pub fn now() -> Self {
        Self { at: Instant::now(), time: Timestamp::now() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// Bytes for the server.
    Send(Vec<u8>),
    Event(Event),
    /// The caller closes the connection.
    Close,
}

/// A client of one network. It outlives a connection, so it returns to the same channels.
#[derive(Clone, Debug)]
pub struct Client {
    pub(crate) settings: Settings,
    pub(crate) registration: Registration,
    pub(crate) support: Support,
    pub(crate) nick: String,
    /// The user and the host of the client as others see them, such as `~ada@example.org`.
    pub(crate) address: Option<String>,
    /// The channels of this connection by the folded form of their name.
    pub(crate) channels: BTreeMap<String, Channel>,
    /// The channels that the client joins after the next connection.
    pub(crate) wanted: Vec<String>,
    /// The kinds of the open batches by their reference.
    pub(crate) batches: HashMap<String, String>,
    pub(crate) output: VecDeque<Output>,
    lines: Lines,
    outbox: Outbox,
    heard: Option<Instant>,
    asked: Option<Instant>,
}

impl Client {
    pub fn new(settings: Settings) -> Self {
        Self {
            nick: settings.nick.clone(),
            wanted: settings.channels.clone(),
            settings,
            registration: Registration::default(),
            support: Support::default(),
            address: None,
            channels: BTreeMap::new(),
            batches: HashMap::new(),
            output: VecDeque::new(),
            lines: Lines::default(),
            outbox: Outbox::default(),
            heard: None,
            asked: None,
        }
    }

    /// The next output. The caller takes all of them after each input.
    pub fn poll(&mut self) -> Option<Output> {
        self.output.pop_front()
    }

    /// Starts on a new connection.
    pub fn open(&mut self, now: Moment) {
        self.reset();
        self.heard = Some(now.at);
        self.register();
    }

    /// The connection ended.
    pub fn closed(&mut self) {
        let channels: Vec<_> = self.channels.values().map(|channel| channel.name.clone()).collect();
        self.reset();
        for channel in channels {
            self.event(Event::Left { channel });
        }
    }

    fn reset(&mut self) {
        self.registration = Registration::default();
        self.support = Support::default();
        self.nick = self.settings.nick.clone();
        self.address = None;
        self.channels.clear();
        self.batches.clear();
        self.lines.clear();
        self.outbox = Outbox::default();
        self.heard = None;
        self.asked = None;
    }

    pub fn receive(&mut self, bytes: &[u8], now: Moment) {
        self.heard = Some(now.at);
        self.asked = None;
        self.lines.push(bytes);
        while let Some(line) = self.lines.next_line() {
            // A line that breaks the protocol cannot be shown, so it goes away.
            if let Ok(message) = Message::parse(&line) {
                self.handle(&message, now);
            }
        }
        self.flush(now.at);
    }

    /// Sends the lines that waited, and looks after a quiet connection.
    pub fn tick(&mut self, now: Moment) {
        self.flush(now.at);
        if let Some(asked) = self.asked {
            if now.at.duration_since(asked) >= PATIENCE {
                self.asked = None;
                self.heard = None;
                self.output.push_back(Output::Close);
            }
        } else if self.heard.is_some_and(|heard| now.at.duration_since(heard) >= QUIET) {
            self.ask(now.at);
        }
    }

    /// Asks the server for a sign of life, for example after the computer slept.
    pub fn check(&mut self, now: Moment) {
        if self.is_online() && self.asked.is_none() {
            self.ask(now.at);
        }
    }

    fn ask(&mut self, now: Instant) {
        self.asked = Some(now);
        self.send_now(&Message::new("PING", ["halfop"]));
    }

    /// When the client needs the next [`Client::tick`].
    pub fn next_tick(&self) -> Option<Instant> {
        let quiet = match self.asked {
            Some(asked) => Some(asked + PATIENCE),
            None => self.heard.map(|heard| heard + QUIET),
        };
        [quiet, self.outbox.next()].into_iter().flatten().min()
    }

    pub fn is_online(&self) -> bool {
        self.registration.is_done
    }

    pub fn nick(&self) -> &str {
        &self.nick
    }

    pub fn support(&self) -> &Support {
        &self.support
    }

    pub fn channels(&self) -> impl Iterator<Item = &Channel> {
        self.channels.values()
    }

    pub fn channel(&self, name: &str) -> Option<&Channel> {
        self.channels.get(&self.support.fold(name))
    }

    /// The channels that the client joins after each connection.
    pub fn wanted(&self) -> &[String] {
        &self.wanted
    }

    pub fn join(&mut self, channel: &str, now: Moment) {
        self.want(channel);
        if self.is_online() {
            self.send(&Message::new("JOIN", [channel]), now);
        }
    }

    pub fn leave(&mut self, channel: &str, now: Moment) {
        self.forget(channel);
        if self.channel(channel).is_some() {
            self.send(&Message::new("PART", [channel]), now);
        }
    }

    pub fn change_nick(&mut self, nick: &str, now: Moment) {
        self.send(&Message::new("NICK", [nick]), now);
    }

    pub fn change_topic(&mut self, channel: &str, topic: &str, now: Moment) {
        self.send(&Message::new("TOPIC", [channel, topic]), now);
    }

    /// Sends a message to a channel or a person. A long one becomes more than one message.
    pub fn say(&mut self, chat: &str, text: &str, now: Moment) {
        for part in self.parts(chat, text, 0) {
            self.send(&Message::new("PRIVMSG", [chat, &part]), now);
            self.show_own(chat, Kind::Message, part, now);
        }
    }

    /// Sends an action, such as "Ada waves".
    pub fn act(&mut self, chat: &str, text: &str, now: Moment) {
        for part in self.parts(chat, text, "\u{1}ACTION \u{1}".len()) {
            self.send(&Message::new("PRIVMSG", [chat, &format!("\u{1}ACTION {part}\u{1}")]), now);
            self.show_own(chat, Kind::Action, part, now);
        }
    }

    /// Says goodbye. The server then closes the connection.
    pub fn quit(&mut self, reason: Option<&str>) {
        self.send_now(&Message::new("QUIT", reason));
    }

    /// A server with `echo-message` returns each message, so the client shows only that copy.
    fn show_own(&mut self, chat: &str, kind: Kind, text: String, now: Moment) {
        if self.registration.has("echo-message") {
            return;
        }
        let line = Line {
            time: now.time,
            id: None,
            nick: self.nick.clone(),
            account: None,
            kind,
            text,
            is_own: true,
            is_old: false,
            is_service: is_service(chat),
        };
        self.event(Event::Line { chat: chat.to_owned(), line });
    }

    /// Splits a string into messages that the server does not cut.
    fn parts(&self, chat: &str, text: &str, extra: usize) -> Vec<String> {
        // Without its own address, the client assumes the longest one.
        let address = self.address.as_ref().map_or(10 + 1 + 63, String::len);
        let frame = ":! PRIVMSG  :\r\n".len() + self.nick.len() + address + chat.len() + extra;
        let limit = self.support.line_length.saturating_sub(frame).max(64);
        text.split(['\r', '\n'])
            .filter(|line| !line.trim().is_empty())
            .flat_map(|line| split(line, limit))
            .collect()
    }

    pub(crate) fn want(&mut self, channel: &str) {
        if !self.wanted.iter().any(|other| self.support.is_same(other, channel)) {
            self.wanted.push(channel.to_owned());
        }
    }

    pub(crate) fn forget(&mut self, channel: &str) {
        let support = &self.support;
        self.wanted.retain(|other| !support.is_same(other, channel));
    }

    pub(crate) fn event(&mut self, event: Event) {
        self.output.push_back(Output::Event(event));
    }

    /// Sends a message within the limit of the server.
    pub(crate) fn send(&mut self, message: &Message, now: Moment) {
        self.outbox.push(message.to_string());
        self.flush(now.at);
    }

    /// Sends a message before all that wait.
    pub(crate) fn send_now(&mut self, message: &Message) {
        self.output.push_back(Output::Send(format!("{message}\r\n").into_bytes()));
    }

    fn flush(&mut self, now: Instant) {
        while let Some(line) = self.outbox.pop(now) {
            self.output.push_back(Output::Send(format!("{line}\r\n").into_bytes()));
        }
    }
}

/// Splits at a space where possible, and never inside a character.
fn split(line: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = line;
    while rest.len() > limit {
        let end = rest.floor_char_boundary(limit);
        let cut = rest[..end].rfind(' ').filter(|space| *space > limit / 2).unwrap_or(end);
        parts.push(rest[..cut].to_owned());
        rest = rest[cut..].trim_start_matches(' ');
    }
    if !rest.is_empty() {
        parts.push(rest.to_owned());
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn a_split_text_keeps_its_words(line in "[a-zé🎉]{1,30}( [a-zé🎉]{1,30}){0,20}", limit in 64_usize..200) {
            let parts = split(&line, limit);
            prop_assert!(parts.iter().all(|part| part.len() <= limit));
            prop_assert_eq!(parts.concat().replace(' ', ""), line.replace(' ', ""));
        }
    }
}
