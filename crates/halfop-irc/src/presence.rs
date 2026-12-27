//! Learns from the server when people come and go, with the extension `MONITOR`.

use std::collections::BTreeMap;

use crate::client::{Client, Moment};
use crate::{Event, Message};

/// The most letters of the nicks in one command. A line has 512 bytes with everything around them.
const LONGEST_LIST: usize = 400;

/// The people whom the server watches for the client.
#[derive(Clone, Debug, Default)]
pub(crate) struct Watches {
    wanted: Vec<String>,
    /// The people on the list of the server, by the folded form of the nick.
    watched: BTreeMap<String, String>,
}

impl Watches {
    /// A new connection has no list.
    pub fn reset(&mut self) {
        self.watched.clear();
    }
}

impl Client {
    /// Learns from now on when these people come and go, and no longer about others. The answers are
    /// [`Event::Presence`]. A server without the extension gives none.
    pub fn watch(&mut self, nicks: Vec<String>, now: Moment) {
        self.watches.wanted = nicks;
        self.update_watches(now);
    }

    /// The people of the last [`Client::watch`].
    pub fn watched(&self) -> &[String] {
        &self.watches.wanted
    }

    /// Brings the list of the server up to date.
    pub(crate) fn update_watches(&mut self, now: Moment) {
        let most = self.support.most_watched;
        if !self.is_online() || most == 0 {
            return;
        }
        let fold = |nick: &String| (self.support.fold(nick), nick.clone());
        // The list of the server has a limit, and the first people are those at the top of the list of the user.
        let wanted: BTreeMap<_, _> = self.watches.wanted.iter().take(most).map(fold).collect();
        let watched = std::mem::replace(&mut self.watches.watched, wanted.clone());
        let missing = |one: &BTreeMap<String, String>, other: &BTreeMap<String, String>| {
            let nicks = one.iter().filter(|(folded, _)| !other.contains_key(*folded));
            nicks.map(|(_, nick)| nick.clone()).collect::<Vec<_>>()
        };
        for (sign, nicks) in [("-", missing(&watched, &wanted)), ("+", missing(&wanted, &watched))]
        {
            for list in lists(&nicks) {
                self.send(&Message::new("MONITOR", [sign, &list]), now);
            }
        }
    }

    /// Takes the names of people who came or went.
    pub(crate) fn hear_presence(&mut self, message: &Message, is_online: bool) {
        for person in message.param(1).split(',').filter(|person| !person.is_empty()) {
            let nick = person.split('!').next().unwrap_or(person).to_owned();
            self.event(Event::Presence { nick, is_online });
        }
    }
}

/// The nicks with commas between them, in lists that fit into one line each.
fn lists(nicks: &[String]) -> Vec<String> {
    let mut lists: Vec<String> = Vec::new();
    for nick in nicks {
        match lists.last_mut().filter(|list| list.len() + nick.len() < LONGEST_LIST) {
            Some(list) => {
                list.push(',');
                list.push_str(nick);
            }
            None => lists.push(nick.clone()),
        }
    }
    lists
}
