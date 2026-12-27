//! Which rows the list has, in which order, and which of them the user sees.

use gettextrs::gettext;
use halfop_link::{Chat, Network, Section};

use crate::memory::Memory;
use crate::model::Place;

/// A page of the window that belongs to no network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// Only while someone new waits for an answer.
    Requests,
    #[expect(dead_code, reason = "the page comes next")]
    Mentions,
    #[cfg_attr(not(test), expect(dead_code, reason = "the page comes next"))]
    Saved,
}

/// What a row stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Page(Page),
    /// A chat above all networks.
    Pin(Place),
    /// A chat below its network. The one without a name is the network itself.
    Chat(Place),
    /// The row that shows and hides the detached channels of a network.
    Detached(String),
}

impl Page {
    /// The icon and the title.
    pub fn look(self) -> (&'static str, String) {
        match self {
            Self::Requests => ("contact-new-symbolic", crate::requests::title()),
            // Translators: The page with the messages of all networks that mention the user.
            Self::Mentions => ("mail-unread-symbolic", gettext("Mentions")),
            // Translators: The page with the messages that the user has saved.
            Self::Saved => ("user-bookmarks-symbolic", gettext("Saved")),
        }
    }
}

impl Item {
    /// The chat that this row opens.
    pub const fn place(&self) -> Option<&Place> {
        match self {
            Self::Pin(place) | Self::Chat(place) => Some(place),
            Self::Page(_) | Self::Detached(_) => None,
        }
    }
}

/// What the list shows.
#[derive(Clone, Copy)]
pub struct Content<'a> {
    pub networks: &'a [Network],
    pub open: Option<&'a Place>,
    /// The pages above the chats, each with the number beside it.
    pub pages: &'a [(Page, u32)],
    /// The page that is open in the place of the chat.
    pub page: Option<Page>,
    pub memory: &'a Memory,
}

impl Content<'_> {
    pub fn is_folded(&self, network: &str) -> bool {
        self.memory.folded_networks.contains(network)
    }

    /// The user sees the detached channels of a network.
    pub fn shows_detached(&self, network: &str) -> bool {
        self.memory.open_detached.contains(network)
    }

    /// All rows, and whether the user sees each one.
    pub fn rows(&self) -> Vec<(Item, bool)> {
        let mut rows: Vec<_> =
            self.pages.iter().map(|(page, _)| (Item::Page(*page), true)).collect();
        rows.extend(pins(self.networks).into_iter().map(|place| (Item::Pin(place), true)));
        for network in self.networks {
            let name = &network.name;
            let place = |chat: &Chat| Place { network: name.clone(), chat: chat.name.clone() };
            // The user always sees where they are, and a message for them is never hidden.
            let stays = |chat: &Chat| {
                chat.name.is_empty()
                    || self.open.is_some_and(|open| open.network == *name && open.chat == chat.name)
                    || super::News::of(chat).count > 0
            };
            let is_folded = self.is_folded(name);
            // Someone new stands on the page of the requests.
            let chats = || network.chats.iter().filter(|chat| chat.request.is_none());
            let inside = chats().filter(|chat| chat.section == Section::Network);
            rows.extend(inside.map(|chat| (Item::Chat(place(chat)), !is_folded || stays(chat))));
            let mut detached = chats().filter(|chat| chat.section == Section::Detached).peekable();
            if detached.peek().is_some() {
                rows.push((Item::Detached(name.clone()), !is_folded));
            }
            let is_open = !is_folded && self.shows_detached(name);
            rows.extend(detached.map(|chat| (Item::Chat(place(chat)), is_open || stays(chat))));
        }
        rows
    }

    /// The chats that the user sees, from top to bottom.
    pub fn places(&self) -> Vec<Place> {
        let shown = self.rows().into_iter().filter(|(_, is_shown)| *is_shown);
        shown.filter_map(|(item, _)| item.place().cloned()).collect()
    }
}

/// The pinned chats of all networks in their order.
pub fn pins(networks: &[Network]) -> Vec<Place> {
    let mut pins = Vec::new();
    for network in networks {
        for chat in &network.chats {
            if let Section::Pinned { place } = chat.section
                && chat.request.is_none()
            {
                let chat = Place { network: network.name.clone(), chat: chat.name.clone() };
                pins.push((place, chat));
            }
        }
    }
    pins.sort_by_key(|(place, _)| *place);
    pins.into_iter().map(|(_, chat)| chat).collect()
}

#[cfg(test)]
pub mod tests {
    use halfop_link::State;

    use super::*;

    const PINNED: fn(u32) -> Section = |place| Section::Pinned { place };

    fn network(name: &str, chats: &[(&str, u32, Section)]) -> Network {
        let chats = chats.iter().map(|(name, mentions, section)| Chat {
            name: (*name).to_owned(),
            is_channel: name.starts_with('#'),
            unread: *mentions,
            mentions: *mentions,
            section: *section,
            ..Chat::default()
        });
        Network {
            name: name.to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: std::iter::once(Chat::default()).chain(chats).collect(),
        }
    }

    /// Two networks with two pinned chats and two detached channels.
    pub fn networks() -> [Network; 2] {
        use Section::{Detached, Network};
        [
            network(
                "Libera",
                &[
                    ("#rust", 2, Network),
                    ("#gtk", 0, PINNED(1)),
                    ("#old", 0, Detached),
                    ("beth", 0, Network),
                ],
            ),
            network(
                "OFTC",
                &[("#debian", 0, PINNED(0)), ("#qemu", 0, Network), ("#tor", 0, Detached)],
            ),
        ]
    }

    /// The rows that the user sees. A network has its name, and a pin has a star.
    fn shown(memory: &Memory, open: &str) -> String {
        let networks = networks();
        let open = Place { network: "Libera".to_owned(), chat: open.to_owned() };
        let content = Content {
            networks: &networks,
            open: Some(&open),
            pages: &[(Page::Saved, 0)],
            page: None,
            memory,
        };
        let rows = content.rows().into_iter().filter(|(_, is_shown)| *is_shown);
        let names = rows.map(|(item, _)| match item {
            Item::Page(page) => format!("{page:?}"),
            Item::Pin(place) => format!("*{}", place.chat),
            Item::Chat(place) if place.chat.is_empty() => place.network,
            Item::Chat(place) => place.chat,
            Item::Detached(_) => "(detached)".to_owned(),
        });
        names.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn pins_are_above_all_networks_and_detached_channels_are_hidden() {
        let mut memory = Memory::default();
        assert_eq!(
            shown(&memory, ""),
            "Saved *#debian *#gtk Libera #rust beth (detached) OFTC #qemu (detached)"
        );
        memory.open_detached.insert("OFTC".to_owned());
        assert_eq!(
            shown(&memory, "#old"),
            "Saved *#debian *#gtk Libera #rust beth (detached) #old OFTC #qemu (detached) #tor",
            "the open channel stays visible"
        );
    }

    #[test]
    fn a_folded_network_shows_what_is_for_the_user() {
        let mut memory = Memory::default();
        for name in ["Libera", "OFTC"] {
            memory.folded_networks.insert(name.to_owned());
            memory.open_detached.insert(name.to_owned());
        }
        assert_eq!(shown(&memory, ""), "Saved *#debian *#gtk Libera #rust OFTC");
        assert_eq!(shown(&memory, "beth"), "Saved *#debian *#gtk Libera #rust beth OFTC");
        assert_eq!(
            shown(&memory, "#gtk"),
            "Saved *#debian *#gtk Libera #rust OFTC",
            "one row for a pin"
        );
    }

    #[test]
    fn the_keys_go_through_the_chats_in_the_order_of_the_list() {
        let networks = networks();
        let memory = Memory::default();
        let content =
            Content { networks: &networks, open: None, pages: &[], page: None, memory: &memory };
        let names: Vec<_> = content.places().into_iter().map(|place| place.chat).collect();
        assert_eq!(names, ["#debian", "#gtk", "", "#rust", "beth", "", "#qemu"]);
    }
}
