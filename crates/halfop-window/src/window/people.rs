//! Opens the cards of people.

use std::rc::Weak;

use halfop_link::{Person, State};

use super::Window;
use crate::people::{Handlers, People};

impl Window {
    pub(super) fn people(frame: &adw::ApplicationWindow, weak: &Weak<Self>) -> People {
        let (sender, opener) = (weak.clone(), weak.clone());
        People::new(
            frame,
            Handlers {
                send: Box::new(move |request| {
                    if let Some(window) = sender.upgrade() {
                        window.link.send(request);
                    }
                }),
                open: Box::new(move |place, line| {
                    if let Some(window) = opener.upgrade() {
                        window.open_found(place, line);
                    }
                }),
            },
        )
    }

    /// Asks for the card of a person in the open chat.
    pub(super) fn ask_person(&self, nick: &str) {
        let network = self.model.borrow().open.as_ref().map(|open| open.place.network.clone());
        if let Some(network) = network {
            self.people.ask(network, nick.to_owned());
        }
    }

    pub(super) fn show_person(&self, network: &str, person: &Person) {
        let is_online = {
            let model = self.model.borrow();
            model.network(network).is_some_and(|network| network.state == State::Online)
        };
        self.people.answer(network, person, is_online, &self.clock.borrow());
    }
}
