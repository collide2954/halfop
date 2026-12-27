//! The changes that each message of the server makes.

use jiff::Timestamp;

use crate::channel::{Channel, Member};
use crate::client::{Client, Moment};
use crate::service::{is_from_service, is_service};
use crate::{Event, Kind, Line, Message};

impl Client {
    pub(crate) fn handle(&mut self, message: &Message, now: Moment) {
        match message.command.as_str() {
            "PING" => {
                let token = message.param(0);
                self.send_now(&Message::new("PONG", [token]));
            }
            "CAP" => self.handle_cap(message),
            "AUTHENTICATE" => self.handle_authenticate(message),
            "903" | "907" => self.finish_login(),
            "902" | "904" | "905" | "906" if !self.is_online() => {
                self.refuse_login(message.command.parse().ok(), last(message));
            }
            "001" => self.handle_welcome(message),
            "005" => self.handle_support(message),
            "376" | "422" => self.finish_registration(now),
            "432" | "433" | "436" | "437" => self.handle_refused_nick(message),
            "BATCH" => self.handle_batch(message),
            "JOIN" => self.handle_join(message, now),
            "PART" => self.handle_part(message, now),
            "KICK" => self.handle_kick(message, now),
            "QUIT" => self.handle_quit(message, now),
            "NICK" => self.handle_nick(message, now),
            "MODE" => self.handle_mode(message, now),
            "TOPIC" => self.handle_topic(message, now),
            "331" => self.set_topic(message.param(1), ""),
            "332" => self.set_topic(message.param(1), message.param(2)),
            "353" => self.handle_names(message),
            "366" => self.handle_end_of_names(message),
            "AWAY" => self.each_member(message, |member| {
                member.is_away = !message.params.is_empty();
            }),
            "ACCOUNT" => self.each_member(message, |member| {
                member.account = account(message.param(0));
            }),
            "PRIVMSG" | "NOTICE" => self.handle_text(message, now),
            "ERROR" => self.event(Event::Server { text: last(message).to_owned() }),
            "FAIL" | "WARN" | "NOTE" => {
                self.event(Event::Server { text: last(message).to_owned() });
            }
            command => self.handle_numeric(command, message),
        }
    }

    fn handle_welcome(&mut self, message: &Message) {
        message.param(0).clone_into(&mut self.nick);
        self.registration.is_done = true;
        self.event(Event::Online { nick: self.nick.clone() });
        self.event(Event::Server { text: last(message).to_owned() });
    }

    fn handle_support(&mut self, message: &Message) {
        let end = message.params.len().saturating_sub(1);
        let before = self.support.network.clone();
        self.support.read(message.params.iter().take(end).skip(1).map(String::as_str));
        if let Some(name) =
            self.support.network.clone().filter(|name| Some(name) != before.as_ref())
        {
            self.event(Event::Network { name });
        }
    }

    fn finish_registration(&mut self, now: Moment) {
        // The end of the message of the day can come again later, after a request for it.
        if !self.channels.is_empty() {
            return;
        }
        for channel in self.wanted.clone() {
            self.send(&Message::new("JOIN", [channel]), now);
        }
    }

    fn handle_refused_nick(&mut self, message: &Message) {
        if self.is_online() {
            self.event(Event::Server { text: format!("{}: {}", message.param(1), last(message)) });
        } else {
            self.take_next_nick();
        }
    }

    fn handle_batch(&mut self, message: &Message) {
        let reference = message.param(0);
        if let Some(name) = reference.strip_prefix('+') {
            self.batches.insert(name.to_owned(), message.param(1).to_owned());
        } else if let Some(name) = reference.strip_prefix('-') {
            self.batches.remove(name);
        }
    }

    fn handle_join(&mut self, message: &Message, now: Moment) {
        let (nick, name) = (message.from(), message.param(0));
        if self.is_me(nick) {
            if let Some(source) = &message.source
                && let (Some(user), Some(host)) = (&source.user, &source.host)
            {
                self.address = Some(format!("{user}@{host}"));
            }
            self.want(name);
            self.channels.insert(self.support.fold(name), Channel::new(name));
            self.event(Event::Joined { channel: name.to_owned() });
        }
        let folded = self.support.fold(nick);
        let mut member = Member::new(nick);
        // The extension `extended-join` adds the account.
        member.account = message.params.get(1).and_then(|name| account(name));
        let Some(channel) = self.channels.get_mut(&self.support.fold(name)) else { return };
        channel.members.insert(folded, member);
        self.event(Event::Members { channel: name.to_owned() });
        self.show(name, message, Kind::Join, String::new(), now);
    }

    fn handle_part(&mut self, message: &Message, now: Moment) {
        let (nick, name) = (message.from(), message.param(0));
        self.show(name, message, Kind::Leave, message.param(1).to_owned(), now);
        self.remove(nick, name);
    }

    fn handle_kick(&mut self, message: &Message, now: Moment) {
        let (name, who) = (message.param(0), message.param(1));
        let kind = Kind::Kick { who: who.to_owned() };
        self.show(name, message, kind, message.param(2).to_owned(), now);
        if self.is_me(who) {
            // The user decides about a return.
            self.forget(name);
        }
        self.remove(who, name);
    }

    fn remove(&mut self, nick: &str, name: &str) {
        let folded = self.support.fold(name);
        if self.is_me(nick) {
            if self.channels.remove(&folded).is_some() {
                self.event(Event::Left { channel: name.to_owned() });
            }
        } else if let Some(channel) = self.channels.get_mut(&folded) {
            channel.members.remove(&self.support.fold(nick));
            self.event(Event::Members { channel: name.to_owned() });
        }
    }

    fn handle_quit(&mut self, message: &Message, now: Moment) {
        let folded = self.support.fold(message.from());
        for name in self.shared(&folded) {
            self.show(&name, message, Kind::Quit, message.param(0).to_owned(), now);
            self.remove(message.from(), &name);
        }
    }

    fn handle_nick(&mut self, message: &Message, now: Moment) {
        let (old, new) = (self.support.fold(message.from()), message.param(0));
        let is_me = self.is_me(message.from());
        for name in self.shared(&old) {
            self.show(&name, message, Kind::Nick, new.to_owned(), now);
            if let Some(channel) = self.channels.get_mut(&self.support.fold(&name))
                && let Some(mut member) = channel.members.remove(&old)
            {
                new.clone_into(&mut member.nick);
                channel.members.insert(self.support.fold(new), member);
            }
            self.event(Event::Members { channel: name });
        }
        if is_me {
            new.clone_into(&mut self.nick);
            self.event(Event::Nick { nick: new.to_owned() });
        }
    }

    fn handle_mode(&mut self, message: &Message, now: Moment) {
        let name = message.param(0);
        if !self.support.is_channel(name) {
            return;
        }
        self.show(name, message, Kind::Mode, message.params[1..].join(" "), now);
        let mut params = message.params.iter().skip(2);
        let mut is_set = true;
        let mut has_changed = false;
        for mode in message.param(1).chars() {
            match mode {
                '+' => is_set = true,
                '-' => is_set = false,
                _ => {
                    if let Some(sign) = self.support.sign(mode) {
                        let Some(nick) = params.next() else { break };
                        let nick = self.support.fold(nick);
                        if let Some(channel) = self.channels.get_mut(&self.support.fold(name))
                            && let Some(member) = channel.members.get_mut(&nick)
                        {
                            member.set_role(&self.support, sign, is_set);
                            has_changed = true;
                        }
                    } else if self.support.modes_with_param.contains(mode)
                        || (is_set && self.support.modes_with_param_when_set.contains(mode))
                    {
                        params.next();
                    }
                }
            }
        }
        if has_changed {
            self.event(Event::Members { channel: name.to_owned() });
        }
    }

    fn handle_topic(&mut self, message: &Message, now: Moment) {
        let (name, topic) = (message.param(0), message.param(1));
        self.show(name, message, Kind::Topic, topic.to_owned(), now);
        self.set_topic(name, topic);
    }

    fn set_topic(&mut self, name: &str, topic: &str) {
        if let Some(channel) = self.channels.get_mut(&self.support.fold(name)) {
            topic.clone_into(&mut channel.topic);
            let channel = channel.name.clone();
            self.event(Event::Topic { channel, topic: topic.to_owned() });
        }
    }

    fn handle_names(&mut self, message: &Message) {
        let Some(channel) = self.channels.get_mut(&self.support.fold(message.param(2))) else {
            return;
        };
        if std::mem::take(&mut channel.has_all_members) {
            channel.members.clear();
        }
        for name in message.param(3).split_ascii_whitespace() {
            let (signs, nick) = self.support.split_signs(name);
            // The extension `userhost-in-names` adds an address.
            let nick = nick.split_once('!').map_or(nick, |(nick, _)| nick);
            let member =
                channel.members.entry(self.support.fold(nick)).or_insert_with(|| Member::new(nick));
            signs.clone_into(&mut member.signs);
        }
    }

    fn handle_end_of_names(&mut self, message: &Message) {
        if let Some(channel) = self.channels.get_mut(&self.support.fold(message.param(1))) {
            channel.has_all_members = true;
            let channel = channel.name.clone();
            self.event(Event::Members { channel });
        }
    }

    /// Changes one person in each channel.
    fn each_member(&mut self, message: &Message, change: impl Fn(&mut Member)) {
        let folded = self.support.fold(message.from());
        for name in self.shared(&folded) {
            if let Some(channel) = self.channels.get_mut(&self.support.fold(&name))
                && let Some(member) = channel.members.get_mut(&folded)
            {
                change(member);
            }
            self.event(Event::Members { channel: name });
        }
    }

    fn handle_text(&mut self, message: &Message, now: Moment) {
        let (from, target, text) = (message.from(), message.param(0), message.param(1));
        let is_notice = message.command == "NOTICE";
        let is_from_server = message.source.as_ref().is_none_or(|source| source.user.is_none())
            && (from.is_empty() || from.contains('.') || !self.is_online());
        if is_from_server {
            self.event(Event::Server { text: text.to_owned() });
            return;
        }
        let is_own = self.is_me(from);
        // A sign before the name of a channel reaches only members with that role.
        let (_, target) = self.support.split_signs(target);
        let chat = if self.support.is_channel(target) || is_own { target } else { from };
        let (kind, text) = match text.strip_prefix('\u{1}') {
            None if is_notice => (Kind::Notice, text),
            None => (Kind::Message, text),
            Some(request) => {
                let request = request.strip_suffix('\u{1}').unwrap_or(request);
                match request.split_once(' ').unwrap_or((request, "")) {
                    ("ACTION", text) if !is_notice => (Kind::Action, text),
                    ("VERSION", _) if !is_notice && !is_own => {
                        self.answer_version(from, now);
                        return;
                    }
                    _ => return,
                }
            }
        };
        self.show(chat, message, kind, text.to_owned(), now);
    }

    fn answer_version(&mut self, nick: &str, now: Moment) {
        if let Some(version) = &self.settings.version {
            let answer = format!("\u{1}VERSION {version}\u{1}");
            self.send(&Message::new("NOTICE", [nick, &answer]), now);
        }
    }

    fn handle_numeric(&mut self, command: &str, message: &Message) {
        let Ok(number) = command.parse::<u16>() else { return };
        let chat = message.param(1);
        if number == 470 {
            self.forget(chat);
            let (from, to) = (chat.to_owned(), message.param(2).to_owned());
            self.event(Event::Forwarded { from, to });
            return;
        }
        let is_chat = message.params.len() > 2
            && (self.support.is_channel(chat) || matches!(number, 401 | 404));
        if (400..600).contains(&number) && is_chat {
            if matches!(number, 403 | 405 | 471 | 473 | 474 | 475 | 477) {
                // The next connection would get the same answer.
                self.forget(chat);
            }
            let (chat, text) = (chat.to_owned(), last(message).to_owned());
            self.event(Event::Refused { code: number, chat, text });
            return;
        }
        let text = match number {
            // The names of modes, times, and the frame around the message of the day say nothing to a person.
            4 | 329 | 333 | 375 | 376 => return,
            372 => {
                let text = last(message);
                text.strip_prefix("- ")
                    .or_else(|| text.strip_prefix('-'))
                    .unwrap_or(text)
                    .to_owned()
            }
            // These numbers are also in the text.
            265 | 266 => last(message).to_owned(),
            _ => message.params.get(1..).unwrap_or_default().join(" "),
        };
        self.event(Event::Server { text });
    }

    /// Adds a line to a chat.
    fn show(&mut self, chat: &str, message: &Message, kind: Kind, text: String, now: Moment) {
        let time = message.tag("time").and_then(|time| time.parse::<Timestamp>().ok());
        let is_old = message
            .tag("batch")
            .and_then(|batch| self.batches.get(batch))
            .is_some_and(|kind| kind == "chathistory");
        let is_own = self.is_me(message.from());
        let line = Line {
            time: time.unwrap_or(now.time),
            id: message.tag("msgid").map(str::to_owned),
            nick: message.from().to_owned(),
            account: message.tag("account").and_then(account),
            kind,
            text,
            is_own,
            is_old,
            is_service: if is_own { is_service(chat) } else { is_from_service(message) },
        };
        self.event(Event::Line { chat: chat.to_owned(), line });
    }

    fn is_me(&self, nick: &str) -> bool {
        self.support.is_same(nick, &self.nick)
    }

    /// The channels that have this person as a member.
    fn shared(&self, folded_nick: &str) -> Vec<String> {
        self.channels
            .values()
            .filter(|channel| channel.members.contains_key(folded_nick))
            .map(|channel| channel.name.clone())
            .collect()
    }
}

/// A star stands for a person without a login.
fn account(name: &str) -> Option<String> {
    (name != "*" && !name.is_empty()).then(|| name.to_owned())
}

fn last(message: &Message) -> &str {
    message.params.last().map_or("", String::as_str)
}
