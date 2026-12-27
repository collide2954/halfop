//! The list of networks and their chats.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::{gdk, gio, glib};
use halfop_link::{Chat, Network, State};

use crate::drafts::Drafts;
use crate::lists::{self, pixel};
use crate::model::Place;

/// Runs with the name of a network.
type Fold = Rc<dyn Fn(&str)>;
/// Returns the menu of a chat, if it has one.
type Menu = dyn Fn(&Place) -> Option<gio::Menu>;
/// Shows a chat without opening it.
type Peek = Rc<dyn Fn(Place)>;

/// What the list reports to its owner.
pub struct Handlers {
    /// Gets the chat that the user selects.
    pub open: Box<dyn Fn(Place)>,
    /// Runs after a click or Enter on a row.
    pub enter: Box<dyn Fn()>,
    /// Gets the network whose chats the user hides or shows.
    pub fold: Box<dyn Fn(&str)>,
    /// Returns the menu of a row.
    pub menu: Box<Menu>,
    /// Gets the chat of an `Alt` click.
    pub peek: Box<dyn Fn(Place)>,
}

#[derive(Clone)]
pub struct Sidebar {
    pub view: adw::Bin,
    list: gtk::ListBox,
    rows: Rc<RefCell<Vec<ChatRow>>>,
    fold: Fold,
    menu: Rc<Menu>,
    peek: Peek,
    popover: gtk::PopoverMenu,
    /// What had the focus before the menu. Without this, the keyboard starts at the first button of the window after it.
    before: Rc<RefCell<Option<glib::WeakRef<gtk::Widget>>>>,
    /// The current selection comes from the program, not from a click.
    is_updating: Rc<Cell<bool>>,
}

#[derive(Clone, Debug)]
pub struct ChatRow {
    place: Place,
    pub row: gtk::ListBoxRow,
    /// The signs before the name of a channel, in a column of their own.
    sign: gtk::Label,
    name: gtk::Label,
    draft: gtk::Image,
    offline: gtk::Image,
    count: gtk::Label,
    /// Folds the chats of a network.
    arrow: gtk::Button,
}

/// The messages in a row that the user has not seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct News {
    pub unread: u32,
    /// The messages for the user, which are mentions and private messages.
    pub count: u32,
}

impl News {
    pub const fn of(chat: &Chat) -> Self {
        // The page of a network has only notices.
        if chat.name.is_empty() {
            return Self { unread: 0, count: 0 };
        }
        Self {
            unread: chat.unread,
            count: if chat.is_channel { chat.mentions } else { chat.unread },
        }
    }

    /// What all chats of a network have.
    fn inside(network: &Network) -> Self {
        network.chats.iter().map(Self::of).fold(Self::default(), |all, news| Self {
            unread: all.unread + news.unread,
            count: all.count + news.count,
        })
    }
}

impl Sidebar {
    pub fn new(handlers: Handlers) -> Self {
        let Handlers { open, enter, fold, menu, peek } = handlers;
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.add_css_class("chats");
        list.update_property(&[gtk::accessible::Property::Label(&gettext("Networks and chats"))]);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        // The list removes all its children at each change, so the menu needs another parent.
        let view = adw::Bin::builder().child(&scroll).build();
        let popover =
            gtk::PopoverMenu::builder().has_arrow(false).halign(gtk::Align::Start).build();
        popover.set_parent(&view);
        let before = Rc::new(RefCell::new(None::<glib::WeakRef<gtk::Widget>>));
        let focus = Rc::clone(&before);
        popover.connect_closed(move |_| {
            if let Some(widget) = focus.take().and_then(|widget| widget.upgrade()) {
                widget.grab_focus();
            }
        });
        let menu_of_view = popover.clone();
        view.connect_destroy(move |_| menu_of_view.unparent());
        let sidebar = Self {
            view,
            list,
            rows: Rc::default(),
            fold: Rc::from(fold),
            menu: Rc::from(menu),
            peek: Rc::from(peek),
            popover,
            before,
            is_updating: Rc::default(),
        };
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
        sidebar.fold_with_keys();
        sidebar.open_menus();
        sidebar.peek_with_alt();
        sidebar
    }

    /// A right click, a long press and the menu key open the menu of a row.
    fn open_menus(&self) {
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        let sidebar = self.clone();
        click.connect_pressed(move |click, _, x, y| {
            if sidebar.open_menu_at(x, y) {
                click.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(click);
        let press = gtk::GestureLongPress::builder().touch_only(true).build();
        let sidebar = self.clone();
        press.connect_pressed(move |press, x, y| {
            if sidebar.open_menu_at(x, y) {
                press.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        self.view.add_controller(press);
        let sidebar = self.clone();
        let action = gtk::CallbackAction::new(move |_, _| {
            let row = sidebar.list.focus_child().and_downcast::<gtk::ListBoxRow>();
            let area = row.as_ref().and_then(|row| row.compute_bounds(&sidebar.view));
            let is_open = row.zip(area).is_some_and(|(row, area)| {
                let [x, y] = [area.x(), area.y()].map(|value| pixel(value.into()));
                let [width, height] =
                    [area.width(), area.height()].map(|value| pixel(value.into()));
                sidebar.open_menu(&row, &gdk::Rectangle::new(x, y, width, height))
            });
            is_open.into()
        });
        let keys = gtk::ShortcutController::new();
        let trigger = gtk::ShortcutTrigger::parse_string("Menu|<Shift>F10");
        keys.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
        self.list.add_controller(keys);
    }

    /// With `Alt`, a click or Enter on a row shows its chat without opening it.
    fn peek_with_alt(&self) {
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            // The list would select the row first.
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let sidebar = self.clone();
        click.connect_pressed(move |click, _, x, y| {
            let has_alt = click.current_event_state().contains(gdk::ModifierType::ALT_MASK);
            let place = sidebar.row_at(x, y).filter(|_| has_alt);
            if let Some(place) = place.and_then(|row| sidebar.place_of(&row)) {
                click.set_state(gtk::EventSequenceState::Claimed);
                (sidebar.peek)(place);
            }
        });
        self.view.add_controller(click);
        let sidebar = self.clone();
        let action = gtk::CallbackAction::new(move |_, _| {
            let row = sidebar.list.focus_child().and_downcast::<gtk::ListBoxRow>();
            let place = row.and_then(|row| sidebar.place_of(&row));
            place.map(|place| (sidebar.peek)(place)).is_some().into()
        });
        let keys = gtk::ShortcutController::new();
        let trigger = gtk::ShortcutTrigger::parse_string("<Alt>Return|<Alt>KP_Enter");
        keys.add_shortcut(gtk::Shortcut::new(trigger, Some(action)));
        self.list.add_controller(keys);
    }

    /// The row at a place in the view.
    fn row_at(&self, x: f64, y: f64) -> Option<gtk::ListBoxRow> {
        let part = self.view.pick(x, y, gtk::PickFlags::DEFAULT)?;
        part.ancestor(gtk::ListBoxRow::static_type()).and_downcast()
    }

    fn place_of(&self, row: &gtk::ListBoxRow) -> Option<Place> {
        let rows = self.rows.borrow();
        rows.iter().find(|other| other.row == *row).map(|row| row.place.clone())
    }

    /// Opens the menu of the row at a place in the view.
    fn open_menu_at(&self, x: f64, y: f64) -> bool {
        let area = gdk::Rectangle::new(pixel(x), pixel(y), 1, 1);
        self.row_at(x, y).is_some_and(|row| self.open_menu(&row, &area))
    }

    /// Moves the keyboard to the open chat in the list.
    pub fn focus(&self) {
        if let Some(row) = self.list.selected_row() {
            row.grab_focus();
        }
    }

    /// Opens the menu of a row beside an area of the view. Not every row has a menu.
    fn open_menu(&self, row: &gtk::ListBoxRow, area: &gdk::Rectangle) -> bool {
        let menu = self.place_of(row).and_then(|place| (self.menu)(&place));
        let Some(menu) = menu else { return false };
        let focus = self.view.root().and_then(|root| root.focus());
        self.before.replace(focus.map(|focus| focus.downgrade()));
        self.popover.set_menu_model(Some(&menu));
        self.popover.set_pointing_to(Some(area));
        self.popover.popup();
        true
    }

    /// Left folds the network of the focused row, and Right unfolds it, as in a tree.
    fn fold_with_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        let (rows, fold) = (Rc::clone(&self.rows), Rc::clone(&self.fold));
        keys.connect_key_pressed(move |keys, key, _, _| {
            let starts_at_right =
                keys.widget().is_some_and(|list| list.direction() == gtk::TextDirection::Rtl);
            let folds = match key {
                gdk::Key::Left => !starts_at_right,
                gdk::Key::Right => starts_at_right,
                _ => return glib::Propagation::Proceed,
            };
            let network = {
                let rows = rows.borrow();
                let focused = rows.iter().find(|row| row.row.has_focus());
                let network = focused.and_then(|focused| {
                    rows.iter().find(|row| {
                        row.place.chat.is_empty() && row.place.network == focused.place.network
                    })
                });
                network.map(|row| (row.place.network.clone(), row.row.clone(), row.is_folded()))
            };
            let Some((name, row, is_folded)) = network else { return glib::Propagation::Proceed };
            if folds != is_folded {
                row.grab_focus();
                fold(&name);
            }
            glib::Propagation::Stop
        });
        self.list.add_controller(keys);
    }

    pub fn show(
        &self,
        networks: &[Network],
        open: Option<&Place>,
        folded: &BTreeSet<String>,
        drafts: &Drafts,
    ) {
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
        // The new rows do not have the focus of the old ones.
        let has_focus = !is_same && lists::has_focus(&self.list);
        let focused = self.list.focus_child().and_downcast::<gtk::ListBoxRow>();
        let focused = focused.filter(|_| has_focus).and_then(|row| self.place_of(&row));
        if !is_same {
            self.list.remove_all();
            let rows = places.iter().map(|(network, chat)| {
                let row = ChatRow::new(network, chat, &self.fold);
                self.list.append(&row.row);
                row
            });
            self.rows.replace(rows.collect());
        }
        for (row, (network, chat)) in self.rows.borrow().iter().zip(&places) {
            let is_folded = folded.contains(&network.name);
            row.fill(network, chat, is_folded);
            row.show_draft(has_draft(network, chat, open, is_folded, drafts));
            row.row.set_visible(is_shown(&network.name, chat, open, folded));
            if Some(&row.place) == open && !row.row.is_selected() {
                self.list.select_row(Some(&row.row));
            }
        }
        if open.is_none() {
            self.list.select_row(gtk::ListBoxRow::NONE);
        }
        if has_focus {
            let rows = self.rows.borrow();
            let row = rows.iter().find(|row| Some(&row.place) == focused.as_ref());
            if !row.is_some_and(|row| row.row.grab_focus()) {
                self.focus();
            }
        }
        self.is_updating.set(false);
    }
}

/// Whether the list has a row for a chat. A folded network still shows the open chat, so the user sees where they are,
/// and the chats with a message for the user.
pub fn is_shown(
    network: &str,
    chat: &Chat,
    open: Option<&Place>,
    folded: &BTreeSet<String>,
) -> bool {
    chat.name.is_empty()
        || !folded.contains(network)
        || News::of(chat).count > 0
        || open.is_some_and(|open| open.network == network && open.chat == chat.name)
}

/// Whether a row has the sign for a draft. The open chat has its text in the field, so it needs no sign. A folded network
/// stands for its chats.
fn has_draft(
    network: &Network,
    chat: &Chat,
    open: Option<&Place>,
    is_folded: bool,
    drafts: &Drafts,
) -> bool {
    let has_own = |chat: &Chat| {
        let is_open =
            open.is_some_and(|open| open.network == network.name && open.chat == chat.name);
        !is_open && drafts.has(&network.name, &chat.name)
    };
    has_own(chat) || (is_folded && chat.name.is_empty() && network.chats.iter().any(has_own))
}

impl ChatRow {
    fn new(network: &Network, chat: &Chat, fold: &Fold) -> Self {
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
        lists::explain_cut(&name);
        // Translators: The sign beside a chat with a text that the user has not sent.
        let draft = image("document-edit-symbolic", &gettext("Draft"));
        draft.set_visible(false);
        let offline = image("network-offline-symbolic", &gettext("Not connected"));
        let count = gtk::Label::builder().valign(gtk::Align::Center).css_classes(["count"]).build();
        let arrow = gtk::Button::builder()
            .icon_name(lists::arrow(false))
            .tooltip_text(gettext("Hide the chats"))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .visible(is_network && network.chats.len() > 1)
            .build();
        let (name_of_network, fold) = (network.name.clone(), Rc::clone(fold));
        arrow.connect_clicked(move |_| fold(&name_of_network));
        let content = gtk::Box::builder().spacing(12).margin_start(6).build();
        // The button brings its own space.
        content.set_margin_end(if is_network { 0 } else { 6 });
        content.append(&sign);
        content.append(&person);
        content.append(&name);
        content.append(&draft);
        content.append(&offline);
        content.append(&count);
        content.append(&arrow);
        let row = gtk::ListBoxRow::builder().child(&content).build();
        row.update_property(&[gtk::accessible::Property::HasPopup(true)]);
        if is_network {
            row.add_css_class("network");
        }
        let place = Place { network: network.name.clone(), chat: chat.name.clone() };
        Self { place, row, sign, name, draft, offline, count, arrow }
    }

    /// A row for the list of [`crate::jump`]. The chats of all networks are together there, so each one names its own.
    pub fn for_jump(network: &Network, chat: &Chat) -> Self {
        let row = Self::new(network, chat, &(Rc::new(|_: &str| ()) as Fold));
        row.fill(network, chat, false);
        row.row.remove_css_class("network");
        // This list has no menus.
        row.row.update_property(&[gtk::accessible::Property::HasPopup(false)]);
        row.arrow.set_visible(false);
        let Some(content) = row.count.parent() else { return row };
        if chat.name.is_empty() {
            // The names of all rows start at one edge.
            let sign = image("network-server-symbolic", &gettext("Network"));
            sign.insert_before(&content, Some(&row.name));
        } else {
            let network = gtk::Label::builder().label(&network.name).css_classes(["quiet"]).build();
            network.insert_before(&content, Some(&row.draft));
        }
        row
    }

    fn is_folded(&self) -> bool {
        self.arrow.icon_name().is_some_and(|icon| icon == lists::arrow(true))
    }

    fn fill(&self, network: &Network, chat: &Chat, is_folded: bool) {
        let is_network = chat.name.is_empty();
        let is_online = network.state == State::Online;
        let news = if is_network && is_folded { News::inside(network) } else { News::of(chat) };
        let is_unread = news.unread > 0;
        // The heading of a network is gray until one of its hidden chats has something new.
        let is_quiet = !is_online || !chat.is_joined || (is_network && !is_unread);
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
        self.count.set_visible(news.count > 0);
        self.count.set_text(&news.count.to_string());
        // Translators: The number beside a chat, which counts mentions and private messages.
        let meaning = ngettext("%d message for you", "%d messages for you", news.count);
        self.count.set_tooltip_text(Some(&meaning.replace("%d", &news.count.to_string())));
        if is_network {
            let action =
                if is_folded { gettext("Show the chats") } else { gettext("Hide the chats") };
            self.arrow.set_icon_name(lists::arrow(is_folded));
            self.arrow.set_tooltip_text(Some(&action));
            self.arrow.update_property(&[gtk::accessible::Property::Label(&action)]);
            self.arrow.update_state(&[gtk::accessible::State::Expanded(Some(!is_folded))]);
        }
        let mut spoken = if is_network { &network.name } else { &chat.name }.clone();
        if is_unread {
            let unread = ngettext("%d new message", "%d new messages", news.unread);
            spoken = format!("{spoken}, {}", unread.replace("%d", &news.unread.to_string()));
        }
        if !is_online || !chat.is_joined {
            spoken = format!("{spoken}, {}", gettext("not connected"));
        }
        self.row.update_property(&[gtk::accessible::Property::Label(&spoken)]);
    }

    fn show_draft(&self, has_draft: bool) {
        self.draft.set_visible(has_draft);
        let spoken = if has_draft { gettext("Draft") } else { String::new() };
        self.row.update_property(&[gtk::accessible::Property::Description(&spoken)]);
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

    fn chat(name: &str) -> Chat {
        Chat {
            name: name.to_owned(),
            is_channel: name.starts_with('#'),
            is_joined: true,
            topic: String::new(),
            unread: 0,
            mentions: 0,
            seen: 0,
        }
    }

    #[test]
    fn a_folded_network_shows_what_is_for_the_user() {
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            misses_login: false,
            chats: vec![
                Chat { unread: 9, ..chat("") },
                Chat { unread: 5, mentions: 2, ..chat("#rust") },
                Chat { unread: 3, ..chat("beth") },
                chat("#gtk"),
                chat("carl"),
            ],
        };
        assert_eq!(News::inside(&network), News { unread: 8, count: 5 });
        let open = Place { network: "Test".to_owned(), chat: "#gtk".to_owned() };
        let folded = BTreeSet::from(["Test".to_owned()]);
        let shown =
            network.chats.iter().filter(|chat| is_shown("Test", chat, Some(&open), &folded));
        assert_eq!(
            shown.map(|chat| &*chat.name).collect::<Vec<_>>(),
            ["", "#rust", "beth", "#gtk"]
        );
    }

    #[test]
    fn a_draft_has_a_sign_until_its_chat_is_open() {
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            misses_login: false,
            chats: vec![chat(""), chat("#rust"), chat("#gtk")],
        };
        let place = |chat: &str| Place { network: "Test".to_owned(), chat: chat.to_owned() };
        let mut drafts = Drafts::default();
        drafts.set(&place("#rust"), "a word");
        let signs = |open: &str, is_folded: bool| {
            let has_draft =
                |chat| has_draft(&network, chat, Some(&place(open)), is_folded, &drafts);
            network.chats.iter().map(has_draft).collect::<Vec<_>>()
        };
        assert_eq!(signs("#gtk", false), [false, true, false]);
        assert_eq!(signs("#rust", false), [false; 3]);
        assert_eq!(signs("#gtk", true), [true, true, false], "the chat itself is hidden");
        assert_eq!(signs("#rust", true), [false; 3]);
    }

    #[test]
    fn the_signs_of_a_channel_have_a_column_of_their_own() {
        assert_eq!(divide(&chat("#fedora")), ("#", "fedora"));
        assert_eq!(divide(&chat("##c++")), ("##", "c++"));
        assert_eq!(divide(&chat("#")), ("", "#"));
        assert_eq!(divide(&chat("beth")), ("", "beth"));
    }
}
