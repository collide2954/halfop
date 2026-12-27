//! What Halfop knows about one person, from the server and from the user.

use std::collections::HashMap;

use halfop_irc::{Moment, Support};
use halfop_link::{Details, Hit, Notice, Person, PersonChange, Presence, Query, Term};

use super::{Hub, WindowId};
use crate::notifications::plain;
use crate::store::{Key, Noted, Store};

/// The number of messages on the card of a person.
const LAST: u32 = 3;
/// The most letters of the name of a program, which that program chooses itself.
const LONGEST_NAME: usize = 100;

#[derive(Debug, Default)]
pub struct People {
    noted: HashMap<Key, Noted>,
    /// The answers of the server on this connection, by the folded form of the nick.
    answers: HashMap<String, halfop_irc::Person>,
    /// The names of the programs of other people.
    programs: HashMap<String, String>,
    /// The nicks of the people whose private messages the user takes, each with the last address. Without an account,
    /// this lasts until they disconnect, and also through a restart of Halfop.
    accepted: HashMap<String, Option<String>>,
}

/// Someone who writes to the user.
#[derive(Clone, Copy, Debug)]
pub struct Sender<'a> {
    pub nick: &'a str,
    pub account: Option<&'a str>,
    pub address: Option<&'a str>,
}

impl People {
    pub fn load(store: &Store, network: &str) -> rusqlite::Result<Self> {
        let (noted, accepted) = (store.people(network)?, store.accepted(network)?);
        Ok(Self { noted, accepted, ..Self::default() })
    }

    /// Reads the notes again, because their names have another form now.
    pub fn load_again(&mut self, store: &Store, network: &str) -> rusqlite::Result<()> {
        (self.noted, self.accepted) = (store.people(network)?, store.accepted(network)?);
        Ok(())
    }

    /// Someone else can have these nicks on the next connection. The addresses tell who is still the same.
    pub fn disconnected(&mut self) {
        self.answers.clear();
        self.programs.clear();
    }

    /// Someone has another nick.
    pub fn renamed(
        &mut self,
        store: &Store,
        network: &str,
        support: &Support,
        (from, to): (&str, &str),
    ) -> rusqlite::Result<()> {
        let accepted = self.accepted.get(&support.fold(from)).cloned();
        self.gone(store, network, support, from)?;
        self.gone(store, network, support, to)?;
        if let Some(address) = accepted {
            store.accept(network, &support.fold(to), address.as_deref())?;
            self.accepted.insert(support.fold(to), address);
        }
        Ok(())
    }

    /// Someone has left the network, so the next one with this nick can be another person.
    pub fn gone(
        &mut self,
        store: &Store,
        network: &str,
        support: &Support,
        nick: &str,
    ) -> rusqlite::Result<()> {
        let folded = support.fold(nick);
        self.answers.remove(&folded);
        self.programs.remove(&folded);
        if self.accepted.remove(&folded).is_some() {
            store.forget_accepted(network, &folded)?;
        }
        Ok(())
    }

    /// The account in the last answer of the server.
    pub fn account(&self, folded: &str) -> Option<String> {
        self.answers.get(folded)?.account.clone()
    }

    pub fn is_accepted(&self, support: &Support, sender: &Sender<'_>) -> bool {
        let account = sender.account.map(|account| Key::Account(support.fold(account)));
        let by_account = account.and_then(|key| self.noted.get(&key));
        if by_account.is_some_and(|noted| noted.is_accepted) {
            return true;
        }
        self.accepted.get(&support.fold(sender.nick)).is_some_and(|known| {
            // The user can open a chat with someone whose address nobody knows yet.
            known.as_deref().zip(sender.address).is_none_or(|(known, address)| known == address)
        })
    }

    /// The names of everyone whom the user ignores, and whether each of them is an account.
    pub fn ignored(&self) -> impl Iterator<Item = (&String, bool)> {
        let ignored = self.noted.iter().filter(|(_, noted)| noted.is_ignored);
        ignored.map(|(key, _)| match key {
            Key::Account(name) => (name, true),
            Key::Nick(name) => (name, false),
        })
    }

    /// The user ignores an account under each nick, and someone without an account under this one.
    pub fn is_ignored(&self, support: &Support, nick: &str, account: Option<&str>) -> bool {
        let account = account.map(|account| Key::Account(support.fold(account)));
        [Some(Key::Nick(support.fold(nick))), account]
            .into_iter()
            .flatten()
            .any(|key| self.noted.get(&key).is_some_and(|noted| noted.is_ignored))
    }

    /// Takes private messages from this person from now on. The account counts under each nick.
    pub fn accept(
        &mut self,
        store: &Store,
        network: &str,
        support: &Support,
        sender: &Sender<'_>,
    ) -> rusqlite::Result<()> {
        let folded = support.fold(sender.nick);
        let known = self.accepted.get(&folded).cloned();
        let address = sender.address.map(str::to_owned).or_else(|| known.clone().flatten());
        if known.as_ref() != Some(&address) {
            store.accept(network, &folded, address.as_deref())?;
            self.accepted.insert(folded, address);
        }
        let Some(account) = sender.account else { return Ok(()) };
        let key = Key::Account(support.fold(account));
        if self.noted.get(&key).is_some_and(|noted| noted.is_accepted) {
            return Ok(());
        }
        self.change(store, network, support, (sender.nick, sender.account), |noted| {
            noted.is_accepted = true;
        })
    }

    /// What the user noted about a person. A note from before the person had an account counts too.
    pub fn noted(&self, support: &Support, nick: &str, account: Option<&str>) -> Noted {
        let by_account = account.map(|account| Key::Account(support.fold(account)));
        let noted = by_account.and_then(|key| self.noted.get(&key));
        noted
            .or_else(|| self.noted.get(&Key::Nick(support.fold(nick))))
            .cloned()
            .unwrap_or_default()
    }

    /// Changes what is noted about a person, who is known by the account if there is one.
    fn change(
        &mut self,
        store: &Store,
        network: &str,
        support: &Support,
        (nick, account): (&str, Option<&str>),
        change: impl FnOnce(&mut Noted),
    ) -> rusqlite::Result<()> {
        let mut noted = self.noted(support, nick, account);
        change(&mut noted);
        let by_nick = Key::Nick(support.fold(nick));
        let Some(account) = account else { return self.note(store, network, by_nick, noted) };
        // A note from before the account follows it from now on.
        self.note(store, network, Key::Account(support.fold(account)), noted)?;
        self.note(store, network, by_nick, Noted::default())
    }

    fn note(
        &mut self,
        store: &Store,
        network: &str,
        key: Key,
        noted: Noted,
    ) -> rusqlite::Result<()> {
        store.note(network, &key, &noted)?;
        self.noted.insert(key, noted);
        Ok(())
    }
}

impl Hub {
    /// Shows what is known, and asks the server for the rest.
    pub(super) fn show_person(&mut self, window: WindowId, index: usize, nick: &str, now: Moment) {
        let network = &mut self.networks[index];
        let folded = network.client.support().fold(nick);
        network.people.answers.remove(&folded);
        network.client.look_up(nick, now);
        match self.person(index, nick) {
            Ok(notice) => self.answer(window, notice),
            Err(error) => self.store_failed(&error),
        }
        self.take(index, now);
    }

    /// The server has answered.
    pub(super) fn person_found(&mut self, index: usize, person: halfop_irc::Person) {
        let network = &mut self.networks[index];
        let (nick, folded) = (person.nick.clone(), network.client.support().fold(&person.nick));
        let is_online = person.is_online;
        network.people.answers.insert(folded, person);
        self.set_presence(index, &nick, is_online);
        if let Err(error) = self.recognize(index, &nick) {
            self.store_failed(&error);
        }
        self.tell_person(index, &nick);
    }

    /// The program of a person has answered.
    pub(super) fn program_found(&mut self, index: usize, nick: &str, text: &str) {
        let network = &mut self.networks[index];
        let folded = network.client.support().fold(nick);
        let name: String = plain(text).trim().chars().take(LONGEST_NAME).collect();
        network.people.programs.insert(folded, name);
        self.tell_person(index, nick);
    }

    fn tell_person(&mut self, index: usize, nick: &str) {
        match self.person(index, nick) {
            Ok(notice) => self.tell(notice),
            Err(error) => self.store_failed(&error),
        }
    }

    /// Notes something about a person, who is known by the account if there is one.
    pub(super) fn change_person(
        &mut self,
        index: usize,
        nick: &str,
        account: Option<&str>,
        change: PersonChange,
        now: Moment,
    ) {
        // The bar of a request does not know the account.
        let known = account.map(str::to_owned).or_else(|| self.known_account(index, nick));
        let network = &mut self.networks[index];
        let (name, support) = (&network.settings.name, network.client.support());
        let person = (nick, known.as_deref());
        let changes_lines = matches!(change, PersonChange::Ignore(_));
        let result =
            network.people.change(&self.store, name, support, person, |noted| match change {
                PersonChange::Note(note) => note.trim().clone_into(&mut noted.note),
                PersonChange::Star(is_starred) => noted.is_starred = is_starred,
                PersonChange::Ignore(is_ignored) => noted.is_ignored = is_ignored,
            });
        if let Err(error) = result {
            self.store_failed(&error);
        }
        let channels = self.networks[index].client.shared_channels(nick);
        let channels: Vec<_> =
            channels.into_iter().map(|(channel, _)| channel.name.clone()).collect();
        for channel in channels {
            self.members_changed(index, &channel, now);
        }
        if changes_lines {
            self.show_ignored();
            self.lines_changed(index, nick);
        }
        self.tell_person(index, nick);
    }

    fn person(&self, index: usize, nick: &str) -> rusqlite::Result<Notice> {
        let network = &self.networks[index];
        let folded = network.client.support().fold(nick);
        let answer = network.people.answers.get(&folded);
        let shared = network.client.shared_channels(nick);
        let member = shared.first().map(|(_, member)| *member);
        let presence = match (answer, member) {
            (Some(answer), _) if !answer.is_online => Presence::Offline,
            (Some(answer), _) => match &answer.away {
                Some(text) => Presence::Away { text: plain(text) },
                None => Presence::Online,
            },
            (None, Some(member)) if member.is_away => Presence::Away { text: String::new() },
            (None, Some(_)) => Presence::Online,
            (None, None) => Presence::Unknown,
        };
        let last = self.last_messages(index, nick)?;
        let account = match (answer, member) {
            (Some(answer), _) if answer.is_online => answer.account.clone(),
            (None, Some(member)) if member.account.is_some() => member.account.clone(),
            // Nobody is there to ask, so the last message tells who it was.
            _ => last.first().map(|hit| self.store.account_of(hit.line.id)).transpose()?.flatten(),
        };
        let support = network.client.support();
        let noted = network.people.noted(support, nick, account.as_deref());
        let is_ignored = network.people.is_ignored(support, nick, account.as_deref());
        let answer = answer.cloned().unwrap_or_default();
        let person = Person {
            nick: member.map_or(nick, |member| &member.nick).to_owned(),
            account,
            presence,
            is_own: network.client.support().is_same(nick, network.client.nick()),
            is_starred: noted.is_starred,
            is_ignored,
            note: noted.note,
            channels: shared.into_iter().map(|(channel, _)| channel.name.clone()).collect(),
            last: if is_ignored { Vec::new() } else { last },
            details: Details {
                real_name: answer.real_name.map(|name| plain(&name)),
                address: answer.address,
                server: answer.server,
                program: network.people.programs.get(&folded).cloned(),
                is_encrypted: answer.is_encrypted,
            },
        };
        Ok(Notice::Person { network: network.settings.name.clone(), person: Box::new(person) })
    }

    /// The last messages of a person in all chats of a network, with the newest first. Hidden ones are there too, because
    /// they tell the account.
    fn last_messages(&self, index: usize, nick: &str) -> rusqlite::Result<Vec<Hit>> {
        let network = self.networks[index].settings.name.clone();
        let wanted = vec![Term::Nick(nick.to_owned()), Term::Network(network)];
        let query = Query { wanted, ..Query::default() };
        Ok(self.store.search_all(&query, None, LAST)?.hits)
    }
}
