//! The way into a list of channels that the user pasted.

use halfop_irc::Moment;
use halfop_link::{Notice, Refusal};

use super::{Hub, WindowId};

/// The channels of a list, until each of them has an answer.
#[derive(Debug)]
pub(super) struct Arrival {
    window: WindowId,
    waiting: Vec<String>,
    count: u32,
    refusals: Vec<Refusal>,
}

impl Hub {
    pub(super) fn join_all(
        &mut self,
        window: WindowId,
        index: usize,
        channels: Vec<String>,
        now: Moment,
    ) {
        let network = &mut self.networks[index];
        let mut arrival = network.arrival.take().unwrap_or_else(|| Arrival {
            window,
            waiting: Vec::new(),
            count: 0,
            refusals: Vec::new(),
        });
        arrival.window = window;
        let support = network.client.support();
        let mut new: Vec<String> = Vec::new();
        for channel in channels {
            let is_known = |other: &String| support.is_same(other, &channel);
            if !support.is_channel(&channel) || !support.is_valid_channel(&channel) {
                let reason = "This is not a name of a channel".to_owned();
                arrival.refusals.push(Refusal { channel, reason });
            } else if network.client.channel(&channel).is_some() {
                arrival.count += 1;
            } else if !arrival.waiting.iter().chain(&new).any(is_known) {
                new.push(channel);
            }
        }
        arrival.waiting.extend(new.iter().cloned());
        network.client.join_all(new, now);
        network.arrival = Some(arrival);
        self.follow_arrival(index);
        self.save_channels(index);
        self.take(index, now);
    }

    /// The network gave its answer for a channel, which can be one of a list. The result says whether it was.
    pub(super) fn has_answer(&mut self, index: usize, channel: &str, reason: Option<&str>) -> bool {
        let network = &mut self.networks[index];
        let Some(arrival) = &mut network.arrival else { return false };
        let support = network.client.support();
        let Some(place) = arrival.waiting.iter().position(|other| support.is_same(other, channel))
        else {
            return false;
        };
        let channel = arrival.waiting.swap_remove(place);
        match reason {
            Some(reason) => {
                arrival.refusals.push(Refusal { channel, reason: reason.to_owned() });
            }
            None => arrival.count += 1,
        }
        self.follow_arrival(index);
        true
    }

    /// The user closed a channel before the answer came.
    pub(super) fn leave_arrival(&mut self, index: usize, channel: &str) {
        let network = &mut self.networks[index];
        let support = network.client.support();
        if let Some(arrival) = &mut network.arrival {
            arrival.waiting.retain(|other| !support.is_same(other, channel));
            self.follow_arrival(index);
        }
    }

    /// The network leads the user into another channel, so the answer comes for that one.
    pub(super) fn leads_to(&mut self, index: usize, from: &str, to: &str) {
        let network = &mut self.networks[index];
        let support = network.client.support();
        if let Some(arrival) = &mut network.arrival
            && let Some(channel) =
                arrival.waiting.iter_mut().find(|other| support.is_same(other, from))
        {
            to.clone_into(channel);
        }
    }

    /// Tells the window once the last answer is there.
    fn follow_arrival(&mut self, index: usize) {
        let state = &mut self.networks[index];
        let Some(arrival) = state.arrival.take_if(|arrival| arrival.waiting.is_empty()) else {
            return;
        };
        let network = state.settings.name.clone();
        let Arrival { window, count, refusals, .. } = arrival;
        self.answer(window, Notice::Joined { network, count, refusals });
    }
}
