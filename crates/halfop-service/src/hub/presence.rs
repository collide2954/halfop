//! Tells the networks when the user is away.

use halfop_irc::Moment;

use super::Hub;

/// The text for others while the user is away without a text of their own.
const AWAY: &str = "Away";

/// Who decides about the state of the user on a network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presence {
    #[default]
    Here,
    /// The screen is locked, or nobody uses the computer.
    AwayByItself,
    /// The user typed a command, so only another command changes it.
    AwayByHand,
}

impl Hub {
    /// The user left the computer or came back.
    pub fn set_present(&mut self, is_present: bool, now: Moment) {
        self.now = now;
        self.is_present = is_present;
        self.follow_presence(now);
    }

    /// Tells each network the state of the user, unless it knows it or the user has decided it by hand.
    pub(super) fn follow_presence(&mut self, now: Moment) {
        let is_away = !self.is_present && self.file.preferences().privacy.away_when_locked;
        let text = self.away_text();
        for index in 0..self.networks.len() {
            let network = &mut self.networks[index];
            match (network.presence, is_away) {
                (Presence::Here, true) => {
                    network.presence = Presence::AwayByItself;
                    network.client.set_away(Some(&text), false, now);
                }
                (Presence::AwayByItself, false) => {
                    network.presence = Presence::Here;
                    network.client.set_away(None, false, now);
                }
                _ => continue,
            }
            self.take(index, now);
        }
    }

    /// The user typed that they leave. The screen decides again after they typed that they are back.
    pub(super) fn leave(&mut self, index: usize, text: Option<&str>, now: Moment) {
        let usual = self.away_text();
        let network = &mut self.networks[index];
        network.presence = Presence::AwayByHand;
        network.client.set_away(Some(text.unwrap_or(&usual)), true, now);
        self.take(index, now);
    }

    pub(super) fn come_back(&mut self, index: usize, now: Moment) {
        let network = &mut self.networks[index];
        network.presence = Presence::Here;
        network.client.set_away(None, true, now);
        self.take(index, now);
    }

    fn away_text(&self) -> String {
        self.file.preferences().privacy.away_text.clone().unwrap_or_else(|| AWAY.to_owned())
    }
}
