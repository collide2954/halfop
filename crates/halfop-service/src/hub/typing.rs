//! Knows who writes a message at this moment, and tells others when the user does.

use std::time::Instant;

use halfop_irc::{Moment, Support, Typing};
use halfop_link::Notice;

use super::Hub;
use super::requests::account;

/// A person who writes a message.
#[derive(Debug)]
pub struct Writer {
    chat: String,
    nick: String,
    /// Without another notice, the person no longer writes at this time.
    pub(super) end: Instant,
}

impl Hub {
    /// Takes a notice of another person.
    pub(super) fn typing(
        &mut self,
        index: usize,
        chat: &str,
        nick: &str,
        typing: Typing,
        now: Moment,
    ) {
        if typing == Typing::Done {
            self.has_written(index, chat, nick);
            return;
        }
        let network = &mut self.networks[index];
        let support = network.client.support();
        // A person can open a chat only with a message.
        let folded = support.fold(chat);
        let Some(known) = network.chats.iter().find(|chat| chat.folded == folded) else { return };
        if support.is_channel(chat)
            && !network.client.channel(chat).is_some_and(|channel| channel.has(nick, support))
        {
            return;
        }
        if network.people.is_ignored(support, nick, account(network, nick).as_deref()) {
            return;
        }
        let end = now.at + typing.time();
        let is_same = |writer: &&mut Writer| {
            support.is_same(&writer.chat, chat) && support.is_same(&writer.nick, nick)
        };
        if let Some(writer) = network.writers.iter_mut().find(is_same) {
            writer.end = end;
            return;
        }
        let chat = known.chat.name.clone();
        network.writers.push(Writer { chat: chat.clone(), nick: nick.to_owned(), end });
        let notice = self.writers(index, &chat);
        self.tell(notice);
    }

    /// The person sent the message, or deleted it.
    pub(super) fn has_written(&mut self, index: usize, chat: &str, nick: &str) {
        self.remove_writers(index, |support, writer| {
            support.is_same(&writer.chat, chat) && support.is_same(&writer.nick, nick)
        });
    }

    /// Forgets people who are no longer in a channel, or have another nick there.
    pub(super) fn forget_absent_writers(&mut self, index: usize, channel: &str) {
        let network = &self.networks[index];
        let support = network.client.support();
        let channel_now = network.client.channel(channel);
        let is_there = |nick: &str| channel_now.is_some_and(|channel| channel.has(nick, support));
        let absent: Vec<_> = (network.writers.iter())
            .filter(|writer| support.is_same(&writer.chat, channel) && !is_there(&writer.nick))
            .map(|writer| writer.nick.clone())
            .collect();
        for nick in absent {
            self.has_written(index, channel, &nick);
        }
    }

    /// Removes people, and tells the windows once for each chat.
    pub(super) fn remove_writers(
        &mut self,
        index: usize,
        is_gone: impl Fn(&Support, &Writer) -> bool,
    ) {
        let network = &mut self.networks[index];
        let support = network.client.support();
        let gone = network.writers.extract_if(.., |writer| is_gone(support, writer));
        let mut chats: Vec<_> = gone.map(|writer| writer.chat).collect();
        chats.dedup();
        for chat in chats {
            let notice = self.writers(index, &chat);
            self.tell(notice);
        }
    }

    fn writers(&self, index: usize, chat: &str) -> Notice {
        let network = &self.networks[index];
        let nicks = network.writers.iter().filter(|writer| writer.chat == chat);
        Notice::Typing {
            network: network.settings.name.clone(),
            chat: chat.to_owned(),
            nicks: nicks.map(|writer| writer.nick.clone()).collect(),
        }
    }

    /// Who writes in each chat, for a new window.
    pub(super) fn all_writers(&self) -> Vec<Notice> {
        let mut notices = Vec::new();
        for (index, network) in self.networks.iter().enumerate() {
            let chats = network.chats.iter().map(|chat| &chat.chat.name);
            let is_busy =
                |chat: &&String| network.writers.iter().any(|writer| writer.chat == **chat);
            notices.extend(chats.filter(is_busy).map(|chat| self.writers(index, chat)));
        }
        notices
    }

    /// Tells the others in a chat that the user writes, if the user allows it.
    pub(super) fn set_typing(&mut self, index: usize, chat: &str, is_active: bool, now: Moment) {
        let network = &self.networks[index].settings.name;
        if chat.is_empty() || !self.file.preferences().sends_typing(network, chat) {
            return;
        }
        // Someone new does not learn that the user reads the request.
        let place = self.place(index, chat);
        if place.is_some_and(|place| self.networks[index].chats[place].chat.request.is_some()) {
            return;
        }
        self.networks[index].client.set_typing(chat, is_active, now);
        self.take(index, now);
    }
}
