//! What follows from a crash of the window.

use std::time::Duration;

use halfop_irc::Moment;
use halfop_link::State;

use super::Hub;

/// A window that worked for this long starts a new count.
const GOOD: Duration = Duration::from_secs(60);
/// After so many crashes in a row, the last chat can be the reason for them.
const MANY: u32 = 3;

impl Hub {
    /// The program of a window ended after this time.
    pub fn window_ended(&mut self, age: Duration, has_crashed: bool, now: Moment) {
        self.now = now;
        self.crashes = match self.crashes {
            _ if !has_crashed => 0,
            crashes if age < GOOD => crashes + 1,
            _ => 1,
        };
        // The user can be faster than this news.
        if has_crashed && self.windows.is_empty() {
            let is_online = self.networks.iter().any(|network| network.state == State::Online);
            self.notifications.window_crashed(is_online, self.crashes_often(), now.at);
        }
    }

    /// The next window opens without a chat.
    pub(super) const fn crashes_often(&self) -> bool {
        self.crashes >= MANY
    }
}
