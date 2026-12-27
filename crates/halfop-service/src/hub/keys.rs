//! The passwords of channels, which stay in the keyring. Halfop looks for one, or asks for it, when a channel wants it.

use halfop_irc::{Key, Moment};
use halfop_link::{Notice, Outside, Password};

use super::{ConnectionId, Effect, Hub};

/// The number of the answer that a channel wants a password, or another one.
pub(super) const WANTS_KEY: u16 = 475;

impl Hub {
    /// Uses a password that the user typed. The keyring gets it once the channel takes it.
    pub(super) fn use_key(&mut self, index: usize, channel: &str, password: Password) {
        self.forget_typed(index, channel);
        let network = &mut self.networks[index];
        network.client.set_key(channel, Some(Key(password.0.clone())));
        network.typed_keys.push((channel.to_owned(), password));
    }

    /// Returns the password that the user typed for a channel, and forgets it here.
    fn forget_typed(&mut self, index: usize, channel: &str) -> Option<Password> {
        let network = &mut self.networks[index];
        let support = network.client.support();
        let is_it = |(other, _): &(String, Password)| support.is_same(other, channel);
        let place = network.typed_keys.iter().position(is_it)?;
        Some(network.typed_keys.swap_remove(place).1)
    }

    /// The user is in the channel, so the password that they typed is right.
    pub(super) fn keep_key(&mut self, index: usize, channel: &str) {
        if let Some(password) = self.forget_typed(index, channel) {
            let network = self.networks[index].settings.name.clone();
            let channel = channel.to_owned();
            self.effects.push_back(Effect::StoreKey { network, channel, password });
        }
    }

    /// The channel wants a password. The first look goes to the keyring.
    pub(super) fn miss_key(&mut self, index: usize, channel: &str, now: Moment) {
        let network = &mut self.networks[index];
        let Some(connection) = network.connection else { return };
        if network.client.key(channel).is_none() {
            let (network, channel) = (network.settings.name.clone(), channel.to_owned());
            self.effects.push_back(Effect::LoadKey { connection, network, channel });
            return;
        }
        network.client.set_key(channel, None);
        self.forget_typed(index, channel);
        self.ask_for_key(index, channel, true, now);
    }

    /// The answer to [`Effect::LoadKey`].
    pub fn key(
        &mut self,
        connection: ConnectionId,
        channel: &str,
        answer: Result<Option<Password>, String>,
        now: Moment,
    ) {
        self.now = now;
        let Some(index) = self.find_connection(connection) else { return };
        let network = &mut self.networks[index];
        if network.client.channel(channel).is_some() || network.client.key(channel).is_some() {
            // The user was faster than the keyring.
            return;
        }
        match answer {
            Ok(Some(Password(key))) => {
                network.client.set_key(channel, Some(Key(key)));
                network.client.join(channel, now);
                self.take(index, now);
            }
            Ok(None) => self.ask_for_key(index, channel, false, now),
            Err(error) => {
                let name = &network.settings.name;
                tracing::warn!("{name}: the keyring cannot be read: {error}");
                self.ask_for_key(index, channel, false, now);
            }
        }
    }

    /// Asks in the windows that wait for the channel. Otherwise, the chat has a button for it.
    fn ask_for_key(&mut self, index: usize, channel: &str, is_wrong: bool, now: Moment) {
        self.fail_channel(index, channel, "The channel needs a password");
        self.has_answer(index, channel, Some("It needs a password"));
        self.keep_chat(index, channel);
        self.change_chat(index, channel, |chat| chat.outside = Some(Outside::Password));
        let network = self.networks[index].settings.name.clone();
        for window in self.take_wishes(index, channel) {
            let (network, channel) = (network.clone(), channel.to_owned());
            self.answer(window, Notice::AskPassword { network, channel, is_wrong });
        }
        self.save_channels(index);
        self.take(index, now);
    }
}
