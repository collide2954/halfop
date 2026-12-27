//! Runs the commands of the user, and finds the place for the answers of the server.

use std::time::{Duration, Instant};

use halfop_irc::{Form, Moment, is_service};
use halfop_link::{Notice, Password};

use super::speech::is_person;
use super::{Hub, WindowId, server_line};
use crate::command::{self, Command};

/// The time that the server has for the first line of an answer, and for each further one.
const FIRST_TIME: Duration = Duration::from_secs(60);
const NEXT_TIME: Duration = Duration::from_secs(10);
/// The most lines of one answer. The list of all channels of a large network has thousands.
const MOST_LINES: u32 = 200;

/// The last command of the user that the server answers with texts.
#[derive(Debug)]
pub struct Question {
    /// Where the user typed the command.
    chat: String,
    end: Instant,
    /// The number of lines that the chat still takes.
    left: u32,
}

impl Hub {
    /// Sends a text, or runs a command.
    pub(super) fn run(
        &mut self,
        window: WindowId,
        index: usize,
        chat: &str,
        text: &str,
        is_plain: bool,
        now: Moment,
    ) -> Result<(), String> {
        let command = if is_plain {
            Command::Say(text)
        } else {
            command::parse(text).map_err(command::Wrong::text)?
        };
        let has_lines = matches!(
            command,
            Command::Say(_) | Command::Act(_) | Command::Message { .. } | Command::Notice { .. }
        );
        if !has_lines && text.trim_end().contains('\n') {
            return Err("This command has only one line".to_owned());
        }
        let support = self.networks[index].client.support();
        match command {
            Command::Say(text) => self.speak(window, index, chat, chat, text, Form::Message, now),
            Command::Act(text) => self.speak(window, index, chat, chat, text, Form::Action, now),
            Command::Message { to, .. } | Command::Notice { to, .. }
                if !support.is_valid_channel(to) && !is_person(to) =>
            {
                Err(format!("\"{to}\" is neither a channel nor one person"))
            }
            Command::Message { to, text } => {
                // The answer of a service belongs to the place of the question.
                let place = if is_service(to) { chat } else { to };
                self.speak(window, index, place, to, text, Form::Message, now)
            }
            Command::Notice { to, text } => {
                let place = if is_service(to) { chat } else { to };
                self.speak(window, index, place, to, text, Form::Notice, now)
            }
            Command::Join { channel, password } if channel.contains(',') => {
                let channels = channel.split(',').filter(|channel| !channel.is_empty());
                let channels: Vec<_> = channels.map(str::to_owned).collect();
                // The first password belongs to the first channel, and so on.
                for (channel, password) in
                    channels.iter().zip(password.iter().flat_map(|all| all.split(',')))
                {
                    if !password.is_empty()
                        && self.networks[index].client.channel(channel).is_none()
                    {
                        self.use_key(index, channel, Password(password.to_owned()));
                    }
                }
                self.join_all(window, index, channels, now);
                Ok(())
            }
            Command::Join { channel, password } => {
                let password = password.map(|password| Password(password.to_owned()));
                self.join(window, index, channel, password, now)
            }
            Command::Close(other) => self.close_chat(index, other.unwrap_or(chat), now),
            Command::List(search) => {
                let network = self.networks[index].settings.name.clone();
                let search = search.unwrap_or_default().to_owned();
                self.answer(window, Notice::ShowChannels { network, search });
                Ok(())
            }
            _ if !self.networks[index].client.is_online() => {
                Err("This works only while the network is connected".to_owned())
            }
            Command::Quit(reason) => {
                self.disconnect_by_hand(index, None, reason, now);
                Ok(())
            }
            Command::Away(text) => {
                self.ask(index, chat, now);
                self.leave(index, text, now);
                Ok(())
            }
            Command::Back => {
                self.ask(index, chat, now);
                self.come_back(index, now);
                Ok(())
            }
            command => {
                self.ask(index, chat, now);
                self.run_online(index, chat, command, now)?;
                self.take(index, now);
                Ok(())
            }
        }
    }

    /// The answer of the server belongs to the chat with the command.
    fn ask(&mut self, index: usize, chat: &str, now: Moment) {
        self.networks[index].question =
            Some(Question { chat: chat.to_owned(), end: now.at + FIRST_TIME, left: MOST_LINES });
    }

    /// Runs a command that only the server can do.
    fn run_online(
        &mut self,
        index: usize,
        chat: &str,
        command: Command<'_>,
        now: Moment,
    ) -> Result<(), String> {
        let network = &mut self.networks[index];
        let client = &mut network.client;
        let is_channel = client.support().is_channel(chat);
        let person = |nick: &str| {
            let is_right = is_person(nick);
            is_right.then_some(()).ok_or_else(|| format!("\"{nick}\" is not the nick of a person"))
        };
        match command {
            Command::Nick(nick) if !halfop_link::is_nick(nick) => {
                return Err("This nick has a character that IRC does not allow".to_owned());
            }
            Command::Nick(nick) => client.change_nick(nick, now),
            Command::WhoIs(nick) => {
                person(nick)?;
                client.who_is(nick, now);
            }
            Command::Invite { nick, channel } => {
                person(nick)?;
                let channel = channel.or(is_channel.then_some(chat));
                client.invite(nick, channel.ok_or("Name the channel after the nick")?, now);
            }
            Command::Raw(line) => client.send_raw(&line, now),
            Command::Mode(modes) => {
                let is_change = modes.is_empty() || modes.starts_with(['+', '-']);
                let target = if is_channel { chat } else { client.nick() };
                let target = if is_change { format!("{target} ") } else { String::new() };
                client.send_raw(format!("MODE {target}{modes}").trim_end(), now);
            }
            Command::Topic(_) if !is_channel => {
                return Err("Only a channel has a topic".to_owned());
            }
            _ if !is_channel => return Err("This works only in a channel".to_owned()),
            Command::Topic(topic) => client.change_topic(chat, topic, now),
            Command::Kick { nick, reason } => {
                person(nick)?;
                client.kick(chat, nick, reason, now);
            }
            Command::Ban { who, .. } if who.contains(char::is_whitespace) => {
                return Err("This command needs one person or one address".to_owned());
            }
            Command::Ban { who, is_set } => client.set_ban(chat, who, is_set, now),
            Command::Role { nicks, role, is_set } => {
                nicks.split_whitespace().try_for_each(person)?;
                for nick in nicks.split_whitespace() {
                    client.set_role(chat, nick, role, is_set, now);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Shows a text of the server where the user asked for it, else on the page of the network.
    pub(super) fn answered(&mut self, index: usize, mut text: String, now: Moment) {
        let mut place = String::new();
        let question = &mut self.networks[index].question;
        if let Some(question) = question.as_mut().filter(|question| question.end >= now.at) {
            question.end = now.at + NEXT_TIME;
            question.left = match question.left {
                0 => return,
                1 => {
                    "The answer goes on, but Halfop shows only its start".clone_into(&mut text);
                    0
                }
                left => left - 1,
            };
            place.clone_from(&question.chat);
        }
        let place = Some(place).filter(|place| self.chat_id(index, place).is_some());
        let line = server_line(text, now);
        self.line(index, &place.unwrap_or_default(), line, halfop_link::Kind::Server, now);
    }

    /// Where the user hears that the server refused something about a person without a chat.
    pub(super) fn place_of_refusal(&self, index: usize, name: &str) -> Option<String> {
        let network = &self.networks[index];
        let is_unknown =
            !network.client.support().is_channel(name) && self.chat_id(index, name).is_none();
        let question = network.question.as_ref().filter(|question| question.end >= self.now.at)?;
        is_unknown.then(|| question.chat.clone())
    }
}
