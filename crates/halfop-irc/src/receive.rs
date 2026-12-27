//! The changes that each message of the server makes.

use jiff::{SignedDuration, Timestamp};

use crate::channel::{Channel, Member};
use crate::client::{Client, Moment};
use crate::service::{is_from_service, is_service};
use crate::{Event, Kind, Line, Message, command};

/// A message needs a moment to arrive, so a smaller difference is no error of a clock.
const CLOCK_TOLERANCE: SignedDuration = SignedDuration::from_secs(3);

/// The name in an offer such as `SEND "my file.pdf" 3232235777 5000 1024`, without folders.
fn offered_file(offer: &str) -> Option<&str> {
    let (kind, rest) = offer.trim_start().split_once(' ')?;
    if !["SEND", "SSEND", "TSEND"].iter().any(|send| kind.eq_ignore_ascii_case(send)) {
        return None;
    }
    let rest = rest.trim_start();
    let name = match rest.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0,
        None => rest.split_ascii_whitespace().next()?,
    };
    let name = name.rsplit(['/', '\\']).next()?.trim();
    (!name.is_empty()).then_some(name)
}

/// Whether an answer with this number means that the user cannot enter a channel.
pub const fn refuses_join(code: u16) -> bool {
    matches!(code, 403 | 405 | 437 | 471 | 473 | 474 | 475 | 476 | 477 | 489)
}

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
            "001" => self.handle_welcome(message, now),
            "005" => self.handle_support(message),
            "376" | "422" => {
                self.finish_registration(now);
                self.update_watches(now);
            }
            "730" => self.hear_presence(message, true),
            "731" => self.hear_presence(message, false),
            // The list of the server is full. Halfop then knows nothing about the others.
            "734" => {}
            "432" | "433" | "436" | "437" if !self.support.is_channel(message.param(1)) => {
                self.handle_refused_nick(message);
            }
            // OFTC and others accept a login only after the connection.
            "900" if self.is_online() => self.has_logged_in(now),
            "465" => self.stop(last(message)),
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
            "305" | "306" if !std::mem::take(&mut self.wants_away_answer) => {}
            "CHGHOST" => self.handle_address(message),
            "TAGMSG" => self.handle_typing(message),
            "PRIVMSG" | "NOTICE" => self.handle_text(message, now),
            "REDACT" => self.handle_deletion(message),
            "ERROR" if is_ban(last(message)) => self.stop(last(message)),
            "ERROR" => self.event(Event::Server { text: last(message).to_owned() }),
            "FAIL" | "WARN" | "NOTE" => {
                self.event(Event::Server { text: last(message).to_owned() });
            }
            command => self.handle_numeric(command, message, now),
        }
    }

    fn handle_welcome(&mut self, message: &Message, now: Moment) {
        // All times then follow the clock of this computer, so lines of both sides have one order.
        if let Some(time) = time(message) {
            let error = time.duration_since(now.time);
            let is_small = error.abs() < CLOCK_TOLERANCE;
            self.clock_error = if is_small { SignedDuration::ZERO } else { error };
        }
        message.param(0).clone_into(&mut self.nick);
        self.registration.is_done = true;
        self.event(Event::Online { nick: self.nick.clone() });
        if self.away.is_some() {
            self.send(&Message::new("AWAY", self.away.clone()), now);
        }
        self.event(Event::Server { text: last(message).to_owned() });
    }

    fn handle_support(&mut self, message: &Message) {
        let end = message.params.len().saturating_sub(1);
        let (before, case_mapping) = (self.support.network.clone(), self.support.case_mapping);
        self.support.read(message.params.iter().take(end).skip(1).map(String::as_str));
        if let Some(name) =
            self.support.network.clone().filter(|name| Some(name) != before.as_ref())
        {
            self.event(Event::Network { name });
        }
        if self.support.case_mapping != case_mapping {
            let channels = std::mem::take(&mut self.channels).into_values();
            self.channels =
                channels.map(|channel| (self.support.fold(&channel.name), channel)).collect();
            self.event(Event::CaseMapping);
        }
    }

    /// The network does not want the user, so the client does not come back by itself.
    fn stop(&mut self, text: &str) {
        self.event(Event::Banned { text: text.to_owned() });
        self.close();
    }

    fn finish_registration(&mut self, now: Moment) {
        // The end of the message of the day can come again later, after a request for it.
        if !self.channels.is_empty() || self.waits_for_nickserv(now) {
            return;
        }
        self.join_later(self.wanted.clone(), now);
    }

    /// Tries the channels again that did not let the user in without a login.
    pub(crate) fn join_refused(&mut self, now: Moment) {
        let refused = std::mem::take(&mut self.refused);
        self.join_later(refused, now);
    }

    fn handle_refused_nick(&mut self, message: &Message) {
        if self.is_online() {
            let code = message.command.parse().unwrap_or_default();
            let text = format!("{}: {}", message.param(1), last(message));
            self.event(Event::Refused { code, chat: String::new(), text });
        } else {
            self.take_next_nick(message);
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
            // The user can close a channel before the server has handled the way in.
            let support = &self.support;
            if !support.is_valid_channel(name)
                || self.leaving.iter().any(|other| support.is_same(other, name))
            {
                return;
            }
            if let Some(source) = &message.source
                && let (Some(user), Some(host)) = (&source.user, &source.host)
            {
                self.address = Some(format!("{user}@{host}"));
            }
            // A server can put the user into a channel that nobody asked for. The settings stay without it.
            let support = &self.support;
            for list in [&mut self.new, &mut self.refused] {
                list.retain(|other| !support.is_same(other, name));
            }
            self.channels.insert(self.support.fold(name), Channel::new(name));
            self.event(Event::Joined { channel: name.to_owned() });
        }
        let folded = self.support.fold(nick);
        let mut member = Member::new(nick);
        // The extension `extended-join` adds the account.
        member.account = message.params.get(1).and_then(|name| account(name));
        member.host = message.source.as_ref().and_then(|source| source.host.clone());
        let Some(channel) = self.channels.get_mut(&self.support.fold(name)) else { return };
        channel.members.insert(folded, member);
        self.event(Event::Members { channel: name.to_owned() });
        self.show(name, message, Kind::Join, String::new(), now);
    }

    fn handle_part(&mut self, message: &Message, now: Moment) {
        let (nick, name) = (message.from(), message.param(0));
        if self.is_me(nick) {
            self.has_left(name);
        }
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
        self.event(Event::Gone { nick: message.from().to_owned() });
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
        } else {
            self.event(Event::Renamed { from: message.from().to_owned(), to: new.to_owned() });
        }
    }

    fn handle_mode(&mut self, message: &Message, now: Moment) {
        let name = message.param(0);
        if !self.support.is_channel(name) {
            // Some networks tell the user about a login only with this mode.
            if self.is_me(name) && has_login_mode(message.param(1)) {
                self.has_logged_in(now);
            }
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
            let (nick, address) = nick.split_once('!').unwrap_or((nick, ""));
            let member =
                channel.members.entry(self.support.fold(nick)).or_insert_with(|| Member::new(nick));
            signs.clone_into(&mut member.signs);
            if let Some((_, host)) = address.split_once('@') {
                member.host = Some(host.to_owned());
            }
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

    fn handle_address(&mut self, message: &Message) {
        let host = message.param(1);
        if self.is_me(message.from()) {
            self.address = Some(format!("{}@{host}", message.param(0)));
        }
        self.each_member(message, |member| member.host = Some(host.to_owned()));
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
                    ("VERSION", text) if is_notice && !is_own => {
                        self.hear_program(from, text);
                        return;
                    }
                    // In a channel, such a text only annoys, because old routers fail at it.
                    ("DCC", offer) if !is_notice && !is_own && !self.support.is_channel(target) => {
                        let Some(name) = offered_file(offer) else { return };
                        (Kind::File, name)
                    }
                    _ => return,
                }
            }
        };
        if is_own && (self.is_login(chat, text) || self.confirm(chat, text, message.tag("msgid"))) {
            return;
        }
        if is_notice {
            self.hear_nickserv(from, text, now);
        }
        let folded = self.support.fold(from);
        if let Some(channel) = self.channels.get_mut(&self.support.fold(chat))
            && let Some(member) = channel.members.get_mut(&folded)
        {
            // The list of members can come without addresses.
            member.host = message.source.as_ref().and_then(|source| source.host.clone());
        }
        self.show(chat, message, kind, text.to_owned(), now);
    }

    fn handle_deletion(&mut self, message: &Message) {
        let (from, target, id) = (message.from(), message.param(0), message.param(1));
        let is_with_target = self.support.is_channel(target) || self.is_me(from);
        let chat = if is_with_target { target } else { from };
        let (chat, id, by) = (chat.to_owned(), id.to_owned(), from.to_owned());
        self.event(Event::Deleted { chat, id, by });
    }

    fn answer_version(&mut self, nick: &str, now: Moment) {
        if let Some(version) = &self.settings.version {
            let answer = format!("\u{1}VERSION {version}\u{1}");
            self.answer(&Message::new("NOTICE", [nick, &answer]), now);
        }
    }

    fn handle_numeric(&mut self, name: &str, message: &Message, now: Moment) {
        let Ok(number) = name.parse::<u16>() else { return };
        let chat = message.param(1);
        if number == 470 {
            let (from, to) = (chat.to_owned(), message.param(2).to_owned());
            if self.wants(&from) && self.support.is_valid_channel(&to) {
                self.forget(&from);
                if !self.wants(&to) {
                    self.wanted.push(to.clone());
                    self.new.push(to.clone());
                }
            }
            self.event(Event::Forwarded { from, to });
            return;
        }
        if matches!(number, 401 | 440) && self.misses_nickserv(chat) {
            return;
        }
        if self.hear_list(number, message, now) || self.hear_about(number, message) {
            return;
        }
        let is_chat = message.params.len() > 2
            && (self.support.is_channel(chat)
                || matches!(number, 401 | 404 | 477 | 486 | 531 | 716));
        if ((400..600).contains(&number) || number == 716) && is_chat {
            self.handle_refusal(number, chat, last(message));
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
            _ => match command::describe(number, message.params.get(1..).unwrap_or_default()) {
                Some(text) => text,
                None => return,
            },
        };
        self.event(Event::Answer { text });
    }

    /// The server refused something in a chat.
    fn handle_refusal(&mut self, code: u16, chat: &str, text: &str) {
        if code == 401 && !self.support.is_channel(chat) {
            self.event(Event::Presence { nick: chat.to_owned(), is_online: false });
        }
        if code == 442 && self.has_left(chat) || self.refuse_typing(code, chat) {
            return;
        }
        let is_join =
            refuses_join(code) && self.channel(chat).is_none() && self.support.is_channel(chat);
        if is_join {
            let support = &self.support;
            if self.new.iter().any(|new| support.is_same(new, chat)) {
                // The user hears about it now, and asks again or not.
                self.forget(chat);
            } else if self.wants(chat)
                && !self.refused.iter().any(|other| support.is_same(other, chat))
            {
                // The channel can be full, or the login comes later.
                self.refused.push(chat.to_owned());
            }
        } else if self.refuse_message(chat, text) {
            return;
        }
        self.event(Event::Refused { code, chat: chat.to_owned(), text: text.to_owned() });
    }

    /// Adds a line to a chat.
    fn show(&mut self, chat: &str, message: &Message, kind: Kind, text: String, now: Moment) {
        let time = time(message).and_then(|time| time.checked_sub(self.clock_error).ok());
        let is_old = message
            .tag("batch")
            .and_then(|batch| self.batches.get(batch))
            .is_some_and(|kind| kind == "chathistory");
        let is_own = self.is_me(message.from());
        let source = message.source.as_ref();
        let address = source.and_then(|source| source.user.as_ref().zip(source.host.as_ref()));
        let line = Line {
            time: time.unwrap_or(now.time),
            id: message.tag("msgid").map(str::to_owned),
            nick: message.from().to_owned(),
            account: message.tag("account").and_then(account),
            address: address.map(|(user, host)| format!("{user}@{host}")),
            kind,
            text,
            is_own,
            is_old,
            is_service: if is_own { is_service(chat) } else { is_from_service(message) },
        };
        self.event(Event::Line { chat: chat.to_owned(), line });
    }

    pub(crate) fn is_me(&self, nick: &str) -> bool {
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

fn time(message: &Message) -> Option<Timestamp> {
    message.tag("time").and_then(|time| time.parse().ok())
}

/// A star stands for a person without a login.
fn account(name: &str) -> Option<String> {
    (name != "*" && !name.is_empty()).then(|| name.to_owned())
}

/// Networks announce a ban in the text of the last message. Other reasons to close a connection pass.
fn is_ban(text: &str) -> bool {
    const SIGNS: [&str; 7] = ["k-line", "g-line", "z-line", "d-line", "gline", "kline", "banned"];
    let text = text.to_lowercase();
    SIGNS.iter().any(|sign| text.contains(sign))
}

/// Whether the modes of a person now say that this person is logged in.
fn has_login_mode(modes: &str) -> bool {
    let mut is_set = true;
    modes.chars().any(|mode| match mode {
        '+' | '-' => {
            is_set = mode == '+';
            false
        }
        _ => is_set && matches!(mode, 'r' | 'R'),
    })
}

fn last(message: &Message) -> &str {
    message.params.last().map_or("", String::as_str)
}
