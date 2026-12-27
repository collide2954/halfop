//! Follows the messages of the user until the network has them.

use std::time::{Duration, Instant};

use halfop_irc::{Failure, Moment, is_service};
use halfop_link::{Delivery, Kind, Line, Notice, State};

use super::{Hub, Talk, WindowId};
use crate::command::{self, Command};
use crate::store::NewLine;

/// The limits for one text of the user.
const LONGEST_TEXT: usize = 64 * 1024;
const MOST_MESSAGES: usize = 500;
/// The number of sent messages that the server can still refuse.
const MOST_SENT: usize = 50;
/// The time that a message waits for its network or its channel. Later, it could land in another
/// conversation, so the user decides.
const WAITING_TIME: Duration = Duration::from_secs(60);

/// A message that the server does not have yet, or did not take.
#[derive(Debug)]
pub struct Outgoing {
    /// The line in the history. The client knows the message by the same number.
    line: i64,
    /// The chat that shows the line.
    place: String,
    to: String,
    text: String,
    is_action: bool,
    step: Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The network or the channel is not there yet.
    Waits { since: Instant },
    /// The client sends it, or expects an answer from the server.
    Sends,
    /// The user decides.
    Failed,
}

/// A name that no person has, such as a list of names or a name with a sign of a channel.
fn is_person(name: &str) -> bool {
    let is_wrong = |letter: char| ",*?!@ ".contains(letter) || letter.is_control();
    let starts_wrong = |first: char| "#&:=$+%~-".contains(first) || first.is_ascii_digit();
    !name.is_empty() && !name.starts_with(starts_wrong) && !name.contains(is_wrong)
}

impl Hub {
    /// Sends a text or runs a command. A text without an effect goes back to the window.
    pub(super) fn say(
        &mut self,
        window: WindowId,
        index: usize,
        chat: &str,
        text: &str,
        is_plain: bool,
        now: Moment,
    ) {
        if let Err(reason) = self.run(window, index, chat, text, is_plain, now) {
            self.return_text(window, index, chat, text.to_owned(), reason);
        }
    }

    fn return_text(
        &mut self,
        window: WindowId,
        index: usize,
        chat: &str,
        text: String,
        reason: String,
    ) {
        let network = self.networks[index].settings.name.clone();
        self.answer(window, Notice::Returned { network, chat: chat.to_owned(), text, reason });
    }

    fn run(
        &mut self,
        window: WindowId,
        index: usize,
        chat: &str,
        text: &str,
        is_plain: bool,
        now: Moment,
    ) -> Result<(), String> {
        if text.len() > LONGEST_TEXT {
            return Err("This text is too long for a chat".to_owned());
        }
        let command = if is_plain {
            Command::Say(text)
        } else {
            command::parse(text).map_err(command::Wrong::text)?
        };
        let client = &mut self.networks[index].client;
        let offline = || Err("This works only while the network is connected".to_owned());
        match command {
            Command::Say(text) => self.speak(window, index, chat, chat, text, false, now),
            Command::Act(text) => self.speak(window, index, chat, chat, text, true, now),
            Command::Message { to, text } => {
                if !client.support().is_valid_channel(to) && !is_person(to) {
                    return Err(format!("\"{to}\" is neither a channel nor one person"));
                }
                // The answer of a service belongs to the place of the question.
                let place = if is_service(to) { chat } else { to };
                self.speak(window, index, place, to, text, false, now)
            }
            Command::Join(channel) => self.join(window, index, channel, now),
            Command::Close(other) => self.close_chat(index, other.unwrap_or(chat), now),
            Command::Nick(nick) if !halfop_link::is_nick(nick) => {
                Err("This nick has a character that IRC does not allow".to_owned())
            }
            Command::Topic(_) if !client.support().is_channel(chat) => {
                Err("Only a channel has a topic".to_owned())
            }
            Command::Nick(_) | Command::Topic(_) if !client.is_online() => offline(),
            Command::Nick(nick) => {
                client.change_nick(nick, now);
                self.take(index, now);
                Ok(())
            }
            Command::Topic(topic) => {
                client.change_topic(chat, topic, now);
                self.take(index, now);
                Ok(())
            }
        }
    }

    /// Adds the messages of a text to a chat, and sends them as soon as the network takes them.
    #[expect(clippy::too_many_arguments, reason = "each of them is a part of the message")]
    fn speak(
        &mut self,
        window: WindowId,
        index: usize,
        place: &str,
        to: &str,
        text: &str,
        is_action: bool,
        now: Moment,
    ) -> Result<(), String> {
        let network = &mut self.networks[index];
        if to.is_empty() {
            return Err("Only commands work on the page of a network".to_owned());
        }
        if matches!(network.state, State::Offline | State::Refused { .. }) {
            return Err("Not sent, because the network is not connected".to_owned());
        }
        let client = &network.client;
        if client.support().is_channel(to) && client.channel(to).is_none() && !client.is_joining(to)
        {
            return Err("Not sent, because you are not in this channel".to_owned());
        }
        let parts = client.split(to, text, is_action);
        if parts.len() > MOST_MESSAGES {
            return Err(format!("This text needs {} messages, which is too many", parts.len()));
        }
        if is_service(to) {
            let service = client.support().fold(to);
            network.talk = Some(Talk { service, chat: place.to_owned(), start: now.at });
        }
        for (number, part) in parts.iter().enumerate() {
            if let Err(error) = self.add_own(index, place, to, part, is_action, now) {
                let reason = self.failure(&error);
                if number == 0 {
                    return Err(reason);
                }
                self.return_text(window, index, place, parts[number..].join("\n"), reason);
                break;
            }
        }
        self.send_waiting(index, now);
        Ok(())
    }

    fn add_own(
        &mut self,
        index: usize,
        place: &str,
        to: &str,
        text: &str,
        is_action: bool,
        now: Moment,
    ) -> rusqlite::Result<()> {
        let chat = self.open_chat(index, place)?;
        let network = &mut self.networks[index];
        let state = &mut network.chats[chat];
        let command;
        let (kind, shown) = if is_service(to) {
            // The line says that only the service got it.
            command = format!("/msg {to} {}", command::without_secrets(to, text));
            (Kind::Service, command.as_str())
        } else {
            (if is_action { Kind::Action } else { Kind::Message }, text)
        };
        let line = NewLine {
            time: state.place_in_time(now.time.as_millisecond(), false, now),
            nick: network.client.nick(),
            account: None,
            kind,
            text: shown,
            is_own: true,
            is_mention: false,
            message: None,
            delivery: Delivery::Waiting,
        };
        let Some(line) = self.store.add_line(state.id, &line)? else { return Ok(()) };
        state.last_line = line.id;
        state.last_time = line.time;
        let place = state.chat.name.clone();
        network.outgoing.push(Outgoing {
            line: line.id,
            place: place.clone(),
            to: to.to_owned(),
            text: text.to_owned(),
            is_action,
            step: Step::Waits { since: now.at },
        });
        let network = network.settings.name.clone();
        self.tell(Notice::Line { network, chat: place, line });
        Ok(())
    }

    /// Gives the messages to the client whose network and channel are there.
    pub(super) fn send_waiting(&mut self, index: usize, now: Moment) {
        let network = &mut self.networks[index];
        if !network.client.is_online() {
            return;
        }
        for own in &mut network.outgoing {
            let client = &mut network.client;
            let is_there =
                !client.support().is_channel(&own.to) || client.channel(&own.to).is_some();
            if matches!(own.step, Step::Waits { .. }) && is_there {
                own.step = Step::Sends;
                client.say(own.line, &own.to, &own.text, own.is_action, now);
            }
        }
        self.take(index, now);
    }

    /// The server has a message, although it can still refuse it.
    pub(super) fn sent(&mut self, index: usize, line: i64, id: Option<&str>) {
        let network = &mut self.networks[index];
        if let Some(place) = network.outgoing.iter().position(|own| own.line == line) {
            let own = network.outgoing.remove(place);
            let place = own.place.clone();
            if network.sent.len() == MOST_SENT {
                network.sent.pop_front();
            }
            network.sent.push_back(own);
            self.set_delivery(index, &place, line, &Delivery::Sent, id);
        }
    }

    /// The server did not confirm a message. One that never went out waits again.
    pub(super) fn not_sent(&mut self, index: usize, line: i64, failure: Failure, now: Moment) {
        let network = &mut self.networks[index];
        if let Some(place) = network.sent.iter().position(|own| own.line == line) {
            network.outgoing.extend(network.sent.remove(place));
        }
        let Some(own) = network.outgoing.iter_mut().find(|own| own.line == line) else { return };
        let delivery = match failure {
            Failure::Unsent => {
                own.step = Step::Waits { since: now.at };
                return;
            }
            Failure::Unconfirmed => Delivery::Unconfirmed,
            Failure::Refused(reason) => Delivery::Failed { reason },
        };
        tracing::info!("{}: a message did not arrive", network.settings.name);
        own.step = Step::Failed;
        let place = own.place.clone();
        self.set_delivery(index, &place, line, &delivery, None);
    }

    /// Whether the server returned a message after the client had given up on it.
    pub(super) fn is_late_copy(
        &mut self,
        index: usize,
        chat: &str,
        line: &halfop_irc::Line,
    ) -> bool {
        let network = &self.networks[index];
        let support = network.client.support();
        let own = network.outgoing.iter().find(|own| {
            own.step == Step::Failed && own.text == line.text && support.is_same(&own.to, chat)
        });
        let Some(ticket) = own.filter(|_| line.is_own).map(|own| own.line) else { return false };
        self.sent(index, ticket, line.id.as_deref());
        true
    }

    fn set_delivery(
        &mut self,
        index: usize,
        place: &str,
        line: i64,
        delivery: &Delivery,
        id: Option<&str>,
    ) {
        match self.store.set_delivery(line, delivery, id) {
            Ok(Some(line)) => {
                let network = self.networks[index].settings.name.clone();
                self.tell(Notice::LineChanged { network, chat: place.to_owned(), line });
            }
            Ok(None) => {}
            Err(error) => self.store_failed(&error),
        }
    }

    /// Ends the wait of the messages that fit, for example because the network is offline now.
    fn fail_if(&mut self, index: usize, reason: &str, fits: impl Fn(&Outgoing, &Hub) -> bool) {
        let mut failed = Vec::new();
        for place in 0..self.networks[index].outgoing.len() {
            let own = &self.networks[index].outgoing[place];
            if matches!(own.step, Step::Waits { .. }) && fits(own, self) {
                failed.push((own.line, own.place.clone()));
                self.networks[index].outgoing[place].step = Step::Failed;
            }
        }
        for (line, place) in failed {
            let delivery = Delivery::Failed { reason: reason.to_owned() };
            self.set_delivery(index, &place, line, &delivery, None);
        }
    }

    pub(super) fn fail_waiting(&mut self, index: usize, reason: &str) {
        self.fail_if(index, reason, |_, _| true);
    }

    /// The server does not let the user into a channel, so nothing can go there.
    pub(super) fn fail_channel(&mut self, index: usize, channel: &str, reason: &str) {
        let client = &self.networks[index].client;
        if client.channel(channel).is_some() || client.is_joining(channel) {
            return;
        }
        self.fail_if(index, reason, |own, hub| {
            hub.networks[index].client.support().is_same(&own.to, channel)
        });
    }

    /// Ends the wait of the messages whose time is over.
    pub(super) fn fail_late(&mut self, index: usize, now: Moment) {
        let reason = if self.networks[index].client.is_online() {
            "You were not in this channel"
        } else {
            "The network was not connected"
        };
        self.fail_if(index, reason, |own, _| own.end().is_some_and(|end| end <= now.at));
    }

    /// Sends a failed message again, as a new line at the end of the chat.
    pub(super) fn send_again(
        &mut self,
        window: WindowId,
        index: usize,
        chat: &str,
        line: i64,
        now: Moment,
    ) {
        let known = self.networks[index].outgoing.iter().find(|own| own.line == line);
        let result = if let Some(own) = known {
            if own.step != Step::Failed {
                return;
            }
            let (place, to, text) = (own.place.clone(), own.to.clone(), own.text.clone());
            self.speak(window, index, &place, &to, &text, own.is_action, now)
        } else {
            match self.failed_line(index, chat, line) {
                Some(Line { kind: Kind::Service, .. }) => {
                    Err("Type this command again, because Halfop did not keep all of it".to_owned())
                }
                Some(Line { kind, text, .. }) => {
                    let is_action = kind == Kind::Action;
                    self.speak(window, index, chat, chat, &text, is_action, now)
                }
                None => return,
            }
        };
        match result {
            Ok(()) => self.remove_line(index, chat, line),
            Err(reason) => {
                let network = self.networks[index].settings.name.clone();
                self.problem(Some(window), Some(&network), Some(chat), reason);
            }
        }
    }

    /// Removes a message that the server never got.
    pub(super) fn discard(&mut self, index: usize, chat: &str, line: i64) {
        let network = &mut self.networks[index];
        let known = network.outgoing.iter().find(|own| own.line == line);
        let can_go = match known.map(|own| own.step) {
            Some(Step::Sends) => network.client.take_back(line),
            Some(Step::Waits { .. } | Step::Failed) => true,
            None => self.failed_line(index, chat, line).is_some(),
        };
        if can_go {
            self.remove_line(index, chat, line);
        }
    }

    /// Removes all messages of a chat that still wait.
    pub(super) fn stop_sending(&mut self, index: usize, chat: &str) {
        for line in self.take_back(index, chat) {
            self.remove_line(index, chat, line);
        }
    }

    /// The user closed a chat. Its messages do not go out later, but they stay in the history.
    pub(super) fn forget_outgoing(&mut self, index: usize, chat: &str) {
        for line in self.take_back(index, chat) {
            let reason = "You closed the chat before this message was sent".to_owned();
            self.set_delivery(index, chat, line, &Delivery::Failed { reason }, None);
        }
        let network = &mut self.networks[index];
        let support = network.client.support();
        network
            .outgoing
            .retain(|own| own.step == Step::Sends || !support.is_same(&own.place, chat));
    }

    /// Stops the messages of a chat that still wait, and returns their lines.
    fn take_back(&mut self, index: usize, chat: &str) -> Vec<i64> {
        let network = &mut self.networks[index];
        let client = &mut network.client;
        let taken = network.outgoing.extract_if(.., |own| {
            client.support().is_same(&own.place, chat)
                && match own.step {
                    Step::Waits { .. } => true,
                    Step::Sends => client.take_back(own.line),
                    Step::Failed => false,
                }
        });
        taken.map(|own| own.line).collect()
    }

    /// A failed line from an earlier run of the background part.
    fn failed_line(&mut self, index: usize, chat: &str, line: i64) -> Option<Line> {
        let id = self.chat_id(index, chat)?;
        match self.store.line(id, line) {
            Ok(line) => {
                let is_failed = |line: &Line| {
                    matches!(line.delivery, Delivery::Failed { .. } | Delivery::Unconfirmed)
                };
                line.filter(|line| line.is_own && is_failed(line))
            }
            Err(error) => {
                self.store_failed(&error);
                None
            }
        }
    }

    fn remove_line(&mut self, index: usize, chat: &str, line: i64) {
        let network = &mut self.networks[index];
        network.outgoing.retain(|own| own.line != line);
        let network = network.settings.name.clone();
        match self.store.delete_line(line) {
            Ok(()) => self.tell(Notice::LineRemoved { network, chat: chat.to_owned(), line }),
            Err(error) => self.store_failed(&error),
        }
    }
}

impl Outgoing {
    /// When the message no longer waits.
    pub fn end(&self) -> Option<Instant> {
        match self.step {
            Step::Waits { since } => Some(since + WAITING_TIME),
            Step::Sends | Step::Failed => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_has_one_plain_name() {
        for name in ["ben", "[ben]", "`ben-2", "ж"] {
            assert!(is_person(name), "{name}");
        }
        for name in ["", "a,b", "=", ":ben", "*", "ben!b@home", "@ben", "$$*", "2ben", "#rust"] {
            assert!(!is_person(name), "{name}");
        }
    }
}
