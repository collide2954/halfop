//! The first messages of people whom the user does not know yet. They wait until the user answers or accepts them.

use halfop_link::{Delivery, Kind, Line, Notice};

use super::people::Sender;
use super::{Hub, NetworkState};
use crate::notifications::Subject;

impl Hub {
    /// Whether the user takes private messages from this person.
    pub(super) fn is_accepted(&self, index: usize, sender: &Sender<'_>) -> bool {
        let network = &self.networks[index];
        network.people.is_accepted(network.client.support(), sender)
    }

    /// Opens the chat for a private message, and returns its place and whether the message waits there as a request.
    pub(super) fn meet(
        &mut self,
        index: usize,
        chat: &str,
        line: &halfop_irc::Line,
        kind: &Kind,
    ) -> rusqlite::Result<(usize, bool)> {
        if line.is_own {
            // An answer from another program of the user counts too.
            let place = self.open_chat(index, chat)?;
            self.accept_chat(index, place)?;
            return Ok((place, false));
        }
        let account = line.account.clone().or_else(|| account(&self.networks[index], &line.nick));
        let address = line.address.as_deref();
        let sender = Sender { nick: &line.nick, account: account.as_deref(), address };
        let is_request = !self.is_accepted(index, &sender);
        // The window never shows the chat in the list, not even until the message has its number.
        let first = is_request.then(|| Line {
            id: 0,
            time: line.time.as_millisecond(),
            nick: line.nick.clone(),
            kind: kind.clone(),
            text: line.text.clone(),
            is_own: false,
            is_mention: false,
            delivery: Delivery::Sent,
            note: None,
        });
        let place = self.open_chat_with(index, chat, first)?;
        self.networks[index].chats[place].address.clone_from(&line.address);
        if !is_request {
            self.know(index, place, &sender)?;
        }
        Ok((place, is_request))
    }

    /// Adds a message to the request of its sender, which it can start.
    pub(super) fn wait_for_answer(
        &mut self,
        index: usize,
        place: usize,
        line: Line,
    ) -> rusqlite::Result<()> {
        let network = &mut self.networks[index];
        let state = &mut network.chats[place];
        if state.first_line.is_none() {
            state.first_line = Some(line.id);
            self.store.set_request(state.id, state.first_line)?;
            if !network.client.has_account_tags() {
                // The user can know the account, and only this question tells it.
                network.client.look_up(&line.nick, self.now);
            }
        }
        state.chat.request = Some(line);
        Ok(())
    }

    /// The account of a person, as the server or the message of a request told it.
    pub(super) fn known_account(&self, index: usize, nick: &str) -> Option<String> {
        let network = &self.networks[index];
        account(network, nick).or_else(|| {
            let line = if let Some(place) = self.place(index, nick) {
                network.chats[place].chat.request.as_ref()?.id
            } else {
                let folded = network.client.support().fold(nick);
                self.store.waiting_chat(&network.settings.name, &folded).ok()??.1
            };
            self.store.account_of(line).ok().flatten()
        })
    }

    /// The user answers this person, or opens a private chat.
    pub(super) fn accept_chat(&mut self, index: usize, place: usize) -> rusqlite::Result<()> {
        let state = &self.networks[index].chats[place];
        let (nick, address) = (state.chat.name.clone(), state.address.clone());
        let account = self.known_account(index, &nick);
        let sender =
            Sender { nick: &nick, account: account.as_deref(), address: address.as_deref() };
        self.know(index, place, &sender)
    }

    /// The user selected "Accept".
    pub(super) fn accept_person(&mut self, index: usize, chat: &str) -> Result<(), String> {
        let Some(place) = self.place(index, chat) else { return Ok(()) };
        self.accept_chat(index, place).map_err(|error| self.failure(&error))
    }

    /// Accepts a person, whose chat then takes its place in the list.
    pub(super) fn know(
        &mut self,
        index: usize,
        place: usize,
        sender: &Sender<'_>,
    ) -> rusqlite::Result<()> {
        let network = &mut self.networks[index];
        let support = network.client.support();
        network.people.accept(&self.store, &network.settings.name, support, sender)?;
        let state = &mut network.chats[place];
        if state.chat.request.is_none() {
            return Ok(());
        }
        self.store.set_request(state.id, None)?;
        state.first_line = None;
        state.chat.request = None;
        let (network, chat) = (network.settings.name.clone(), state.chat.clone());
        self.tell(Notice::Chat { network, chat });
        Ok(())
    }

    /// The server told the account of someone new, whom the user can know under another nick.
    pub(super) fn recognize(&mut self, index: usize, nick: &str) -> rusqlite::Result<()> {
        let network = &self.networks[index];
        let folded = network.client.support().fold(nick);
        let Some(place) = network.chats.iter().position(|chat| chat.folded == folded) else {
            return Ok(());
        };
        let (Some(line), Some(account)) =
            (network.chats[place].chat.request.clone(), network.people.account(&folded))
        else {
            return Ok(());
        };
        let address = network.chats[place].address.clone();
        let sender = Sender { nick, account: Some(&account), address: address.as_deref() };
        if self.is_accepted(index, &sender) {
            self.know(index, place, &sender)?;
            let network = &self.networks[index];
            let chat = &network.chats[place].chat;
            let subject =
                Subject { network: network.settings.name.clone(), chat: chat.name.clone() };
            if chat.count() > 0 {
                let count = chat.count();
                self.notifications.message(subject, chat, &line, count, self.now.at);
            }
        }
        Ok(())
    }

    /// Removes the messages of someone new. Those from an earlier chat under this nick stay in the history.
    pub(super) fn delete_request(&mut self, index: usize, chat: &str) -> Result<(), String> {
        let Some(place) = self.place(index, chat) else { return Ok(()) };
        let state = &self.networks[index].chats[place];
        let Some(first) = state.first_line else { return Ok(()) };
        if let Err(error) = self.store.delete_from(state.id, first) {
            return Err(self.failure(&error));
        }
        self.tell_saved();
        self.close_chat(index, chat, self.now)
    }

    /// Reads the newest message of a request again, because one of them is gone. Without any, the request ends.
    pub(super) fn renew_request(&mut self, index: usize, chat: &str) {
        let Some(place) = self.place(index, chat) else { return };
        let state = &mut self.networks[index].chats[place];
        let Some(first) = state.first_line else { return };
        match self.store.newest_message(state.id, first) {
            Ok(Some(line)) => {
                self.change_chat(index, chat, |chat| chat.request = Some(line));
            }
            Ok(None) => {
                if let Err(reason) = self.delete_request(index, chat) {
                    self.problem(None, None, None, reason);
                }
            }
            Err(error) => self.store_failed(&error),
        }
    }
}

/// The account of someone in the channels of the user, or in the last answer of the server.
pub(super) fn account(network: &NetworkState, nick: &str) -> Option<String> {
    let channels = network.client.shared_channels(nick);
    let member = channels.into_iter().find_map(|(_, member)| member.account.clone());
    member.or_else(|| network.people.account(&network.client.support().fold(nick)))
}
