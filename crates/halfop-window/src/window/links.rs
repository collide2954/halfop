//! Follows a link of another program, such as `irc://irc.libera.chat/#fedora`.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Network, Request, State};

use super::Window;
use crate::dialogs;
use crate::irc_address::Address;
use crate::model::Place;

/// What a link needs.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    /// The user is already there.
    Open(Place),
    /// The user has to confirm it, because any page can have such a link.
    Ask { network: String, is_offline: bool },
    /// The network is new, so the form asks for the rest.
    Add,
}

fn way(address: &Address, networks: &[Network]) -> Way {
    let known = || networks.iter().filter(|network| address.is_on(&network.host));
    let open = known().find_map(|network| {
        let is_there = |name: &str| name.eq_ignore_ascii_case(&address.chat);
        let chat = network.chats.iter().find(|chat| is_there(&chat.name) && chat.is_joined)?;
        Some(Place { network: network.name.clone(), chat: chat.name.clone() })
    });
    if let Some(place) = open {
        return Way::Open(place);
    }
    // The same network can be there twice, with two nicks.
    let is_offline = |network: &&Network| network.state == State::Offline;
    let network = known().find(|network| !is_offline(network)).or_else(|| known().next());
    network.map_or(Way::Add, |network| Way::Ask {
        network: network.name.clone(),
        is_offline: is_offline(&network),
    })
}

fn question(address: &Address, network: &str, is_offline: bool) -> adw::AlertDialog {
    let (heading, yes) = if address.is_channel() {
        (gettext("Join {chat}?"), gettext("_Join"))
    } else {
        (gettext("Open a Chat with {chat}?"), gettext("_Open"))
    };
    let mut body = gettext("A link from another program asks for this, on {network}.");
    if is_offline {
        body = format!("{body} {}", gettext("Halfop then connects to the network."));
    }
    let question = adw::AlertDialog::builder()
        .heading(heading.replace("{chat}", &address.chat))
        .body(body.replace("{network}", network))
        .close_response("cancel")
        .default_response("yes")
        .build();
    question.add_responses(&[("cancel", &gettext("_Cancel")), ("yes", &yes)]);
    question.set_response_appearance("yes", adw::ResponseAppearance::Suggested);
    question
}

impl Window {
    /// Without the networks, the link waits for them.
    pub fn open_address(self: &Rc<Self>, address: Address) {
        self.address.replace(Some(address));
        self.follow_address();
    }

    /// A link that Halfop cannot read does nothing, and the user learns why.
    pub fn refuse_address(&self) {
        let toast = adw::Toast::new(&gettext("This link has no valid IRC address"));
        self.conversation.notices.add_toast(toast);
    }

    pub(super) fn follow_address(self: &Rc<Self>) {
        if !self.model.borrow().is_known {
            return;
        }
        let Some(address) = self.address.take() else { return };
        let way = way(&address, &self.model.borrow().networks);
        match way {
            Way::Open(place) => self.go_to(place, None),
            Way::Add => {
                let networks = &self.model.borrow().networks;
                if networks.is_empty() {
                    self.setup.suggest(&address);
                } else {
                    self.networks.add_of(networks, &address);
                }
            }
            Way::Ask { network, is_offline } => {
                let question = question(&address, &network, is_offline);
                let weak = Rc::downgrade(self);
                question.connect_response(Some("yes"), move |_, _| {
                    let Some(window) = weak.upgrade() else { return };
                    let (network, chat) = (network.clone(), address.chat.clone());
                    if is_offline {
                        window.link.send(Request::Connect { network: network.clone() });
                    }
                    if address.is_channel() {
                        let password = None;
                        window.link.send(Request::Join { network, channel: chat, password });
                    } else {
                        window.talk_to(network, &chat);
                    }
                });
                dialogs::ask(&question, &self.frame);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use halfop_link::Chat;

    use super::*;

    fn network(name: &str, host: &str, state: State, chats: &[(&str, bool)]) -> Network {
        let chat = |(name, is_joined): &(&str, bool)| Chat {
            name: (*name).to_owned(),
            is_channel: name.starts_with('#'),
            is_joined: *is_joined,
            ..Chat::default()
        };
        Network {
            name: name.to_owned(),
            host: host.to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            chats: chats.iter().map(chat).collect(),
        }
    }

    #[test]
    fn a_link_opens_asks_or_adds() {
        let networks = [
            network("Work", "irc.libera.chat", State::Offline, &[("", true)]),
            network(
                "Libera.Chat",
                "irc.libera.chat",
                State::Online,
                &[("", true), ("#Fedora", true), ("#gtk", false)],
            ),
            network("OFTC", "irc.oftc.net", State::Offline, &[]),
        ];
        let way = |link: &str| way(&Address::read(link).unwrap(), &networks);
        let ask = |network: &str, is_offline| Way::Ask { network: network.to_owned(), is_offline };
        let fedora = Place { network: "Libera.Chat".to_owned(), chat: "#Fedora".to_owned() };
        assert_eq!(way("irc://libera.chat/fedora"), Way::Open(fedora));
        assert_eq!(way("irc://libera.chat/gtk"), ask("Libera.Chat", false), "left before");
        assert_eq!(way("ircs://irc.oftc.net/debian"), ask("OFTC", true));
        assert_eq!(way("ircs://irc.example.org/debian"), Way::Add);
    }
}
