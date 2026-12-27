//! The list of all channels of a server.

use halfop_irc::{ListEnd, Listed, Moment};
use halfop_link::{ListedChannel, Notice, State};

use super::{Hub, WindowId};
use crate::notifications::plain;

/// A list that is older gets a newer one, in seconds.
const OLD: i64 = 24 * 60 * 60;
/// The channels in one notice.
const PART: usize = 1_000;

/// A list that comes from the server now.
#[derive(Debug)]
pub struct Listing {
    /// The windows that show the list.
    windows: Vec<WindowId>,
    channels: Vec<ListedChannel>,
    /// The windows show an earlier list until this one is complete.
    has_earlier: bool,
}

impl Hub {
    /// Shows the kept list, and asks the server if there is none, if it is old, or if the user wants a new one.
    pub(super) fn show_channels(
        &mut self,
        window: WindowId,
        index: usize,
        is_new: bool,
        now: Moment,
    ) {
        let kept =
            self.lists.as_ref().and_then(|lists| lists.read(&self.networks[index].settings.host));
        let time = kept.as_ref().map(|(time, _)| *time);
        if let Some((_, channels)) = kept.filter(|_| !is_new) {
            self.send_channels(&[window], index, &channels);
        }
        let loads_less = self.loads_less();
        let network = &mut self.networks[index];
        let is_old = time.is_none_or(|time| (now.time.as_second() - time).abs() > OLD);
        let waits = is_old && !is_new && loads_less;
        let mut problem = None;
        if let Some(listing) = &mut network.listing {
            if !listing.windows.contains(&window) {
                listing.windows.push(window);
                if !listing.has_earlier {
                    let channels = listing.channels.clone();
                    self.send_channels(&[window], index, &channels);
                }
            }
        } else if (is_new || (is_old && !waits)) && network.state == State::Online {
            let (windows, channels) = (vec![window], Vec::new());
            network.listing = Some(Listing { windows, channels, has_earlier: time.is_some() });
            network.client.list_channels(now);
            self.take(index, now);
        } else if network.state != State::Online && (is_new || time.is_none()) {
            problem = Some("You are not connected to this network".to_owned());
        }
        self.send_list_state(&[window], index, time, problem);
    }

    /// A part of the list has come.
    pub(super) fn channels_listed(&mut self, index: usize, channels: Vec<Listed>) {
        let Some(listing) = &mut self.networks[index].listing else { return };
        let channels: Vec<_> = channels
            .into_iter()
            .map(|Listed { name, members, topic }| {
                let topic = plain(&topic).trim().to_owned();
                ListedChannel { name, members, topic }
            })
            .collect();
        let is_first = listing.channels.is_empty();
        listing.channels.extend_from_slice(&channels);
        if !listing.has_earlier {
            let windows = listing.windows.clone();
            self.send_part(&windows, index, is_first, channels);
        }
    }

    pub(super) fn list_ended(&mut self, index: usize, end: ListEnd, now: Moment) {
        let network = &mut self.networks[index];
        let Some(Listing { windows, channels, has_earlier }) = network.listing.take() else {
            return;
        };
        let host = network.settings.host.clone();
        let name = &network.settings.name;
        let (time, problem) = match end {
            ListEnd::Complete => {
                let time = now.time.as_second();
                tracing::info!("{name}: {} channels in the list", channels.len());
                if let Some(Err(error)) =
                    self.lists.as_ref().map(|lists| lists.write(&host, time, &channels))
                {
                    tracing::warn!(%error, "the list of channels is not kept");
                }
                if has_earlier || channels.is_empty() {
                    self.send_channels(&windows, index, &channels);
                }
                (Some(time), None)
            }
            ListEnd::Refused(text) => (None, Some(text)),
            ListEnd::Silent => (None, Some("The server stopped sending the list".to_owned())),
        };
        // The windows still show the earlier list after a problem.
        let earlier = || self.lists.as_ref()?.read(&host).map(|(time, _)| time);
        let time = time.or_else(|| has_earlier.then(earlier).flatten());
        self.send_list_state(&windows, index, time, problem);
    }

    fn send_channels(&mut self, windows: &[WindowId], index: usize, channels: &[ListedChannel]) {
        if channels.is_empty() {
            self.send_part(windows, index, true, Vec::new());
        }
        for (number, part) in channels.chunks(PART).enumerate() {
            self.send_part(windows, index, number == 0, part.to_vec());
        }
    }

    fn send_part(
        &mut self,
        windows: &[WindowId],
        index: usize,
        is_first: bool,
        channels: Vec<ListedChannel>,
    ) {
        let network = self.networks[index].settings.name.clone();
        let notice = Notice::Channels { network, is_first, channels };
        for window in windows {
            self.answer(*window, notice.clone());
        }
    }

    fn send_list_state(
        &mut self,
        windows: &[WindowId],
        index: usize,
        time: Option<i64>,
        problem: Option<String>,
    ) {
        let network = &self.networks[index];
        let is_loading = network.listing.is_some();
        let is_metered = !is_loading && time.is_none() && problem.is_none();
        let network = network.settings.name.clone();
        let notice = Notice::ListState { network, time, is_loading, is_metered, problem };
        for window in windows {
            self.answer(*window, notice.clone());
        }
    }
}
