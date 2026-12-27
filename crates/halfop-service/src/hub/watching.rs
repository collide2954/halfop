//! Whether the people with a private chat are online.

use halfop_irc::Moment;

use super::Hub;

impl Hub {
    /// Tells the client which people have a chat, and returns whether it did not know this yet.
    pub(super) fn watch_people(&mut self, index: usize, now: Moment) -> bool {
        let network = &mut self.networks[index];
        let people = network.chats.iter().map(|chat| &chat.chat);
        let people = people.filter(|chat| !chat.is_channel && !chat.name.is_empty());
        let nicks = people.map(|chat| &chat.name);
        if nicks.clone().eq(network.client.watched()) {
            return false;
        }
        let nicks = nicks.cloned().collect();
        network.client.watch(nicks, now);
        true
    }

    /// Someone came, or left the network.
    pub(super) fn set_presence(&mut self, index: usize, nick: &str, is_online: bool) {
        let Some(place) = self.place(index, nick) else { return };
        let chat = &self.networks[index].chats[place].chat;
        if !chat.is_channel && chat.is_offline == is_online {
            self.change_chat(index, nick, |chat| chat.is_offline = !is_online);
        }
    }

    /// Someone does something, so they are online. This also works where the server does not say who comes.
    pub(super) fn notice_presence(&mut self, index: usize, line: &halfop_irc::Line) {
        let is_unknown = self.networks[index].chats.iter().any(|chat| chat.chat.is_offline);
        if is_unknown && !line.is_old && !line.is_own && line.kind != halfop_irc::Kind::Quit {
            self.set_presence(index, &line.nick, true);
        }
    }

    /// Without a connection, nobody knows who is online.
    pub(super) fn forget_presence(&mut self, index: usize) {
        let chats = self.networks[index].chats.iter().map(|chat| &chat.chat);
        let offline: Vec<_> =
            chats.filter(|chat| chat.is_offline).map(|chat| chat.name.clone()).collect();
        for nick in offline {
            self.set_presence(index, &nick, true);
        }
    }
}
