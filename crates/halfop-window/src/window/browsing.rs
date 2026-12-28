//! Opens the list of all channels of a network.

use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use halfop_link::{NetworkSettings, Notice, Request, State};

use super::Window;
use crate::channels::{Channels, Handlers};
use crate::dialogs;
use crate::model::Place;
use crate::setup::Setup;

impl Window {
    /// The form for the first network, with an explanation.
    pub(super) fn first_form(weak: &Weak<Self>) -> Setup {
        let weak = weak.clone();
        let setup = Setup::new(Vec::new(), move |request| {
            if let Some(window) = weak.upgrade() {
                window.add_first(request);
            }
        });
        setup.explain();
        setup
    }

    /// Sends the first form. A network without a channel says nothing, so its list of channels opens later.
    pub(super) fn add_first(&self, request: Request) {
        if let Request::AddNetwork { settings: NetworkSettings { name, channels, .. }, .. } =
            &request
        {
            self.first.replace(channels.is_empty().then(|| name.clone()));
        }
        self.link.send(request);
    }

    /// Opens the list of the first network as soon as it is online.
    pub(super) fn browse_first(self: &Rc<Self>, network: &str) {
        let is_first = self.first.borrow().as_deref() == Some(network);
        let (is_online, is_empty) = {
            let model = self.model.borrow();
            let Some(network) = model.network(network) else { return };
            // The link of another program can have asked for a channel in the meantime.
            let is_empty = network.chats.iter().all(|chat| !chat.is_channel);
            (network.state == State::Online, is_empty)
        };
        if !is_first || !is_online {
            return;
        }
        self.first.take();
        if is_empty && self.frame.visible_dialog().is_none() {
            self.browse(network, "");
        }
    }

    /// Opens the list with this search.
    pub(super) fn browse(self: &Rc<Self>, network: &str, search: &str) {
        if self.model.borrow().network(network).is_none() || self.frame.visible_dialog().is_some() {
            return;
        }
        let (opener, loader) = (Rc::downgrade(self), Rc::downgrade(self));
        let (place, name) = (network.to_owned(), network.to_owned());
        let handlers = Handlers {
            open: Box::new(move |channel| {
                if let Some(window) = opener.upgrade() {
                    window.open_listed(&place, channel);
                }
            }),
            load: Box::new(move || {
                if let Some(window) = loader.upgrade() {
                    window.link.send(Request::Channels { network: name.clone(), is_new: true });
                }
            }),
        };
        let channels = Channels::new(network, handlers);
        channels.search_for(search);
        let weak = Rc::downgrade(self);
        channels.dialog.connect_closed(move |_| {
            if let Some(window) = weak.upgrade() {
                window.channels.take();
            }
        });
        dialogs::open(&channels.dialog, &self.frame);
        self.channels.replace(Some(channels));
        self.link.send(Request::Channels { network: network.to_owned(), is_new: false });
    }

    /// Goes to a channel of the list, which can have its name in other letters than the chat.
    fn open_listed(&self, network: &str, channel: &str) {
        let known = {
            let model = self.model.borrow();
            let chats = model.network(network).map(|network| network.chats.as_slice());
            let is_same = |name: &str| name.to_lowercase() == channel.to_lowercase();
            let chat = chats.unwrap_or_default().iter().find(|chat| is_same(&chat.name));
            chat.filter(|chat| chat.is_joined).map(|chat| chat.name.clone())
        };
        let network = network.to_owned();
        match known {
            Some(chat) => self.open_or_join(Place { network, chat }),
            None => self.link.send(Request::Join {
                network,
                channel: channel.to_owned(),
                password: None,
            }),
        }
    }

    /// The dialog, if it shows this network.
    fn channels_of(&self, network: &str) -> Option<Rc<Channels>> {
        self.channels.borrow().clone().filter(|channels| channels.network == network)
    }

    /// Handles what the background part says about a list.
    pub(super) fn hear_channels(self: &Rc<Self>, notice: Notice) {
        match notice {
            Notice::Channels { network, is_first, channels } => {
                if let Some(dialog) = self.channels_of(&network) {
                    dialog.add(is_first, channels);
                }
            }
            Notice::ListState { .. } => self.show_list(&notice),
            Notice::ShowChannels { network, search } => self.browse(&network, &search),
            Notice::Joined { network, count, refusals } => {
                self.show_arrival(&network, count, &refusals);
            }
            Notice::AskPassword { network, channel, is_wrong } => {
                self.ask_for_password(Place { network, chat: channel }, is_wrong);
            }
            _ => {}
        }
    }

    fn show_list(&self, notice: &Notice) {
        let Notice::ListState { network, time, is_loading, is_metered, problem } = notice else {
            return;
        };
        let Some(dialog) = self.channels_of(network) else { return };
        let joined: Vec<_> = {
            let model = self.model.borrow();
            let chats = model.network(network).map(|network| network.chats.as_slice());
            let joined = chats.unwrap_or_default().iter().filter(|chat| chat.is_joined);
            joined.map(|chat| chat.name.to_lowercase()).collect()
        };
        let now = glib::real_time() / 1_000_000;
        let is_joined = |name: &str| joined.contains(&name.to_lowercase());
        dialog.show(*time, *is_loading, *is_metered, problem.as_deref(), now, is_joined);
    }
}
