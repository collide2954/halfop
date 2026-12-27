//! What Halfop knows about one person, from the server and from the user.

use std::collections::HashMap;

use halfop_irc::{Moment, Support};
use halfop_link::{Details, Hit, Notice, Person, PersonChange, Presence, Query, Term};

use super::speech::is_person;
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
}

impl People {
    pub fn load(store: &Store, network: &str) -> rusqlite::Result<Self> {
        Ok(Self { noted: store.people(network)?, ..Self::default() })
    }

    /// Reads the notes again, because their names have another form now.
    pub fn load_again(&mut self, store: &Store, network: &str) -> rusqlite::Result<()> {
        self.noted = store.people(network)?;
        Ok(())
    }

    /// Someone else can have these nicks on the next connection.
    pub fn disconnected(&mut self) {
        self.answers.clear();
        self.programs.clear();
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
        network.people.answers.insert(folded, person);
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

    pub(super) fn open_person(
        &mut self,
        window: WindowId,
        index: usize,
        nick: &str,
    ) -> Result<(), String> {
        if !is_person(nick) {
            return Err(format!("\"{nick}\" is not the nick of a person"));
        }
        match self.open_chat(index, nick) {
            Ok(place) => {
                let network = &self.networks[index];
                let chat = network.chats[place].chat.name.clone();
                let network = network.settings.name.clone();
                self.answer(window, Notice::Open { network, chat });
            }
            Err(error) => self.store_failed(&error),
        }
        Ok(())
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
        let network = &mut self.networks[index];
        let (name, support) = (&network.settings.name, network.client.support());
        let mut noted = network.people.noted(support, nick, account);
        match change {
            PersonChange::Note(note) => note.trim().clone_into(&mut noted.note),
            PersonChange::Star(is_starred) => noted.is_starred = is_starred,
        }
        let by_nick = Key::Nick(support.fold(nick));
        let result = if let Some(account) = account {
            // A note from before the account follows it from now on.
            let key = Key::Account(support.fold(account));
            let people = &mut network.people;
            people
                .note(&self.store, name, key, noted)
                .and_then(|()| people.note(&self.store, name, by_nick, Noted::default()))
        } else {
            network.people.note(&self.store, name, by_nick, noted)
        };
        if let Err(error) = result {
            self.store_failed(&error);
        }
        let channels = self.networks[index].client.shared_channels(nick);
        let channels: Vec<_> =
            channels.into_iter().map(|(channel, _)| channel.name.clone()).collect();
        for channel in channels {
            self.members_changed(index, &channel, now);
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
        let noted = network.people.noted(network.client.support(), nick, account.as_deref());
        let answer = answer.cloned().unwrap_or_default();
        let person = Person {
            nick: member.map_or(nick, |member| &member.nick).to_owned(),
            account,
            presence,
            is_own: network.client.support().is_same(nick, network.client.nick()),
            is_starred: noted.is_starred,
            note: noted.note,
            channels: shared.into_iter().map(|(channel, _)| channel.name.clone()).collect(),
            last,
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

    /// The last messages of a person in all chats of a network, with the newest first.
    fn last_messages(&self, index: usize, nick: &str) -> rusqlite::Result<Vec<Hit>> {
        let network = self.networks[index].settings.name.clone();
        let wanted = vec![Term::Nick(nick.to_owned()), Term::Network(network)];
        let query = Query { wanted, ..Query::default() };
        Ok(self.store.search(&query, None, LAST)?.hits)
    }
}
