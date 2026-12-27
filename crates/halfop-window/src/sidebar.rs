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
    rows: Rc<RefCell<Vec<(Place, gtk::ListBoxRow)>>>,
    /// The current selection comes from the program, not from a click.
    is_updating: Rc<Cell<bool>>,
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
                rows.borrow().iter().find(|(_, other)| other == row).map(|(place, _)| place.clone())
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
                && rows.iter().zip(&places).all(|((place, _), (network, chat))| {
                    place.network == network.name && place.chat == chat.name
                })
        };
        if !is_same {
            self.list.remove_all();
            let rows = places.iter().map(|(network, chat)| {
                let row = new_row();
                self.list.append(&row);
                (Place { network: network.name.clone(), chat: chat.name.clone() }, row)
            });
            self.rows.replace(rows.collect());
        }
        for ((place, row), (network, chat)) in self.rows.borrow().iter().zip(&places) {
            fill(row, network, chat);
            if Some(place) == open && !row.is_selected() {
                self.list.select_row(Some(row));
            }
        }
        if open.is_none() {
            self.list.select_row(gtk::ListBoxRow::NONE);
        }
        self.is_updating.set(false);
    }
}

fn new_row() -> gtk::ListBoxRow {
    let name = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let count = gtk::Label::new(None);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    content.append(&name);
    content.append(&count);
    gtk::ListBoxRow::builder().child(&content).build()
}

fn fill(row: &gtk::ListBoxRow, network: &Network, chat: &Chat) {
    let content = row.child();
    let part = |child: Option<gtk::Widget>| child.and_downcast::<gtk::Label>();
    let (Some(name), Some(count)) = (
        part(content.as_ref().and_then(WidgetExt::first_child)),
        part(content.as_ref().and_then(WidgetExt::last_child)),
    ) else {
        return;
    };
    let is_network = chat.name.is_empty();
    let is_quiet = network.state != State::Online || !chat.is_joined;
    let set = |widget: &gtk::Widget, class: &str, is_on: bool| {
        if is_on {
            widget.add_css_class(class);
        } else {
            widget.remove_css_class(class);
        }
    };
    set(row.upcast_ref(), "network", is_network);
    set(name.upcast_ref(), "quiet", is_quiet);
    set(name.upcast_ref(), "unread", chat.unread > 0 && !is_network);
    set(name.upcast_ref(), "name", is_network);
    name.set_text(if is_network { &network.name } else { &chat.name });
    // A private message is for the user, as a mention is.
    let needs_user = chat.mentions > 0 || (!is_network && !chat.is_channel);
    count.set_css_classes(if needs_user {
        &["count", "unread", "mention"]
    } else {
        &["count", "quiet"]
    });
    count.set_text(&if chat.unread > 0 { chat.unread.to_string() } else { String::new() });
    let mut spoken = name.text().to_string();
    if chat.unread > 0 {
        let unread = ngettext("%d new message", "%d new messages", chat.unread);
        spoken = format!("{spoken}, {}", unread.replace("%d", &chat.unread.to_string()));
    }
    if is_quiet {
        spoken = format!("{spoken}, {}", gettext("not connected"));
    }
    row.update_property(&[gtk::accessible::Property::Label(&spoken)]);
}
