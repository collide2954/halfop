use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use jiff::{SignedDuration, Timestamp};

use crate::delivery::Deliveries;
use crate::list::{ListEnd, Request};
use crate::nickserv::ServiceLogin;
use crate::outbox::Outbox;
use crate::person::Questions;
use crate::presence::Watches;
use crate::registration::Registration;
use crate::typing::OwnTyping;
use crate::{CaseMapping, Channel, Event, Key, Lines, Message, Settings, Support};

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
    pub(crate) service_login: ServiceLogin,
    pub(crate) support: Support,
    pub(crate) nick: String,
    /// The user and the host of the client as others see them, such as `~ada@example.org`.
    pub(crate) address: Option<String>,
    /// The user is away, with this text.
    pub(crate) away: Option<String>,
    /// The next answer of the server about it belongs to a command of the user.
    pub(crate) wants_away_answer: bool,
    /// The channels of this connection by the folded form of their name.
    pub(crate) channels: BTreeMap<String, Channel>,
    /// The channels that the client joins after the next connection.
    pub(crate) wanted: Vec<String>,
    /// The channels that come before the other wanted ones.
    first: Vec<String>,
    /// The wanted channels that the user has not been in yet. A refusal ends the wish for them.
    pub(crate) new: Vec<String>,
    /// The wanted channels that did not let the user in on this connection.
    pub(crate) refused: Vec<String>,
    /// The passwords of channels.
    keys: Vec<(String, Key)>,
    /// The channels whose end the server has not confirmed.
    pub(crate) leaving: Vec<String>,
    pub(crate) deliveries: Deliveries,
    pub(crate) questions: Questions,
    pub(crate) watches: Watches,
    /// The kinds of the open batches by their reference.
    pub(crate) batches: HashMap<String, String>,
    pub(crate) output: VecDeque<Output>,
    /// The clock of the server is ahead of the clock of the caller by this time.
    pub(crate) clock_error: SignedDuration,
    /// The connection has TLS.
    pub(crate) is_encrypted: bool,
    /// The client closed the connection, so the rest from the server does not matter.
    is_over: bool,
    lines: Lines,
    pub(crate) outbox: Outbox,
    pub(crate) typing: OwnTyping,
    /// The list of all channels that the user has asked for.
    pub(crate) list: Option<Request>,
    pub(crate) heard: Option<Instant>,
    asked: Option<Instant>,
}

impl Client {
    pub fn new(settings: Settings) -> Self {
        Self {
            nick: settings.nick.clone(),
            wanted: settings.channels.clone(),
            first: Vec::new(),
            new: Vec::new(),
            refused: Vec::new(),
            keys: Vec::new(),
            leaving: Vec::new(),
            deliveries: Deliveries::default(),
            questions: Questions::default(),
            watches: Watches::default(),
            settings,
            registration: Registration::default(),
            service_login: ServiceLogin::default(),
            support: Support::default(),
            address: None,
            away: None,
            wants_away_answer: false,
            channels: BTreeMap::new(),
            batches: HashMap::new(),
            output: VecDeque::new(),
            clock_error: SignedDuration::ZERO,
            is_encrypted: false,
            is_over: false,
            lines: Lines::default(),
            outbox: Outbox::default(),
            typing: OwnTyping::default(),
            list: None,
            heard: None,
            asked: None,
        }
    }

    /// The next output. The caller takes all of them after each input.
    pub fn poll(&mut self) -> Option<Output> {
        self.output.pop_front()
    }

    /// Changes the identity for the next connection. The wanted channels stay.
    pub fn set_settings(&mut self, settings: Settings) {
        if !self.is_online() {
            self.nick.clone_from(&settings.nick);
        }
        self.settings = settings;
    }

    /// Takes the rule for equal names from an earlier connection, until the server names it again.
    pub fn assume(&mut self, case_mapping: CaseMapping) {
        self.support.case_mapping = case_mapping;
    }

    /// Starts on a new connection.
    pub fn open(&mut self, is_encrypted: bool, now: Moment) {
        self.reset();
        self.is_encrypted = is_encrypted;
        self.heard = Some(now.at);
        self.register();
    }

    /// The connection ended.
    pub fn closed(&mut self) {
        let channels: Vec<_> = self.channels.values().map(|channel| channel.name.clone()).collect();
        self.end_deliveries();
        self.end_list(ListEnd::Silent);
        self.reset();
        for channel in channels {
            self.event(Event::Left { channel });
        }
    }

    fn reset(&mut self) {
        self.registration = Registration::default();
        self.service_login = ServiceLogin::default();
        // The names in the program that uses the client still follow the rule of this server.
        self.support = Support {
            case_mapping: self.support.case_mapping,
            channel_types: std::mem::take(&mut self.support.channel_types),
            ..Support::default()
        };
        self.nick = self.settings.nick.clone();
        self.address = None;
        self.channels.clear();
        self.refused.clear();
        self.leaving.clear();
        self.batches.clear();
        self.questions = Questions::default();
        self.watches.reset();
        self.clock_error = SignedDuration::ZERO;
        self.is_over = false;
        self.lines.clear();
        self.outbox = Outbox::default();
        self.typing = OwnTyping::default();
        self.list = None;
        self.heard = None;
        self.asked = None;
    }

    pub fn receive(&mut self, bytes: &[u8], now: Moment) {
        self.heard = Some(now.at);
        self.asked = None;
        self.lines.push(bytes);
        while !self.is_over
            && let Some(line) = self.lines.next_line()
        {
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
        self.check_deliveries(now.at);
        self.check_nickserv(now.at);
        self.continue_typing(now.at);
        self.check_list(now.at);
        if let Some(asked) = self.asked {
            if now.at.duration_since(asked) >= PATIENCE {
                self.asked = None;
                self.heard = None;
                self.close();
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
        let others = [
            self.outbox.next(),
            self.deliveries.next(),
            self.service_login.next_tick(),
            self.typing.next(),
            self.list_limit(),
        ];
        others.into_iter().chain([quiet]).flatten().min()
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

    /// Whether a message without an account comes from someone without one.
    pub fn has_account_tags(&self) -> bool {
        self.registration.has("account-tag")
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

    /// Whether the client is on its way into a channel, or will be with the next connection.
    pub fn is_joining(&self, channel: &str) -> bool {
        self.wants(channel)
            && self.channel(channel).is_none()
            && !self.refused.iter().any(|other| self.support.is_same(other, channel))
    }

    pub fn join(&mut self, channel: &str, now: Moment) {
        if !self.wants(channel) {
            self.wanted.push(channel.to_owned());
            self.new.push(channel.to_owned());
        }
        self.has_left(channel);
        let support = &self.support;
        self.refused.retain(|other| !support.is_same(other, channel));
        if self.is_online() {
            let key = self.key(channel).map(|Key(key)| key.as_str());
            let message = Message::new("JOIN", [Some(channel), key].into_iter().flatten());
            self.send(&message, now);
        }
    }

    /// Joins many channels as fast as the server allows, after everything else that waits.
    pub fn join_all(&mut self, channels: Vec<String>, now: Moment) {
        for channel in &channels {
            if !self.wants(channel) {
                self.wanted.push(channel.clone());
                self.new.push(channel.clone());
            }
            self.has_left(channel);
            let support = &self.support;
            self.refused.retain(|other| !support.is_same(other, channel));
        }
        if self.is_online() {
            self.join_later(channels, now);
        }
    }

    /// Sets the password for a channel, or removes it.
    pub fn set_key(&mut self, channel: &str, key: Option<Key>) {
        let support = &self.support;
        self.keys.retain(|(other, _)| !support.is_same(other, channel));
        self.keys.extend(key.map(|key| (channel.to_owned(), key)));
    }

    /// The password that the client uses for a channel.
    pub fn key(&self, channel: &str) -> Option<&Key> {
        self.keys.iter().find(|(other, _)| self.support.is_same(other, channel)).map(|(_, key)| key)
    }

    pub fn leave(&mut self, channel: &str, now: Moment) {
        let was_wanted = self.wants(channel);
        self.forget(channel);
        let support = &self.support;
        let is_waiting = self.outbox.remove_join(|other| support.is_same(other, channel));
        // The answer to a JOIN can still be on its way.
        let can_be_in = was_wanted && self.is_online() && !is_waiting;
        if can_be_in || self.channel(channel).is_some() {
            self.leaving.push(channel.to_owned());
            self.send(&Message::new("PART", [channel]), now);
        }
    }

    /// The server handled the end of a channel. The result is false if the client did not wait for it.
    pub(crate) fn has_left(&mut self, channel: &str) -> bool {
        let count = self.leaving.len();
        let support = &self.support;
        self.leaving.retain(|other| !support.is_same(other, channel));
        self.leaving.len() < count
    }

    pub fn change_nick(&mut self, nick: &str, now: Moment) {
        self.send(&Message::new("NICK", [nick]), now);
    }

    pub fn change_topic(&mut self, channel: &str, topic: &str, now: Moment) {
        self.send(&Message::new("TOPIC", [channel, topic]), now);
    }

    /// Says goodbye. The server then closes the connection.
    pub fn quit(&mut self, reason: Option<&str>) {
        self.send_now(&Message::new("QUIT", reason));
    }

    /// The bytes that the server does not cut from a message, for its text and the name of its chat together.
    pub fn room(&self) -> usize {
        // Without its own address, the client assumes the longest one.
        let address = self.address.as_ref().map_or(10 + 1 + 63, String::len);
        let frame = ":! PRIVMSG  :\r\n".len() + self.nick.len() + address;
        self.support.line_length.saturating_sub(frame)
    }

    pub fn wants(&self, channel: &str) -> bool {
        self.wanted.iter().any(|other| self.support.is_same(other, channel))
    }

    pub(crate) fn forget(&mut self, channel: &str) {
        let support = &self.support;
        for list in [&mut self.wanted, &mut self.new, &mut self.refused] {
            list.retain(|other| !support.is_same(other, channel));
        }
    }

    pub(crate) fn event(&mut self, event: Event) {
        self.output.push_back(Output::Event(event));
    }

    /// Sends a command within the limit of the server.
    pub(crate) fn send(&mut self, message: &Message, now: Moment) {
        self.push(None, message);
        self.flush(now.at);
    }

    pub(crate) fn push(&mut self, ticket: Option<i64>, message: &Message) {
        self.outbox.push(ticket, message.to_string());
    }

    pub(crate) fn push_line(&mut self, line: String) {
        self.outbox.push(None, line);
    }

    /// Answers someone else, but not too often.
    pub(crate) fn answer(&mut self, message: &Message, now: Moment) {
        self.outbox.push_answer(message.to_string(), now.at);
        self.flush(now.at);
    }

    /// Sets the channels that the client joins before the others, because a server takes only a few at a time.
    pub fn join_first(&mut self, channels: Vec<String>) {
        self.first = channels;
    }

    /// Joins channels once the user has nothing to send.
    pub(crate) fn join_later(&mut self, mut channels: Vec<String>, now: Moment) {
        channels.sort_by_cached_key(|channel| {
            let is_same = |other: &String| self.support.is_same(other, channel);
            self.first.iter().position(is_same).unwrap_or(usize::MAX)
        });
        self.outbox.most_joins = self.support.most_joins;
        for channel in channels {
            let key = self.key(&channel).cloned();
            self.outbox.push_join(channel, key);
        }
        self.flush(now.at);
    }

    /// Ends the connection from this side.
    pub(crate) fn close(&mut self) {
        self.is_over = true;
        self.output.push_back(Output::Close);
    }

    pub(crate) fn remove_waiting(&mut self, ticket: i64) -> bool {
        self.outbox.remove(ticket)
    }

    /// Sends a message before all that wait.
    pub(crate) fn send_now(&mut self, message: &Message) {
        self.output.push_back(Output::Send(format!("{message}\r\n").into_bytes()));
    }

    pub(crate) fn flush(&mut self, now: Instant) {
        while let Some(entry) = self.outbox.pop(now) {
            self.output.push_back(Output::Send(format!("{}\r\n", entry.line).into_bytes()));
            if let Some(ticket) = entry.ticket {
                self.mark_sent(ticket, now);
            }
        }
    }
}
