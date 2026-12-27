//! What happens while the disk is nearly full.
//!
//! The history then keeps new messages in memory, so that other programs can still write their files.

use std::time::{Duration, Instant};

use halfop_irc::Moment;

use super::{Effect, Hub};
use crate::notifications::Subject;

/// With less free space in bytes, new messages stay in memory. They go to the disk once there is a little
/// more, so that a small change does not start it all again.
const LITTLE: u64 = 500_000_000;
const ENOUGH: u64 = 550_000_000;
/// The pause between two measurements while messages arrive, and while they are in memory.
const PAUSE: Duration = Duration::from_secs(10);
const LONG_PAUSE: Duration = Duration::from_secs(60);
/// More lines need too much memory, so they go to the disk after all. They take about 50 MB there.
const MOST_HELD: u32 = 100_000;

impl Hub {
    /// Asks for the free space, but not for each message.
    pub(super) fn measure_room(&mut self, now: Moment) {
        if self.measured.is_none_or(|last| now.at.duration_since(last) >= PAUSE) {
            self.measured = Some(now.at);
            self.effects.push_back(Effect::MeasureRoom);
        }
        if self.store.held().is_some_and(|lines| lines >= MOST_HELD) {
            self.write_held();
            self.hold();
        }
    }

    /// While messages are in memory, the free space matters without a new message too.
    pub(super) fn next_measurement(&self) -> Option<Instant> {
        self.store.held().and(self.measured).map(|last| last + LONG_PAUSE)
    }

    pub(super) fn measure_again(&mut self, now: Moment) {
        if self.next_measurement().is_some_and(|next| next <= now.at) {
            self.measure_room(now);
        }
    }

    /// The answer to [`Effect::MeasureRoom`] in bytes.
    pub fn room(&mut self, free: u64, now: Moment) {
        self.now = now;
        let is_held = self.store.held().is_some();
        if free < LITTLE && !is_held {
            tracing::warn!("the disk has only {} MB of free space", free / 1_000_000);
            self.hold();
        } else if free >= ENOUGH && is_held {
            tracing::info!("the disk has room again");
            self.write_held();
            self.notifications.remove(&Subject::halfop());
        }
    }

    /// Keeps new messages in memory from now on.
    pub(super) fn hold(&mut self) {
        let was_held = self.store.held().is_some();
        if let Err(error) = self.store.hold() {
            // The next measurement tries it again.
            tracing::warn!(%error, "new messages still go to the disk");
        } else if !was_held {
            self.notifications.no_room(self.now.at);
        }
    }

    /// Writes the messages in memory to the disk.
    pub(super) fn write_held(&mut self) {
        if let Err(error) = self.store.release() {
            self.store_failed(&error);
        }
    }
}
