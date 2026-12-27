//! The times at which the user was not in a channel. A line in the channel shows each of them.
//!
//! A private chat has no such line, because the other person hears from the server that the user is not there.

use std::time::Duration;

use halfop_irc::Moment;
use halfop_link::{Kind, Notice};

use super::{Hub, server_line};

/// A shorter absence is not worth a line, in milliseconds.
const SHORT: i64 = 60_000;
/// Halfop notes at most this often that the user is still online.
const PAUSE: Duration = Duration::from_secs(60);

/// The user is not in a channel, but will return with the next connection.
#[derive(Clone, Copy, Debug)]
pub struct Absence {
    /// Milliseconds since 1970.
    pub since: i64,
    /// Halfop ended without a goodbye. The user should then also see a short absence.
    pub is_crash: bool,
}

impl Hub {
    /// The server just wrote something, so the user is online.
    pub(super) fn is_online(&mut self, index: usize, now: Moment) {
        let network = &mut self.networks[index];
        if network.online.is_none() {
            return;
        }
        network.heard = Some(now.time.as_millisecond());
        if network.noted.is_none_or(|noted| now.at.duration_since(noted) >= PAUSE) {
            network.noted = Some(now.at);
            self.note(index, now.time.as_millisecond(), true);
        }
    }

    /// The connection ends. Call this before the network forgets that it was online.
    pub(super) fn goes_offline(&mut self, index: usize, since: i64) {
        let network = &mut self.networks[index];
        network.noted = None;
        network.people.disconnected();
        self.forget_presence(index);
        let network = &mut self.networks[index];
        if network.online.is_none() {
            return;
        }
        for chat in network.chats.iter_mut().filter(|chat| chat.chat.is_channel) {
            if chat.chat.is_joined {
                chat.absence = Some(Absence { since, is_crash: false });
            }
        }
        self.note(index, since, false);
    }

    fn note(&self, index: usize, until: i64, is_online: bool) {
        let name = &self.networks[index].settings.name;
        if let Err(error) = self.store.set_online(name, until, is_online) {
            tracing::warn!(%error, "the time of the connection cannot be saved");
        }
    }

    /// The user is back in a channel.
    pub(super) fn show_absence(&mut self, index: usize, place: usize, now: Moment) {
        let state = &mut self.networks[index].chats[place];
        let Some(Absence { mut since, is_crash }) = state.absence.take() else { return };
        let is_short = now.time.as_millisecond() - since < SHORT;
        // An empty chat has nothing before the absence.
        if (is_short && !is_crash) || state.last_time == 0 {
            return;
        }
        let (id, chat) = (state.id, state.chat.name.clone());
        let last = self.store.lines(id, None, 1).ok().and_then(|mut lines| lines.pop());
        let mut is_one = true;
        if let Some(last) = last
            && let Kind::Absence { since: first, .. } = last.kind
            && self.store.delete_line(last.id).is_ok()
        {
            (since, is_one) = (first, false);
            let network = self.networks[index].settings.name.clone();
            self.tell(Notice::LineRemoved { network, chat: chat.clone(), line: last.id });
        }
        let line = server_line(String::new(), now);
        self.line(index, &chat, line, Kind::Absence { since, is_one }, now);
        self.networks[index].chats[place].has_returned = true;
    }

    /// Whether the line says that the user joined a channel, and the line about the absence says it already.
    pub(super) fn is_return(&mut self, index: usize, chat: &str, line: &halfop_irc::Line) -> bool {
        if line.kind != halfop_irc::Kind::Join || !line.is_own {
            return false;
        }
        let network = &mut self.networks[index];
        let folded = network.client.support().fold(chat);
        let state = network.chats.iter_mut().find(|state| state.folded == folded);
        state.is_some_and(|state| std::mem::take(&mut state.has_returned))
    }
}
