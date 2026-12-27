//! The list of networks and their chats.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use halfop_link::{Chat, Network, State};

use crate::model::Place;

#[derive(Clone, Debug)]
pub struct Sidebar {
    pub list: gtk::ListBox,
    rows: Rc<RefCell<Vec<ChatRow>>>,
    /// The current selection comes from the program, not from a click.
    is_updating: Rc<Cell<bool>>,
}

#[derive(Clone, Debug)]
struct ChatRow {
    place: Place,
    row: gtk::ListBoxRow,
    /// The signs before the name of a channel, in a column of their own.
    sign: gtk::Label,
    name: gtk::Label,
    offline: gtk::Image,
    count: gtk::Label,
}

impl Sidebar {
    /// `open` gets the chat that the user selects. `enter` runs after a click or Enter on a row.
    pub fn new(open: impl Fn(Place) + 'static, enter: impl Fn() + 'static) -> Self {
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.add_css_class("chats");
        list.update_property(&[gtk::accessible::Property::Label(&gettext("Networks and chats"))]);
        let sidebar = Self { list, rows: Rc::default(), is_updating: Rc::default() };
        let (rows, is_updating) = (Rc::clone(&sidebar.rows), Rc::clone(&sidebar.is_updating));
        sidebar.list.connect_row_selected(move |_, row| {
            let place = row.and_then(|row| {
                rows.borrow().iter().find(|other| other.row == *row).map(|row| row.place.clone())
            });
            if let (Some(place), false) = (place, is_updating.get()) {
                open(place);
            }
        });
        // This also comes for the chat that is already selected.
        sidebar.list.connect_row_activated(move |_, _| enter());
        sidebar
    }

    pub fn show(&self, networks: &[Network], open: Option<&Place>) {
        self.is_updating.set(true);
        let places: Vec<_> = networks
            .iter()
            .flat_map(|network| network.chats.iter().map(move |chat| (network, chat)))
            .collect();
        let is_same = {
            let rows = self.rows.borrow();
            rows.len() == places.len()
                && rows.iter().zip(&places).all(|(row, (network, chat))| {
                    row.place.network == network.name && row.place.chat == chat.name
                })
        };
        if !is_same {
            self.list.remove_all();
            let rows = places.iter().map(|(network, chat)| {
                let row = ChatRow::new(network, chat);
                self.list.append(&row.row);
                row
            });
            self.rows.replace(rows.collect());
        }
        for (row, (network, chat)) in self.rows.borrow().iter().zip(&places) {
            row.fill(network, chat);
            if Some(&row.place) == open && !row.row.is_selected() {
                self.list.select_row(Some(&row.row));
            }
        }
        if open.is_none() {
            self.list.select_row(gtk::ListBoxRow::NONE);
        }
        self.is_updating.set(false);
    }
}

impl ChatRow {
    fn new(network: &Network, chat: &Chat) -> Self {
        let is_network = chat.name.is_empty();
        let sign =
            gtk::Label::builder().css_classes(["sign", "quiet"]).visible(chat.is_channel).build();
        let person = image("avatar-default-symbolic", &gettext("Private chat"));
        person.set_visible(!is_network && !chat.is_channel);
        let name = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let offline = image("network-offline-symbolic", &gettext("Not connected"));
        let count = gtk::Label::builder().valign(gtk::Align::Center).css_classes(["count"]).build();
        let content = gtk::Box::builder().spacing(12).margin_start(6).margin_end(6).build();
        content.append(&sign);
        content.append(&person);
        content.append(&name);
        content.append(&offline);
        content.append(&count);
        let row = gtk::ListBoxRow::builder().child(&content).build();
        if is_network {
            row.add_css_class("network");
        }
        let place = Place { network: network.name.clone(), chat: chat.name.clone() };
        Self { place, row, sign, name, offline, count }
    }

    fn fill(&self, network: &Network, chat: &Chat) {
        let is_network = chat.name.is_empty();
        let is_online = network.state == State::Online;
        let is_quiet = is_network || !is_online || !chat.is_joined;
        let is_unread = chat.unread > 0 && !is_network;
        self.name.set_css_classes(match (is_quiet, is_unread) {
            (true, true) => &["quiet", "unread"],
            (true, false) => &["quiet"],
            (false, true) => &["unread"],
            (false, false) => &[],
        });
        let (sign, name) = divide(chat);
        self.sign.set_text(sign);
        self.name.set_text(if is_network { &network.name } else { name });
        self.offline.set_visible(is_network && !is_online);
        // Only a message for the user has a number. Each private message is one, as a mention is.
        let count = if chat.is_channel { chat.mentions } else { chat.unread };
        self.count.set_visible(is_unread && count > 0);
        self.count.set_text(&count.to_string());
        let mut spoken = if is_network { &network.name } else { &chat.name }.clone();
        if is_unread {
            let unread = ngettext("%d new message", "%d new messages", chat.unread);
            spoken = format!("{spoken}, {}", unread.replace("%d", &chat.unread.to_string()));
        }
        if !is_online || !chat.is_joined {
            spoken = format!("{spoken}, {}", gettext("not connected"));
        }
        self.row.update_property(&[gtk::accessible::Property::Label(&spoken)]);
    }
}

fn image(icon: &str, meaning: &str) -> gtk::Image {
    gtk::Image::builder().icon_name(icon).tooltip_text(meaning).css_classes(["quiet"]).build()
}

/// The signs at the start of a channel, and the rest of its name.
fn divide(chat: &Chat) -> (&str, &str) {
    let rest = chat.name.trim_start_matches(['#', '&', '+', '!']);
    if !chat.is_channel || rest.is_empty() {
        return ("", &chat.name);
    }
    chat.name.split_at(chat.name.len() - rest.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signs_of_a_channel_have_a_column_of_their_own() {
        let chat = |name: &str| Chat {
            name: name.to_owned(),
            is_channel: name.starts_with('#'),
            is_joined: true,
            topic: String::new(),
            unread: 0,
            mentions: 0,
            seen: 0,
        };
        assert_eq!(divide(&chat("#fedora")), ("#", "fedora"));
        assert_eq!(divide(&chat("##c++")), ("##", "c++"));
        assert_eq!(divide(&chat("#")), ("", "#"));
        assert_eq!(divide(&chat("beth")), ("", "beth"));
    }
}
