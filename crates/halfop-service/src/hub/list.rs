//! The list of chats as the user arranges it, and the quiet chats.

use std::time::{Duration, Instant};

use halfop_irc::Moment;
use halfop_link::{Mute, Notice, Section};

use super::Hub;
use crate::notifications::Subject;

impl Hub {
    /// Makes a chat quiet, or ends that. A notification that the chat would no longer show goes away.
    pub(super) fn mute(&mut self, index: usize, name: &str, mute: Option<Mute>) {
        let Some(place) = self.place(index, name) else { return };
        let network = self.networks[index].settings.name.clone();
        let state = &mut self.networks[index].chats[place];
        state.chat.mute = mute;
        let (id, chat) = (state.id, state.chat.clone());
        if chat.count() == 0 {
            self.notifications
                .remove(&Subject { network: network.clone(), chat: chat.name.clone() });
        }
        if let Err(error) = self.store.mute(id, mute) {
            self.store_failed(&error);
        }
        self.tell(Notice::Chat { network, chat });
    }

    /// When the next quiet chat speaks again.
    pub(super) fn next_unmute(&self) -> Option<Instant> {
        let chats = self.networks.iter().flat_map(|network| &network.chats);
        let ends = chats.filter_map(|chat| chat.chat.mute?.until);
        let seconds = ends.min()? - self.now.time.as_second();
        Some(self.now.at + Duration::from_secs(u64::try_from(seconds).unwrap_or_default()))
    }

    /// Lets the chats speak again whose time is over.
    pub(super) fn end_mutes(&mut self, now: Moment) {
        for index in 0..self.networks.len() {
            let chats = self.networks[index].chats.iter();
            let is_over =
                |mute: Mute| mute.until.is_some_and(|until| until <= now.time.as_second());
            let over = chats.filter(|chat| chat.chat.mute.is_some_and(is_over));
            let names: Vec<_> = over.map(|chat| chat.chat.name.clone()).collect();
            for name in names {
                self.mute(index, &name, None);
            }
        }
    }

    /// Moves a chat to another part of the list.
    pub(super) fn arrange(
        &mut self,
        index: usize,
        name: &str,
        section: Section,
    ) -> Result<(), String> {
        let Some(place) = self.place(index, name).filter(|_| !name.is_empty()) else {
            return Err(format!("{name} is not open"));
        };
        let chat = &self.networks[index].chats[place].chat;
        if section == Section::Detached && !chat.is_channel {
            return Err("Only a channel can be detached".to_owned());
        }
        let mut pins = self.pins();
        pins.retain(|pin| *pin != (index, place));
        if let Section::Pinned { place: wanted } = section {
            let wanted = usize::try_from(wanted).unwrap_or(usize::MAX).min(pins.len());
            pins.insert(wanted, (index, place));
        } else {
            self.set_section(index, place, section);
        }
        for ((index, place), pin) in pins.into_iter().zip(0..) {
            self.set_section(index, place, Section::Pinned { place: pin });
        }
        Ok(())
    }

    /// The pinned chats in their order, each with the place of its network.
    fn pins(&self) -> Vec<(usize, usize)> {
        let mut pins = Vec::new();
        for (index, network) in self.networks.iter().enumerate() {
            for (place, chat) in network.chats.iter().enumerate() {
                if let Section::Pinned { place: pin } = chat.chat.section {
                    pins.push((pin, index, place));
                }
            }
        }
        pins.sort_unstable();
        pins.into_iter().map(|(_, index, place)| (index, place)).collect()
    }

    pub(super) fn set_section(&mut self, index: usize, place: usize, section: Section) {
        let state = &mut self.networks[index].chats[place];
        if state.chat.section == section {
            return;
        }
        state.chat.section = section;
        let (id, chat) = (state.id, state.chat.clone());
        if let Err(error) = self.store.set_section(id, section) {
            self.store_failed(&error);
        }
        let network = self.networks[index].settings.name.clone();
        self.tell(Notice::Chat { network, chat });
    }

    /// Counts everything as read in one network, or in all of them.
    pub(super) fn see_all(&mut self, network: Option<&str>) {
        let mut unread = Vec::new();
        for state in &self.networks {
            let name = &state.settings.name;
            if network.is_none_or(|network| network == name) {
                let chats = state.chats.iter().filter(|chat| chat.chat.unread > 0);
                unread.extend(chats.map(|chat| (name.clone(), chat.chat.name.clone(), chat.id)));
            }
        }
        for (network, chat, id) in unread {
            match self.store.last_line(id) {
                Ok(line) => self.seen(&network, &chat, line),
                Err(error) => self.store_failed(&error),
            }
        }
    }

    /// Makes a line and those after it new again. Their notification does not come back.
    pub(super) fn unsee(&mut self, index: usize, name: &str, line: i64) {
        let Some(place) = self.place(index, name) else { return };
        let state = &mut self.networks[index].chats[place];
        let stored =
            self.store.set_unseen(state.id, line).and_then(|()| self.store.unread(state.id));
        match stored {
            Ok((unread, mentions)) => {
                state.chat.seen = state.chat.seen.min(line - 1);
                (state.chat.unread, state.chat.mentions) = (unread, mentions);
                let chat = state.chat.clone();
                let network = self.networks[index].settings.name.clone();
                self.tell(Notice::Chat { network, chat });
            }
            Err(error) => self.store_failed(&error),
        }
    }

    /// Puts a chat before another one of its network, or at the end. The page of the network stays the first.
    pub(super) fn move_chat(&mut self, index: usize, name: &str, before: Option<&str>) {
        let Some(from) = self.place(index, name).filter(|place| *place > 0) else { return };
        let to = match before {
            Some(before) => self.place(index, before).filter(|place| *place > 0),
            None => Some(self.networks[index].chats.len()),
        };
        let Some(to) = to.filter(|to| *to != from) else { return };
        let chats = &mut self.networks[index].chats;
        let chat = chats.remove(from);
        chats.insert(if to > from { to - 1 } else { to }, chat);
        if let Err(error) = self.store.set_order(chats.iter().map(|chat| chat.id)) {
            self.store_failed(&error);
        }
        self.show_network(index);
    }

    /// The place of a chat in its network.
    pub(super) fn place(&self, index: usize, name: &str) -> Option<usize> {
        let network = &self.networks[index];
        let folded = network.client.support().fold(name);
        network.chats.iter().position(|chat| chat.folded == folded)
    }
}
