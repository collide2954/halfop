//! What Halfop does on a metered connection, such as the one of a phone.

use halfop_irc::Moment;
use halfop_link::{State, WhenMetered};

use super::{Hub, UNTIL_UNMETERED};

impl Hub {
    /// The system says whether the connection of the computer is metered.
    pub fn set_metered(&mut self, is_metered: bool, now: Moment) {
        self.now = now;
        self.is_metered = Some(is_metered);
        self.follow_meter(now);
    }

    /// Whether large things wait until the user asks for them. They also do so after the user connected by hand.
    pub(super) fn loads_less(&self) -> bool {
        self.is_metered == Some(true)
            && self.file.preferences().connections.when_metered != WhenMetered::NoDifference
    }

    /// Disconnects the networks, or brings them back. A network that the user connects by hand stays online.
    pub(super) fn follow_meter(&mut self, now: Moment) {
        let Some(is_metered) = self.is_metered else { return };
        let setting = self.file.preferences().connections.when_metered;
        let is_saving = is_metered && setting == WhenMetered::Disconnect;
        if self.is_saving.replace(is_saving) == Some(is_saving) {
            return;
        }
        for index in 0..self.networks.len() {
            let network = &self.networks[index];
            if !is_saving {
                if network.state == State::Offline && network.offline_until == UNTIL_UNMETERED {
                    self.connect(index, now);
                }
            } else if network.connection.is_some() || network.next_attempt.is_some() {
                let reason = "Halfop saves the metered connection";
                self.pause(index, UNTIL_UNMETERED, reason, None, now);
            }
        }
    }
}
