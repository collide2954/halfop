//! Follows the messages of the user until the server has them.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::client::{Client, Moment};
use crate::message::Message;
use crate::{Event, Failure};

/// A server that returns each message does it within this time.
const PATIENCE: Duration = Duration::from_secs(60);
/// The number of sent messages that a refusal can still belong to.
const MOST_SENT: usize = 50;

/// How a message looks to others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Message,
    /// A line in the form "Ada waves".
    Action,
    /// A message that no program answers.
    Notice,
}

/// A message that the client got from its caller.
#[derive(Clone, Debug)]
pub(crate) struct Own {
    ticket: i64,
    /// The chat in the form that is equal for all its spellings.
    chat: String,
    text: String,
    /// When it went out. Without a time, it still waits.
    sent: Option<Instant>,
    /// The server returns no message, so the caller already knows that this one went out.
    is_done: bool,
}

/// The messages of the user, from the oldest to the newest.
#[derive(Clone, Debug, Default)]
pub(crate) struct Deliveries(VecDeque<Own>);

impl Deliveries {
    fn position(&self, is_it: impl Fn(&Own) -> bool) -> Option<usize> {
        self.0.iter().position(is_it)
    }

    /// When the oldest message without an answer runs out of time.
    pub fn next(&self) -> Option<Instant> {
        let open = self.0.iter().filter(|own| !own.is_done);
        open.filter_map(|own| own.sent).min().map(|sent| sent + PATIENCE)
    }
}

impl Client {
    /// Sends one message to a channel or a person. The ticket comes back in [`Event::Sent`] or
    /// [`Event::NotSent`]. [`Client::split`] cuts a text that is too long for one message.
    pub fn say(&mut self, ticket: i64, chat: &str, text: &str, form: Form, now: Moment) {
        self.deliveries.0.push_back(Own {
            ticket,
            chat: self.support.fold(chat),
            text: text.to_owned(),
            sent: None,
            is_done: false,
        });
        let action;
        let text = if form == Form::Action {
            action = format!("\u{1}ACTION {text}\u{1}");
            &action
        } else {
            text
        };
        self.has_written(chat);
        let command = if form == Form::Notice { "NOTICE" } else { "PRIVMSG" };
        self.push(Some(ticket), &Message::new(command, [chat, text]));
        self.flush(now.at);
    }

    /// Takes a message back that still waits. Afterwards, nothing more comes for its ticket.
    pub fn take_back(&mut self, ticket: i64) -> bool {
        let is_waiting = self.remove_waiting(ticket);
        if is_waiting {
            self.deliveries.0.retain(|own| own.ticket != ticket);
        }
        is_waiting
    }

    /// The message went out to the server.
    pub(crate) fn mark_sent(&mut self, ticket: i64, now: Instant) {
        let has_echo = self.registration.has("echo-message");
        let Some(place) = self.deliveries.position(|own| own.ticket == ticket) else { return };
        self.deliveries.0[place].sent = Some(now);
        if !has_echo {
            self.deliveries.0[place].is_done = true;
            self.event(Event::Sent { ticket, id: None });
            let done = self.deliveries.0.iter().filter(|own| own.is_done).count();
            if done > MOST_SENT
                && let Some(oldest) = self.deliveries.position(|own| own.is_done)
            {
                self.deliveries.0.remove(oldest);
            }
        }
    }

    /// The server returned a message of the user. The result is false if this client did not send it.
    pub(crate) fn confirm(&mut self, chat: &str, text: &str, id: Option<&str>) -> bool {
        let chat = self.support.fold(chat);
        let is_open = |own: &Own| own.sent.is_some() && !own.is_done && own.chat == chat;
        // A server can change a text, for example when a channel forbids colors.
        let place = self.deliveries.position(|own| is_open(own) && own.text == text);
        let Some(place) = place.or_else(|| self.deliveries.position(is_open)) else { return false };
        if let Some(own) = self.deliveries.0.remove(place) {
            self.event(Event::Sent { ticket: own.ticket, id: id.map(str::to_owned) });
        }
        true
    }

    /// The server refused a message to this chat. The result is false if there is none.
    pub(crate) fn refuse_message(&mut self, chat: &str, reason: &str) -> bool {
        let chat = self.support.fold(chat);
        let is_open = |own: &Own| own.sent.is_some() && !own.is_done && own.chat == chat;
        // Without a copy from the server, the refusal most likely belongs to the last message.
        let place = self
            .deliveries
            .position(is_open)
            .or_else(|| self.deliveries.0.iter().rposition(|own| own.is_done && own.chat == chat));
        let Some(own) = place.and_then(|place| self.deliveries.0.remove(place)) else {
            return false;
        };
        let failure = Failure::Refused(reason.to_owned());
        self.event(Event::NotSent { ticket: own.ticket, failure });
        true
    }

    /// When the last message to this chat went out, as far as the client still knows it.
    pub(crate) fn last_message(&self, chat: &str) -> Option<Instant> {
        let chat = self.support.fold(chat);
        self.deliveries.0.iter().filter(|own| own.chat == chat).filter_map(|own| own.sent).max()
    }

    pub(crate) fn check_deliveries(&mut self, now: Instant) {
        while let Some(place) = self.deliveries.position(|own| {
            !own.is_done && own.sent.is_some_and(|sent| now.duration_since(sent) >= PATIENCE)
        }) {
            if let Some(own) = self.deliveries.0.remove(place) {
                let failure = Failure::Unconfirmed;
                self.event(Event::NotSent { ticket: own.ticket, failure });
            }
        }
    }

    /// The connection ended.
    pub(crate) fn end_deliveries(&mut self) {
        for own in std::mem::take(&mut self.deliveries).0 {
            if own.is_done {
                continue;
            }
            let failure = if own.sent.is_some() { Failure::Unconfirmed } else { Failure::Unsent };
            self.event(Event::NotSent { ticket: own.ticket, failure });
        }
    }
}
