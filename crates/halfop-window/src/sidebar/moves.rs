//! Where a chat goes when the user drags it, or moves it with the keys.

use halfop_link::{Chat, Network, Request, Section};

use super::order::{Item, pins};
use crate::model::Place;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Above,
    Below,
}

/// The place of a chat that the user drags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Between two rows, at one side of this one.
    Beside(Item, Side),
    /// In the part below this row, whose order the user does not choose.
    Into(Item),
}

/// Where a chat can land that is above this row. Nothing changes for a landing beside itself, but the user still sees
/// it.
pub fn landing(networks: &[Network], dragged: &Place, row: &Item, side: Side) -> Option<Landing> {
    let own = chat(networks, dragged).filter(|chat| !chat.name.is_empty())?;
    let can_detach = own.is_channel && !matches!(own.section, Section::Pinned { .. });
    match row {
        Item::Page(_) => None,
        Item::Detached(network) => {
            (*network == dragged.network && can_detach).then(|| Landing::Into(row.clone()))
        }
        Item::Chat(place) if place.network != dragged.network => None,
        // Nothing stands above the name of the network.
        Item::Chat(place) if place.chat.is_empty() => {
            Some(Landing::Beside(row.clone(), Side::Below))
        }
        Item::Chat(place) if chat(networks, place)?.section == Section::Detached => {
            can_detach.then(|| Landing::Into(Item::Detached(place.network.clone())))
        }
        Item::Pin(_) | Item::Chat(_) => Some(Landing::Beside(row.clone(), side)),
    }
}

/// What the background part has to do for a landing.
pub fn requests(networks: &[Network], dragged: &Place, landing: &Landing) -> Vec<Request> {
    let Some(section) = chat(networks, dragged).map(|chat| chat.section) else { return Vec::new() };
    let arrange = |section| {
        let Place { network, chat } = dragged.clone();
        Request::Arrange { network, chat, section }
    };
    match landing {
        Landing::Into(_) if section == Section::Detached => Vec::new(),
        Landing::Into(_) => vec![arrange(Section::Detached)],
        Landing::Beside(Item::Pin(pin), side) => {
            let others: Vec<_> = pins(networks).into_iter().filter(|pin| pin != dragged).collect();
            let index = others.iter().position(|other| other == pin);
            // A chat beside itself stays where it is.
            let Some(index) = index else { return Vec::new() };
            let index = if *side == Side::Below { index + 1 } else { index };
            let section_now = Section::Pinned { place: u32::try_from(index).unwrap_or(u32::MAX) };
            if section == section_now { Vec::new() } else { vec![arrange(section_now)] }
        }
        Landing::Beside(Item::Chat(place), side) => {
            let mut requests = Vec::new();
            if section != Section::Network {
                requests.push(arrange(Section::Network));
            } else if place == dragged {
                return requests;
            }
            let names = inside(networks, &dragged.network);
            let mut others = names.iter().copied().filter(|name| *name != dragged.chat);
            let before = if place.chat.is_empty() {
                others.next()
            } else if *side == Side::Above {
                Some(place.chat.as_str())
            } else {
                others.skip_while(|name| *name != place.chat).nth(1)
            };
            let is_there = section == Section::Network && follower(&names, &dragged.chat) == before;
            if !is_there {
                let Place { network, chat } = dragged.clone();
                requests.push(Request::MoveChat {
                    network,
                    chat,
                    before: before.map(str::to_owned),
                });
            }
            requests
        }
        Landing::Beside(..) => Vec::new(),
    }
}

/// Moves a chat by one place in its part of the list. The detached channels have no order of their own.
pub fn step(networks: &[Network], place: &Place, side: Side) -> Vec<Request> {
    let rows: Vec<_> = match chat(networks, place).map(|chat| chat.section) {
        Some(Section::Pinned { .. }) => pins(networks).into_iter().map(Item::Pin).collect(),
        Some(Section::Network) => inside(networks, &place.network)
            .into_iter()
            .map(|name| Item::Chat(Place { network: place.network.clone(), chat: name.to_owned() }))
            .collect(),
        Some(Section::Detached) | None => return Vec::new(),
    };
    let index = rows.iter().position(|row| row.place() == Some(place));
    let next = index.and_then(|index| match side {
        Side::Above => index.checked_sub(1),
        Side::Below => Some(index + 1),
    });
    let next = next.and_then(|next| rows.get(next).cloned());
    next.map_or_default(|next| requests(networks, place, &Landing::Beside(next, side)))
}

fn chat<'a>(networks: &'a [Network], place: &Place) -> Option<&'a Chat> {
    let network = networks.iter().find(|network| network.name == place.network)?;
    network.chats.iter().find(|chat| chat.name == place.chat)
}

/// The chats that stand below the name of their network.
fn inside<'a>(networks: &'a [Network], name: &str) -> Vec<&'a str> {
    let network = networks.iter().filter(|network| network.name == name);
    let chats = network.flat_map(|network| &network.chats);
    let inside = chats.filter(|chat| !chat.name.is_empty() && chat.section == Section::Network);
    inside.map(|chat| chat.name.as_str()).collect()
}

fn follower<'a>(names: &[&'a str], name: &str) -> Option<&'a str> {
    names.iter().copied().skip_while(|other| *other != name).nth(1)
}

#[cfg(test)]
mod tests {
    use super::super::order::tests::networks;
    use super::*;

    fn place(chat: &str) -> Place {
        let network = if matches!(chat, "#debian" | "#qemu" | "#tor") { "OFTC" } else { "Libera" };
        Place { network: network.to_owned(), chat: chat.to_owned() }
    }

    /// The requests in short form: `0` is a place among the pins, `<` a move before a chat.
    fn short(requests: Vec<Request>) -> String {
        let short = requests.into_iter().map(|request| match request {
            Request::Arrange { chat, section: Section::Pinned { place }, .. } => {
                format!("{chat} pin {place}")
            }
            Request::Arrange { chat, section, .. } => format!("{chat} {section:?}"),
            Request::MoveChat { chat, before, .. } => {
                format!("{chat} < {}", before.unwrap_or_default())
            }
            other => panic!("{other:?}"),
        });
        short.collect::<Vec<_>>().join(", ")
    }

    fn drop_at(chat: &str, row: &Item, side: Side) -> Option<String> {
        let networks = networks();
        let landing = landing(&networks, &place(chat), row, side)?;
        Some(short(requests(&networks, &place(chat), &landing)))
    }

    #[test]
    fn a_dragged_chat_lands_where_the_line_is() {
        use Side::{Above, Below};
        let row = |chat: &str| Item::Chat(place(chat));
        let pin = |chat: &str| Item::Pin(place(chat));
        let is = |text: &str| Some(text.to_owned());
        // The list is #debian, #gtk | Libera: #rust, beth, detached #old | OFTC: #qemu, detached #tor.
        assert_eq!(drop_at("beth", &row("#rust"), Above), is("beth < #rust"));
        assert_eq!(drop_at("#rust", &row("beth"), Below), is("#rust < "));
        assert_eq!(drop_at("#rust", &row("beth"), Above), is(""), "it is there already");
        assert_eq!(drop_at("#rust", &row("#rust"), Below), is(""));
        assert_eq!(drop_at("beth", &row(""), Above), is("beth < #rust"), "below the name");
        assert_eq!(drop_at("#rust", &row("#qemu"), Above), None, "another network");
        assert_eq!(drop_at("#rust", &pin("#gtk"), Above), is("#rust pin 1"));
        assert_eq!(drop_at("#debian", &pin("#gtk"), Below), is("#debian pin 1"));
        assert_eq!(drop_at("#debian", &pin("#gtk"), Above), is(""));
        assert_eq!(drop_at("#gtk", &row("beth"), Below), is("#gtk Network, #gtk < "));
        assert_eq!(drop_at("#old", &row("#rust"), Below), is("#old Network, #old < beth"));
    }

    #[test]
    fn only_a_channel_without_a_pin_lands_among_the_detached_ones() {
        let group = Item::Detached("Libera".to_owned());
        let inside = Item::Chat(place("#old"));
        for row in [&group, &inside] {
            assert_eq!(drop_at("#rust", row, Side::Above).as_deref(), Some("#rust Detached"));
            assert_eq!(drop_at("beth", row, Side::Above), None);
            assert_eq!(drop_at("#gtk", row, Side::Above), None);
            assert_eq!(drop_at("#old", row, Side::Below).as_deref(), Some(""));
        }
        assert_eq!(drop_at("", &group, Side::Below), None, "a network stays where it is");
    }

    #[test]
    fn the_keys_move_a_chat_inside_its_part() {
        let step = |chat: &str, side| short(step(&networks(), &place(chat), side));
        assert_eq!(step("#rust", Side::Above), "");
        assert_eq!(step("#rust", Side::Below), "#rust < ");
        assert_eq!(step("beth", Side::Above), "beth < #rust");
        assert_eq!(step("beth", Side::Below), "");
        assert_eq!(step("#debian", Side::Below), "#debian pin 1");
        assert_eq!(step("#gtk", Side::Above), "#gtk pin 0");
        assert_eq!(step("#gtk", Side::Below), "");
        assert_eq!(step("#old", Side::Above), "");
    }
}
