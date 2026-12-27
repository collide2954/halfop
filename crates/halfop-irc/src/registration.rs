//! The first steps on a connection: extensions, login and nick.

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;

use crate::client::Client;
use crate::{Event, Message};

/// The extensions that this client supports.
const KNOWN: [&str; 18] = [
    "account-notify",
    "account-tag",
    "away-notify",
    "batch",
    "cap-notify",
    "chghost",
    "draft/chathistory",
    "draft/message-redaction",
    "echo-message",
    "extended-join",
    "invite-notify",
    "message-tags",
    "multi-prefix",
    "sasl",
    "server-time",
    "setname",
    "standard-replies",
    "userhost-in-names",
];

/// What follows the nick of the user when others have it. The list ends, because a server that refuses
/// everything would otherwise get nicks without end.
const NICK_ENDS: [&str; 6] = ["_", "__", "1", "2", "3", "4"];
const MOST_NICKS: usize = 8;

/// The server takes an answer to `AUTHENTICATE` in parts of this length.
const PART: usize = 400;

#[derive(Clone, Debug, Default)]
pub(crate) struct Registration {
    pub is_done: bool,
    offered: BTreeSet<String>,
    enabled: BTreeSet<String>,
    /// The nicks that the server refused.
    refused_nicks: Vec<String>,
    /// Those of them that no one can have on this server.
    wrong_nicks: Vec<String>,
    /// The longest nick of the server, once a refusal shows it.
    nick_length: Option<usize>,
}

impl Registration {
    pub fn has(&self, extension: &str) -> bool {
        self.enabled.contains(extension)
    }
}

impl Client {
    pub(crate) fn register(&mut self) {
        let nick = self.nick.clone();
        let real_name = self.settings.real_name.clone().unwrap_or_else(|| nick.clone());
        self.send_now(&Message::new("CAP", ["LS", "302"]));
        self.send_now(&Message::new("NICK", [nick.as_str()]));
        self.send_now(&Message::new("USER", [nick.as_str(), "0", "*", &real_name]));
    }

    pub(crate) fn handle_cap(&mut self, message: &Message) {
        let list = message.params.last().map_or("", String::as_str);
        if matches!(message.param(1).to_ascii_uppercase().as_str(), "LS" | "NEW")
            && self.must_encrypt(list)
        {
            return;
        }
        match message.param(1).to_ascii_uppercase().as_str() {
            "LS" => {
                self.registration.offered.extend(names(list));
                // A star before the list says that more follow.
                if message.param(2) != "*" || message.params.len() < 4 {
                    self.request();
                }
            }
            "NEW" => {
                self.registration.offered.extend(names(list));
                let new: Vec<_> = names(list).filter(|name| self.is_wanted(name)).collect();
                // A login in the middle of a connection is not possible yet.
                let new: Vec<_> = new.into_iter().filter(|name| name != "sasl").collect();
                if !new.is_empty() {
                    self.send_now(&Message::new("CAP", ["REQ", &new.join(" ")]));
                }
            }
            "ACK" => {
                for name in names(list) {
                    match name.strip_prefix('-') {
                        Some(name) => self.registration.enabled.remove(name),
                        None => self.registration.enabled.insert(name),
                    };
                }
                if !self.is_online() {
                    self.log_in();
                }
            }
            "NAK" if !self.is_online() => self.log_in(),
            "DEL" => {
                for name in names(list) {
                    self.registration.offered.remove(&name);
                    self.registration.enabled.remove(&name);
                }
            }
            _ => {}
        }
    }

    /// Reads the rule of a server that allows only encrypted connections (`sts`). Returns whether this
    /// connection has to end because of it.
    fn must_encrypt(&mut self, list: &str) -> bool {
        let rule = list.split_ascii_whitespace().find_map(|name| name.strip_prefix("sts="));
        let Some(rule) = rule else { return false };
        let value = |key: &str| {
            let mut parts = rule.split(',').filter_map(|part| part.split_once('='));
            parts.find(|(name, _)| *name == key).map(|(_, value)| value)
        };
        // Anyone on the way can change an open connection, so only an encrypted one sets the time.
        if self.is_encrypted {
            if let Some(seconds) = value("duration").and_then(|seconds| seconds.parse().ok()) {
                self.event(Event::OnlyEncrypted { seconds });
            }
            return false;
        }
        let port = value("port").and_then(|port| port.parse().ok()).filter(|port| *port != 0);
        let Some(port) = port else { return false };
        self.event(Event::MustEncrypt { port });
        self.close();
        true
    }

    fn is_wanted(&self, name: &str) -> bool {
        KNOWN.contains(&name) && (name != "sasl" || self.settings.login.is_some())
    }

    fn request(&mut self) {
        let wanted: Vec<_> =
            self.registration.offered.iter().filter(|name| self.is_wanted(name)).cloned().collect();
        if wanted.is_empty() {
            self.log_in();
        } else {
            self.send_now(&Message::new("CAP", ["REQ", &wanted.join(" ")]));
        }
    }

    /// Logs in before the server shows the client to others, which keeps its address hidden.
    fn log_in(&mut self) {
        if self.settings.login.is_none() {
            self.send_now(&Message::new("CAP", ["END"]));
        } else if self.has_sasl() {
            self.send_now(&Message::new("AUTHENTICATE", ["PLAIN"]));
        } else if self.settings.uses_nickserv {
            self.send_now(&Message::new("CAP", ["END"]));
        } else {
            self.refuse_login(None, "The server does not offer a login with SASL");
        }
    }

    pub(crate) fn handle_authenticate(&mut self, message: &Message) {
        let Some(login) = self.settings.login.as_ref().filter(|_| message.param(0) == "+") else {
            return;
        };
        let answer =
            BASE64_STANDARD.encode(format!("{0}\0{0}\0{1}", login.account, login.password));
        let mut rest = answer.as_str();
        loop {
            let (part, after) = rest.split_at(rest.len().min(PART));
            self.send_now(&Message::new(
                "AUTHENTICATE",
                [if part.is_empty() { "+" } else { part }],
            ));
            // A full last part needs an empty one after it.
            if part.len() < PART {
                break;
            }
            rest = after;
        }
    }

    pub(crate) fn has_sasl(&self) -> bool {
        self.registration.has("sasl")
    }

    pub(crate) fn finish_login(&mut self) {
        if !self.is_online() {
            self.send_now(&Message::new("CAP", ["END"]));
        }
    }

    pub(crate) fn refuse_login(&mut self, code: Option<u16>, text: &str) {
        self.event(Event::LoginRefused { code, text: text.to_owned() });
        self.close();
    }

    /// The server does not give the nick to the user, so the client takes another one.
    pub(crate) fn take_next_nick(&mut self, message: &Message) {
        let sent = std::mem::take(&mut self.nick);
        let (refused, text) = (message.param(1), message.params.last().map_or("", String::as_str));
        let second = self.settings.second_nick.as_ref();
        if refused.len() < sent.len() && !refused.is_empty() && sent.starts_with(refused) {
            // The server cut the nick, so a longer one is the same again.
            self.registration.nick_length = Some(refused.len());
        } else if message.command == "432" {
            if sent == self.settings.nick || Some(&sent) == second {
                self.registration.wrong_nicks.push(sent.clone());
            } else {
                // Only the length can be wrong here, because the nick without its end was in use.
                self.registration.nick_length = Some(sent.len().saturating_sub(1));
            }
        }
        self.registration.refused_nicks.push(sent);
        if let Some(nick) = self.next_nick() {
            self.send_now(&Message::new("NICK", [nick.as_str()]));
            self.nick = nick;
        } else {
            let nick = self.settings.nick.clone();
            self.nick.clone_from(&nick);
            self.event(Event::NickRefused { nick, text: text.to_owned() });
            self.close();
        }
    }

    /// The second nick, and then the first good one with a sign for each further attempt.
    fn next_nick(&self) -> Option<String> {
        let Registration { refused_nicks, wrong_nicks, nick_length, .. } = &self.registration;
        if refused_nicks.len() >= MOST_NICKS {
            return None;
        }
        let second = self.settings.second_nick.as_ref();
        let start = [Some(&self.settings.nick), second]
            .into_iter()
            .flatten()
            .find(|nick| !wrong_nicks.contains(nick))?;
        let limit = nick_length.unwrap_or(usize::MAX);
        let ends = NICK_ENDS.iter().map(|end| {
            let room = limit.saturating_sub(end.len()).min(start.len());
            format!("{}{end}", &start[..start.floor_char_boundary(room)])
        });
        second.cloned().into_iter().chain(ends).find(|nick| !refused_nicks.contains(nick))
    }
}

/// The names of extensions without their values.
fn names(list: &str) -> impl Iterator<Item = String> {
    list.split_ascii_whitespace()
        .map(|name| name.split_once('=').map_or(name, |(name, _)| name).to_owned())
}
