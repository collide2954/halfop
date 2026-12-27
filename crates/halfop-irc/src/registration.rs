//! The first steps on a connection: extensions, login and nick.

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;

use crate::client::Client;
use crate::{Event, Message, Output};

/// The extensions that this client supports.
const KNOWN: [&str; 16] = [
    "account-notify",
    "account-tag",
    "away-notify",
    "batch",
    "cap-notify",
    "chghost",
    "draft/chathistory",
    "echo-message",
    "extended-join",
    "invite-notify",
    "message-tags",
    "multi-prefix",
    "sasl",
    "server-time",
    "setname",
    "standard-replies",
];

/// The server takes an answer to `AUTHENTICATE` in parts of this length.
const PART: usize = 400;

#[derive(Clone, Debug, Default)]
pub(crate) struct Registration {
    pub is_done: bool,
    offered: BTreeSet<String>,
    enabled: BTreeSet<String>,
    /// The number of nicks that the server refused.
    refused_nicks: usize,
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
        } else if self.registration.has("sasl") {
            self.send_now(&Message::new("AUTHENTICATE", ["PLAIN"]));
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

    pub(crate) fn finish_login(&mut self) {
        if !self.is_online() {
            self.send_now(&Message::new("CAP", ["END"]));
        }
    }

    pub(crate) fn refuse_login(&mut self, code: Option<u16>, text: &str) {
        self.event(Event::LoginRefused { code, text: text.to_owned() });
        self.output.push_back(Output::Close);
    }

    /// Takes the second nick, and then the first one with a sign for each further attempt.
    pub(crate) fn take_next_nick(&mut self) {
        let attempt = self.registration.refused_nicks;
        self.registration.refused_nicks += 1;
        self.nick = match (&self.settings.second_nick, attempt) {
            (Some(second), 0) => second.clone(),
            (Some(_), _) => format!("{}{}", self.settings.nick, "_".repeat(attempt)),
            (None, _) => format!("{}{}", self.settings.nick, "_".repeat(attempt + 1)),
        };
        self.send_now(&Message::new("NICK", [self.nick.as_str()]));
    }
}

/// The names of extensions without their values.
fn names(list: &str) -> impl Iterator<Item = String> {
    list.split_ascii_whitespace()
        .map(|name| name.split_once('=').map_or(name, |(name, _)| name).to_owned())
}
