//! The rows of the list.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use halfop_link::{Chat, Network, Section, State};

use super::order::{Content, Item, Page};
use crate::drafts::Drafts;
use crate::lists;
use crate::model::Place;

/// Runs with the name of a network.
pub type Fold = Rc<dyn Fn(&str)>;

/// The messages in a row that the user has not seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct News {
    pub unread: u32,
    /// The messages for the user, which are mentions and private messages.
    pub count: u32,
}

impl News {
    /// A quiet or detached chat has news only if it has something for the user.
    pub fn of(chat: &Chat) -> Self {
        let is_hidden = chat.section == Section::Detached && chat.count() == 0;
        // The page of a network has only notices.
        if chat.name.is_empty() || !chat.is_new() || is_hidden {
            return Self::default();
        }
        Self { unread: chat.unread, count: chat.count() }
    }

    /// What all chats below a network have. A pinned chat shows its own.
    pub fn inside(network: &Network) -> Self {
        let chats = network.chats.iter().filter(|chat| chat.section == Section::Network);
        chats.map(Self::of).fold(Self::default(), |all, news| Self {
            unread: all.unread + news.unread,
            count: all.count + news.count,
        })
    }
}

/// A row, and what it stands for.
#[derive(Clone, Debug)]
pub struct Row {
    pub item: Item,
    pub widget: gtk::ListBoxRow,
    part: Part,
}

#[derive(Clone, Debug)]
enum Part {
    Chat(ChatRow),
    Detached { name: gtk::Label, arrow: gtk::Button },
    Page { name: gtk::Label, count: gtk::Label },
}

impl Row {
    /// `fold` gets the network of an arrow, and `show_detached` the one of a row with detached channels.
    pub fn new(
        content: &Content<'_>,
        item: Item,
        fold: &Fold,
        show_detached: &Fold,
    ) -> Option<Self> {
        let (widget, part) = match &item {
            Item::Pin(place) | Item::Chat(place) => {
                let (network, chat) = find(content.networks, place)?;
                let row = ChatRow::new(network, chat, fold);
                if let Item::Pin(_) = item {
                    row.name_network(network);
                }
                (row.row.clone(), Part::Chat(row))
            }
            Item::Detached(network) => detached(network, show_detached),
            Item::Page(page) => self::page(*page),
        };
        Some(Self { item, widget, part })
    }

    pub fn fill(&self, content: &Content<'_>) {
        match (&self.item, &self.part) {
            (Item::Pin(place) | Item::Chat(place), Part::Chat(row)) => {
                let Some((network, chat)) = find(content.networks, place) else { return };
                let is_folded = content.is_folded(&network.name);
                row.fill(network, chat, is_folded);
                let drafts = &content.memory.drafts;
                row.show_draft(has_draft(network, chat, content.open, is_folded, drafts));
            }
            (Item::Detached(network), Part::Detached { name, arrow }) => {
                let mut networks = content.networks.iter();
                let Some(network) = networks.find(|other| other.name == *network) else { return };
                let chats = network.chats.iter();
                let count = chats.filter(|chat| chat.section == Section::Detached).count();
                let number = u32::try_from(count).unwrap_or(u32::MAX);
                // Translators: Channels that the list hides until someone mentions the user.
                let text = ngettext("%d detached", "%d detached", number);
                name.set_text(&text.replace("%d", &count.to_string()));
                show_arrow(arrow, !content.shows_detached(&network.name), &DETACHED);
            }
            (Item::Page(page), Part::Page { name, count }) => {
                let news = content.pages.iter().find(|(other, _)| other == page);
                let number = news.map_or(0, |(_, number)| *number);
                count.set_visible(number > 0);
                count.set_text(&number.to_string());
                name.set_css_classes(if number > 0 { &["unread"] } else { &[] });
                let (_, mut spoken) = page.look();
                if number > 0 {
                    let unread = ngettext("%d new message", "%d new messages", number);
                    spoken = format!("{spoken}, {}", unread.replace("%d", &number.to_string()));
                }
                self.widget.update_property(&[gtk::accessible::Property::Label(&spoken)]);
            }
            _ => {}
        }
    }

    /// Whether the chats of this row are hidden.
    pub fn is_folded(&self) -> bool {
        let arrow = match &self.part {
            Part::Chat(row) => &row.arrow,
            Part::Detached { arrow, .. } => arrow,
            Part::Page { .. } => return false,
        };
        arrow.icon_name().is_some_and(|icon| icon == lists::arrow(true))
    }
}

fn find<'a>(networks: &'a [Network], place: &Place) -> Option<(&'a Network, &'a Chat)> {
    let network = networks.iter().find(|network| network.name == place.network)?;
    Some((network, network.chats.iter().find(|chat| chat.name == place.chat)?))
}

/// The hints of an arrow that shows and hides chats.
type Hints = [fn() -> String; 2];

const CHATS: Hints = [|| gettext("Show the chats"), || gettext("Hide the chats")];
const DETACHED: Hints =
    [|| gettext("Show the detached channels"), || gettext("Hide the detached channels")];

fn show_arrow(arrow: &gtk::Button, is_folded: bool, [show, hide]: &Hints) {
    let action = if is_folded { show() } else { hide() };
    arrow.set_icon_name(lists::arrow(is_folded));
    arrow.set_tooltip_text(Some(&action));
    arrow.update_property(&[gtk::accessible::Property::Label(&action)]);
    arrow.update_state(&[gtk::accessible::State::Expanded(Some(!is_folded))]);
}

fn arrow() -> gtk::Button {
    gtk::Button::builder()
        .icon_name(lists::arrow(false))
        .tooltip_text(gettext("Hide the chats"))
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build()
}

/// The box with the parts of a row. A button at its end brings its own space.
fn parts(has_button: bool) -> gtk::Box {
    let end = if has_button { 0 } else { 6 };
    gtk::Box::builder().spacing(12).margin_start(6).margin_end(end).build()
}

fn detached(network: &str, show: &Fold) -> (gtk::ListBoxRow, Part) {
    let name = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["quiet"]).build();
    let arrow = arrow();
    let (network, show) = (network.to_owned(), Rc::clone(show));
    arrow.connect_clicked(move |_| show(&network));
    let content = parts(true);
    content.append(&name);
    content.append(&arrow);
    let row = gtk::ListBoxRow::builder().child(&content).selectable(false).build();
    (row, Part::Detached { name, arrow })
}

fn page(page: Page) -> (gtk::ListBoxRow, Part) {
    let (icon, title) = page.look();
    let content = parts(false);
    let image = gtk::Image::builder().icon_name(icon).css_classes(["quiet"]).build();
    let name = gtk::Label::builder().label(&title).xalign(0.0).hexpand(true).build();
    let count = gtk::Label::builder().valign(gtk::Align::Center).css_classes(["count"]).build();
    content.append(&image);
    content.append(&name);
    content.append(&count);
    (gtk::ListBoxRow::builder().child(&content).build(), Part::Page { name, count })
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
    let is_inside = |chat: &&Chat| chat.section == Section::Network;
    let mut inside = network.chats.iter().filter(is_inside);
    has_own(chat) || (is_folded && chat.name.is_empty() && inside.any(has_own))
}

#[derive(Clone, Debug)]
pub struct ChatRow {
    pub row: gtk::ListBoxRow,
    /// The signs before the name of a channel, in a column of their own.
    sign: gtk::Label,
    name: gtk::Label,
    quiet: gtk::Image,
    draft: gtk::Image,
    offline: gtk::Image,
    count: gtk::Label,
    /// Folds the chats of a network.
    arrow: gtk::Button,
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
        // Translators: The sign beside a chat that the user made quiet.
        let quiet = image("notifications-disabled-symbolic", &gettext("Muted"));
        // Translators: The sign beside a chat with a text that the user has not sent.
        let draft = image("document-edit-symbolic", &gettext("Draft"));
        draft.set_visible(false);
        let offline = image("network-offline-symbolic", &gettext("Not connected"));
        let count = gtk::Label::builder().valign(gtk::Align::Center).css_classes(["count"]).build();
        let arrow = arrow();
        let (name_of_network, fold) = (network.name.clone(), Rc::clone(fold));
        arrow.connect_clicked(move |_| fold(&name_of_network));
        let content = parts(is_network);
        content.append(&sign);
        content.append(&person);
        content.append(&name);
        content.append(&quiet);
        content.append(&draft);
        content.append(&offline);
        content.append(&count);
        content.append(&arrow);
        let row = gtk::ListBoxRow::builder().child(&content).build();
        row.update_property(&[gtk::accessible::Property::HasPopup(true)]);
        if is_network {
            row.add_css_class("network");
        }
        Self { row, sign, name, quiet, draft, offline, count, arrow }
    }

    /// Shows the network behind the name, for a chat that does not stand below it.
    fn name_network(&self, network: &Network) {
        let label = gtk::Label::builder()
            .label(&network.name)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["quiet"])
            .build();
        lists::explain_cut(&label);
        if let Some(content) = self.count.parent() {
            label.insert_after(&content, Some(&self.name));
        }
    }

    /// A row for the list of [`crate::jump`]. The chats of all networks are together there, so each one names its own.
    pub fn for_jump(network: &Network, chat: &Chat) -> Self {
        let row = Self::new(network, chat, &(Rc::new(|_: &str| ()) as Fold));
        row.fill(network, chat, false);
        row.row.remove_css_class("network");
        // This list has no menus.
        row.row.update_property(&[gtk::accessible::Property::HasPopup(false)]);
        row.arrow.set_visible(false);
        if !chat.name.is_empty() {
            row.name_network(network);
        } else if let Some(content) = row.count.parent() {
            // The names of all rows start at one edge.
            let sign = image("network-server-symbolic", &gettext("Network"));
            sign.insert_before(&content, Some(&row.name));
        }
        row
    }

    fn fill(&self, network: &Network, chat: &Chat, is_folded: bool) {
        let is_network = chat.name.is_empty();
        let is_online = network.state == State::Online;
        let news = if is_network && is_folded { News::inside(network) } else { News::of(chat) };
        let is_unread = news.unread > 0;
        let is_muted = chat.mute.is_some();
        // The heading of a network is gray until one of its hidden chats has something new.
        let is_quiet = !is_online || !chat.is_joined || is_muted || is_network;
        self.name.set_css_classes(match (is_quiet && !is_unread, is_unread) {
            (true, _) => &["quiet"],
            (false, true) if !is_online || !chat.is_joined => &["quiet", "unread"],
            (false, true) => &["unread"],
            (false, false) => &[],
        });
        let (sign, name) = divide(chat);
        self.sign.set_text(sign);
        self.name.set_text(if is_network { &network.name } else { name });
        self.quiet.set_visible(is_muted);
        self.offline.set_visible(is_network && !is_online);
        // Only a message for the user has a number. Each private message is one, as a mention is.
        self.count.set_visible(news.count > 0);
        self.count.set_text(&news.count.to_string());
        // Translators: The number beside a chat, which counts mentions and private messages.
        let meaning = ngettext("%d message for you", "%d messages for you", news.count);
        self.count.set_tooltip_text(Some(&meaning.replace("%d", &news.count.to_string())));
        let mut below = network.chats.iter().filter(|chat| !chat.name.is_empty());
        let is_below = |chat: &Chat| !matches!(chat.section, Section::Pinned { .. });
        self.arrow.set_visible(is_network && below.any(is_below));
        if is_network {
            show_arrow(&self.arrow, is_folded, &CHATS);
        }
        let mut spoken = if is_network { &network.name } else { &chat.name }.clone();
        if is_unread {
            let unread = ngettext("%d new message", "%d new messages", news.unread);
            spoken = format!("{spoken}, {}", unread.replace("%d", &news.unread.to_string()));
        }
        if is_muted {
            spoken = format!("{spoken}, {}", gettext("muted"));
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
    use halfop_link::Mute;

    use super::*;

    fn chat(name: &str) -> Chat {
        let is_channel = name.starts_with('#');
        Chat { name: name.to_owned(), is_channel, is_joined: true, ..Chat::default() }
    }

    fn network(chats: Vec<Chat>) -> Network {
        Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats,
        }
    }

    #[test]
    fn a_folded_network_counts_the_chats_below_it() {
        let mute = Some(Mute { until: None, has_mentions: false });
        let network = network(vec![
            Chat { unread: 9, ..chat("") },
            Chat { unread: 5, mentions: 2, ..chat("#rust") },
            Chat { unread: 3, ..chat("beth") },
            Chat { unread: 7, mute, ..chat("#busy") },
            Chat { unread: 4, section: Section::Pinned { place: 0 }, ..chat("carl") },
            Chat { unread: 6, section: Section::Detached, ..chat("#old") },
        ]);
        assert_eq!(News::inside(&network), News { unread: 8, count: 5 });
        let news: Vec<_> = network.chats.iter().map(|chat| News::of(chat).unread).collect();
        assert_eq!(news, [0, 5, 3, 0, 4, 0]);
    }

    #[test]
    fn a_draft_has_a_sign_until_its_chat_is_open() {
        let network = network(vec![chat(""), chat("#rust"), chat("#gtk")]);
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
