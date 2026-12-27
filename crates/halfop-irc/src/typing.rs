//! Notices that someone writes a message, from the client tag `+typing` of the `IRCv3` specifications.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::client::{Client, Moment};
use crate::message::{Message, Tag};
use crate::{Event, Support, is_service};

const TAG: &str = "+typing";
/// The specification forbids more than one notice to a chat in this time.
///
/// After the same time without a letter, the user pauses. Others believe the last notice for twice as long, so they never
/// see a gap.
const PAUSE: Duration = Duration::from_secs(3);
/// A chat whose server refused a notice gets no other one for this time.
const REFUSED: Duration = Duration::from_secs(300);
/// The longest time until the server refuses a notice.
const ANSWER: Duration = Duration::from_secs(10);

/// What a person does with a message that is not sent yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typing {
    Active,
    /// The person wrote something, and stopped for a moment.
    Paused,
    /// The person deleted the text.
    Done,
}

impl Typing {
    const fn value(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Done => "done",
        }
    }

    fn read(value: &str) -> Option<Self> {
        [Self::Active, Self::Paused, Self::Done].into_iter().find(|typing| typing.value() == value)
    }

    /// How long the notice counts without another one.
    pub const fn time(self) -> Duration {
        match self {
            Self::Active => Duration::from_secs(6),
            Self::Paused => Duration::from_secs(30),
            Self::Done => Duration::ZERO,
        }
    }
}

/// The own notices of each chat, by the folded name of the chat.
#[derive(Clone, Debug, Default)]
pub struct OwnTyping(HashMap<String, Own>);

#[derive(Clone, Debug)]
struct Own {
    chat: String,
    /// When the last notice went out.
    sent: Instant,
    /// When the user wrote last.
    written: Instant,
    state: State,
}

/// What the others in a chat believe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Active,
    Paused,
    /// The text is gone, and the others hear of it as soon as the server may get another notice.
    Ends,
    /// Nobody waits for a message.
    Silent,
    /// The server refused the notice.
    Refused,
}

impl Own {
    /// When the next notice goes out without the user.
    fn next(&self) -> Option<Instant> {
        match self.state {
            State::Active => Some(self.written + PAUSE),
            State::Ends => Some(self.sent + PAUSE),
            State::Paused | State::Silent | State::Refused => None,
        }
    }

    /// When the server can get a new notice that the user writes.
    fn is_free(&self, now: Instant) -> bool {
        let pause = if self.state == State::Refused { REFUSED } else { PAUSE };
        now.duration_since(self.sent) >= pause
    }
}

impl OwnTyping {
    pub fn next(&self) -> Option<Instant> {
        self.0.values().filter_map(Own::next).min()
    }
}

impl Support {
    /// Whether the server passes a client tag on. The name has no plus sign.
    pub fn allows_tag(&self, name: &str) -> bool {
        let mut denied = self.denied_tags.iter().map(String::as_str);
        if denied.clone().any(|tag| tag == "*") {
            denied.any(|tag| tag.strip_prefix('-') == Some(name))
        } else {
            !denied.any(|tag| tag == name)
        }
    }
}

impl Client {
    /// Says in a chat that the user writes, or that the text is gone. Without support of the server, nothing happens.
    ///
    /// The caller can call this for each letter. The client itself notices a pause.
    pub fn set_typing(&mut self, chat: &str, is_active: bool, now: Moment) {
        // A service of the network is a program, and does not wait for a message.
        if is_service(chat) {
            return;
        }
        let folded = self.support.fold(chat);
        let known = self.typing.0.get_mut(&folded);
        if !is_active {
            // Only those who heard of the start need the end.
            if let Some(own) = known
                && matches!(own.state, State::Active | State::Paused)
            {
                own.state = State::Ends;
                self.continue_typing(now.at);
            }
            return;
        }
        if let Some(own) = known {
            own.written = now.at;
            if matches!(own.state, State::Paused | State::Ends) {
                own.state = State::Active;
            }
            if !own.is_free(now.at) {
                return;
            }
        }
        if self.send_typing(chat, Typing::Active, now.at) {
            let (chat, state) = (chat.to_owned(), State::Active);
            self.typing.0.insert(folded, Own { chat, sent: now.at, written: now.at, state });
        }
    }

    /// A message to this chat ends the notice for everyone.
    pub(crate) fn has_written(&mut self, chat: &str) {
        if let Some(own) = self.typing.0.get_mut(&self.support.fold(chat))
            && own.state != State::Refused
        {
            own.state = State::Silent;
        }
    }

    /// Sends what is due without a new letter: a pause, or the end.
    pub(crate) fn continue_typing(&mut self, now: Instant) {
        let mut due = Vec::new();
        for own in self.typing.0.values_mut() {
            if own.next().is_some_and(|next| next <= now) {
                let is_end = own.state == State::Ends;
                own.state = if is_end { State::Silent } else { State::Paused };
                own.sent = now;
                due.push((own.chat.clone(), if is_end { Typing::Done } else { Typing::Paused }));
            }
        }
        for (chat, typing) in due {
            self.send_typing(&chat, typing, now);
        }
    }

    /// The server refused something for a chat. The result is true if that was a notice, which the user never sees.
    pub(crate) fn refuse_typing(&mut self, code: u16, chat: &str) -> bool {
        if !matches!(code, 401 | 404 | 477 | 486 | 531 | 716) {
            return false;
        }
        let last_message = self.last_message(chat);
        let Some(own) = self.typing.0.get_mut(&self.support.fold(chat)) else { return false };
        let is_recent = self.heard.is_none_or(|heard| heard < own.sent + ANSWER);
        let is_notice = own.state != State::Refused
            && is_recent
            && last_message.is_none_or(|message| message < own.sent);
        if is_notice {
            own.state = State::Refused;
        }
        is_notice
    }

    /// Sends a notice only if no message has to wait for it.
    fn send_typing(&mut self, chat: &str, typing: Typing, now: Instant) -> bool {
        let is_able = self.is_online()
            && self.registration.has("message-tags")
            && self.support.allows_tag("typing");
        let can_go = is_able && self.outbox.take_spare(now);
        if can_go {
            let mut message = Message::new("TAGMSG", [chat]);
            message.tags.push(Tag { key: TAG.to_owned(), value: typing.value().to_owned() });
            self.send_now(&message);
        }
        can_go
    }

    /// Someone else writes, or no longer.
    pub(crate) fn handle_typing(&mut self, message: &Message) {
        let Some(typing) = message.tag(TAG).and_then(Typing::read) else { return };
        let (nick, target) = (message.from(), message.param(0));
        let (_, target) = self.support.split_signs(target);
        // A server returns the own notices, and can also repeat old ones.
        if nick.is_empty() || self.is_me(nick) || message.tag("batch").is_some() {
            return;
        }
        let chat = if self.support.is_channel(target) { target } else { nick };
        self.event(Event::Typing { chat: chat.to_owned(), nick: nick.to_owned(), typing });
    }
}
