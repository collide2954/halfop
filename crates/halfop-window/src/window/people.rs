//! Opens the cards of people.

use std::rc::Weak;

use gettextrs::gettext;
use halfop_link::{Person, PersonChange, Request, State};

use super::Window;
use crate::model::Pane;
use crate::people::{Handlers, People};

impl Window {
    pub(super) fn people(frame: &adw::ApplicationWindow, weak: &Weak<Self>) -> People {
        let (sender, opener, talker) = (weak.clone(), weak.clone(), weak.clone());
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
                talk: Box::new(move |place| {
                    if let Some(window) = talker.upgrade() {
                        window.talk_to(place.network, &place.chat);
                    }
                }),
            },
        )
    }

    /// Asks for the card of a person in a visible chat.
    pub(super) fn ask_person(&self, pane: Pane, nick: &str) {
        if let Some(place) = self.place_in(pane) {
            self.people.ask(place.network, nick.to_owned());
        }
    }

    /// Shows the same part of a chat with its new lines. A user at the end stays there.
    pub(super) fn show_other_lines(&self, pane: Pane) {
        self.fill_rows(pane);
        let (conversation, rows) = self.talk(pane);
        if conversation.shows_end() {
            conversation.show(0, rows.borrow().list(), true);
        } else {
            conversation.show_in_place(rows.borrow().list());
        }
    }

    /// Hides the messages of someone, and says how they come back.
    pub(super) fn ignore(&self, network: String, nick: String) {
        let title = gettext("You ignore {nick}").replace("{nick}", &nick);
        let request = move |is_ignored| {
            let (network, nick) = (network.clone(), nick.clone());
            let change = PersonChange::Ignore(is_ignored);
            // The background part knows the account.
            Request::ChangePerson { network, nick, account: None, change }
        };
        self.link.send(request(true));
        let toast = adw::Toast::builder()
            .title(title)
            .use_markup(false)
            .button_label(gettext("_Undo"))
            .build();
        let link = self.link.clone();
        toast.connect_button_clicked(move |_| link.send(request(false)));
        self.notices().add_toast(toast);
    }

    pub(super) fn show_person(&self, network: &str, person: &Person) {
        let is_online = {
            let model = self.model.borrow();
            model.network(network).is_some_and(|network| network.state == State::Online)
        };
        self.people.answer(network, person, is_online, &self.clock.borrow());
    }
}
