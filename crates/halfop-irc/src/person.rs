//! What the server and the program of someone else say about this person.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::client::{Client, Moment};
use crate::{Channel, Event, Member, Message};

/// The time after which the client asks the server again, because the answer is lost.
const PATIENCE: Duration = Duration::from_secs(10);

/// The answer of the server to [`Client::look_up`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "each of these facts is true or false by itself")]
pub struct Person {
    pub nick: String,
    /// Somebody has this nick at the moment.
    pub is_online: bool,
    pub account: Option<String>,
    /// The text of someone who is away.
    pub away: Option<String>,
    /// The user and the host, such as `~ada@example.org`.
    pub address: Option<String>,
    pub real_name: Option<String>,
    pub server: Option<String>,
    /// The person connects with TLS.
    pub is_encrypted: bool,
    /// The person works for the network.
    pub is_staff: bool,
    pub is_bot: bool,
}

/// The questions without an answer, by the folded form of the nick.
#[derive(Clone, Debug, Default)]
pub struct Questions {
    people: BTreeMap<String, (Instant, Person)>,
    programs: BTreeSet<String>,
}

impl Client {
    /// Asks the server about a person. The answer is [`Event::Person`].
    pub fn look_up(&mut self, nick: &str, now: Moment) {
        if !self.can_ask(nick) {
            return;
        }
        let folded = self.support.fold(nick);
        let asked = self.questions.people.get(&folded);
        if asked.is_some_and(|(start, _)| now.at.duration_since(*start) < PATIENCE) {
            return;
        }
        let person = Person { nick: nick.to_owned(), ..Person::default() };
        self.questions.people.insert(folded, (now.at, person));
        self.send(&Message::new("WHOIS", [nick]), now);
    }

    /// Asks the program of a person for its name. The answer is [`Event::Program`], or nothing at all.
    pub fn ask_program(&mut self, nick: &str, now: Moment) {
        if self.can_ask(nick) && self.questions.programs.insert(self.support.fold(nick)) {
            self.send(&Message::new("PRIVMSG", [nick, "\u{1}VERSION\u{1}"]), now);
        }
    }

    /// The channels in which this person is, with what is known of the person there.
    pub fn shared_channels(&self, nick: &str) -> Vec<(&Channel, &Member)> {
        let folded = self.support.fold(nick);
        let channels = self.channels.values();
        channels.filter_map(|channel| Some((channel, channel.members.get(&folded)?))).collect()
    }

    /// Whether this is one person. Any other text would ask for something else, or for several people.
    fn can_ask(&self, nick: &str) -> bool {
        self.is_online()
            && !nick.is_empty()
            && !nick.contains([' ', ',', '*', '?'])
            && !self.support.is_channel(nick)
    }

    /// Takes a part of an answer. The result is false if the client did not ask for it.
    pub(crate) fn hear_about(&mut self, number: u16, message: &Message) -> bool {
        let folded = self.support.fold(message.param(1));
        let Some((_, person)) = self.questions.people.get_mut(&folded) else { return false };
        match number {
            // The answer to an invitation has a nick at the same place.
            341 => return false,
            318 => {
                if let Some((_, person)) = self.questions.people.remove(&folded) {
                    self.event(Event::Person(person));
                }
            }
            // The end of the answer comes after it. A message on its way can have the same refusal.
            401 => {
                self.refuse_message(message.param(1), message.param(2));
            }
            200..=399 | 600..=699 => person.add(number, message),
            _ => return false,
        }
        true
    }

    pub(crate) fn hear_program(&mut self, nick: &str, text: &str) {
        if self.questions.programs.remove(&self.support.fold(nick)) {
            self.event(Event::Program { nick: nick.to_owned(), text: text.to_owned() });
        }
    }
}

impl Person {
    fn add(&mut self, number: u16, message: &Message) {
        let param =
            |place: usize| Some(message.param(place).to_owned()).filter(|it| !it.is_empty());
        match number {
            301 => self.away = Some(message.param(2).to_owned()),
            // An older service confirms only that the nick is the name of the account.
            307 if self.account.is_none() => self.account = param(1),
            311 => {
                self.is_online = true;
                message.param(1).clone_into(&mut self.nick);
                self.address = Some(format!("{}@{}", message.param(2), message.param(3)));
                self.real_name = param(5);
            }
            312 => self.server = param(2),
            313 => self.is_staff = true,
            330 => self.account = param(2),
            335 => self.is_bot = true,
            671 => self.is_encrypted = true,
            // The rest has no place on the card, such as the channels that the user cannot see.
            _ => {}
        }
    }
}
