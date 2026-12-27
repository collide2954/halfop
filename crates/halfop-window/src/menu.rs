//! The menu of a network, which the sidebar and the page of the network have, and the menu of a chat in the sidebar.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::Variant;
use gtk::{gio, glib};
use halfop_link::{Chat, Mute, Network, Section, State};

use crate::model::Place;

const EDIT: &str = "edit-network";
const CONNECT: &str = "connect-network";
const DISCONNECT: &str = "disconnect-network";
const REMOVE: &str = "remove-network";
const BROWSE: &str = "browse-channels";
const SEE_ALL: &str = "mark-network-as-read";
const PEEK: &str = "peek-chat";
const MARK_AS_READ: &str = "mark-chat-as-read";
const PIN: &str = "pin-chat";
const UNPIN: &str = "unpin-chat";
const MUTE: &str = "mute-chat";
const UNMUTE: &str = "unmute-chat";
const MUTE_MENTIONS: &str = "mute-mentions";
const ALLOW_MENTIONS: &str = "allow-mentions";
const DETACH: &str = "detach-chat";
const ATTACH: &str = "attach-chat";
const COPY_ADDRESS: &str = "copy-address";
const SETTINGS: &str = "chat-settings";
const CLOSE: &str = "close-chat";

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;
/// The hour at which a new day starts for a person.
const MORNING: i32 = 6;

/// What decides the entries of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkMenu {
    network: String,
    /// There is a connection, or Halfop tries to get one.
    is_active: bool,
    is_unread: bool,
}

/// What decides the entries of the menu of a chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMenu {
    place: Place,
    is_channel: bool,
    is_unread: bool,
    /// The window does not show the chat yet.
    can_peek: bool,
    mute: Option<Mute>,
    section: Section,
}

/// The menu in the header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Menu {
    Network(NetworkMenu),
    Chat(ChatMenu),
}

/// How long a chat stays quiet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    Hour,
    Day,
    Always,
}

/// What the user chose for a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatChoice {
    Peek,
    MarkAsRead,
    Pin,
    Unpin,
    Mute(Quiet),
    Unmute,
    MuteMentions,
    AllowMentions,
    /// Hides a channel until someone mentions the user.
    Detach,
    Attach,
    CopyAddress,
    /// Opens the settings that this chat has for itself.
    Settings,
    /// Leaves a channel, or closes a private chat.
    Close,
}

/// What the user chose for a network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Edit,
    /// Opens the same form at the nick.
    EditNick,
    Connect,
    /// Ends the connection until this time in seconds since 1970, or until the user connects again.
    Disconnect(Option<i64>),
    /// Counts all its chats as read.
    MarkAsRead,
    /// Shows all channels that the server has.
    Browse,
    Remove,
}

/// How long a network stays disconnected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pause {
    Hour,
    Tomorrow,
    Always,
}

impl NetworkMenu {
    pub fn of(network: &Network) -> Self {
        let is_active = !matches!(network.state, State::Offline | State::Refused { .. });
        let is_unread = network.chats.iter().any(|chat| chat.unread > 0);
        Self { network: network.name.clone(), is_active, is_unread }
    }

    pub fn model(&self) -> gio::Menu {
        let name = &self.network;
        let target = name.to_variant();
        let menu = gio::Menu::new();
        if self.is_unread {
            let reading = gio::Menu::new();
            reading.append_item(&entry(&gettext("_Mark All as Read"), SEE_ALL, &target));
            menu.append_section(None, &reading);
        }
        if self.is_active {
            let channels = gio::Menu::new();
            channels.append_item(&entry(&gettext("_Browse Channels…"), BROWSE, &target));
            menu.append_section(None, &channels);
        }
        let change = gio::Menu::new();
        change.append_item(&entry(&gettext("_Edit…"), EDIT, &target));
        if self.is_active {
            let pauses = gio::Menu::new();
            for pause in Pause::ALL {
                let target = (name, pause.name()).to_variant();
                pauses.append_item(&entry(&pause.label(), DISCONNECT, &target));
            }
            change.append_submenu(Some(&gettext("_Disconnect")), &pauses);
        } else {
            change.append_item(&entry(&gettext("_Connect"), CONNECT, &target));
        }
        menu.append_section(None, &change);
        let end = gio::Menu::new();
        end.append_item(&entry(&gettext("_Remove…"), REMOVE, &target));
        menu.append_section(None, &end);
        menu
    }
}

impl ChatMenu {
    pub const fn new(place: Place, chat: &Chat, can_peek: bool) -> Self {
        Self {
            place,
            is_channel: chat.is_channel,
            is_unread: chat.unread > 0,
            can_peek,
            mute: chat.mute,
            section: chat.section,
        }
    }

    /// The menu for the open chat. The user already reads it.
    pub fn for_open(place: Place, chat: &Chat) -> Self {
        Self { is_unread: false, ..Self::new(place, chat, false) }
    }

    pub fn model(&self) -> gio::Menu {
        let target = (&self.place.network, &self.place.chat).to_variant();
        let reading = gio::Menu::new();
        if self.can_peek {
            // Translators: Shows a chat for a moment. It does not count as read.
            reading.append_item(&entry(&gettext("_Peek"), PEEK, &target));
        }
        if self.is_unread {
            reading.append_item(&entry(&gettext("_Mark as Read"), MARK_AS_READ, &target));
        }
        let menu = gio::Menu::new();
        if reading.n_items() > 0 {
            menu.append_section(None, &reading);
        }
        menu.append_section(None, &self.place_in_list(&target));
        let about = gio::Menu::new();
        if self.is_channel {
            // Translators: Copies a link such as ircs://irc.libera.chat/#gtk.
            about.append_item(&entry(&gettext("_Copy Address"), COPY_ADDRESS, &target));
        }
        // Translators: Opens the settings that belong to a single chat.
        about.append_item(&entry(&gettext("Chat _Settings…"), SETTINGS, &target));
        menu.append_section(None, &about);
        let end = gio::Menu::new();
        // Translators: Leaves a channel.
        let close = if self.is_channel { gettext("_Leave") } else { gettext("_Close") };
        end.append_item(&entry(&close, CLOSE, &target));
        menu.append_section(None, &end);
        menu
    }
}

impl ChatMenu {
    /// The entries for the place in the list and for the notifications.
    fn place_in_list(&self, target: &Variant) -> gio::Menu {
        let menu = gio::Menu::new();
        let add = |menu: &gio::Menu, label: String, action| {
            menu.append_item(&entry(&label, action, target));
        };
        let is_pinned = matches!(self.section, Section::Pinned { .. });
        if is_pinned {
            add(&menu, gettext("Un_pin"), UNPIN);
        } else {
            // Translators: Puts a chat above all networks.
            add(&menu, gettext("Pin to _Top"), PIN);
        }
        // The user removes the pin before the channel can disappear from the list.
        if self.is_channel && self.section == Section::Detached {
            // Translators: Puts a detached channel back into the list.
            add(&menu, gettext("_Attach"), ATTACH);
        } else if self.is_channel && !is_pinned {
            // Translators: Hides a channel until someone mentions the user.
            add(&menu, gettext("_Detach"), DETACH);
        }
        match self.mute {
            None => {
                let times = gio::Menu::new();
                for quiet in Quiet::ALL {
                    let target = (&self.place.network, &self.place.chat, quiet.name()).to_variant();
                    times.append_item(&entry(&quiet.label(), MUTE, &target));
                }
                menu.append_submenu(Some(&gettext("M_ute")), &times);
            }
            Some(mute) => {
                add(&menu, gettext("Un_mute"), UNMUTE);
                if self.is_channel && mute.has_mentions {
                    // Translators: A muted channel notifies again when someone mentions the user.
                    add(&menu, gettext("A_llow Mentions"), ALLOW_MENTIONS);
                } else if self.is_channel {
                    // Translators: A muted channel does not even notify when someone mentions the user.
                    add(&menu, gettext("Mute _Mentions Too"), MUTE_MENTIONS);
                }
            }
        }
        menu
    }
}

impl Menu {
    pub fn model(&self) -> gio::Menu {
        match self {
            Self::Network(menu) => menu.model(),
            Self::Chat(menu) => menu.model(),
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::Network(_) => gettext("Network Menu"),
            Self::Chat(_) => gettext("Chat Menu"),
        }
    }
}

impl Quiet {
    const ALL: [Self; 3] = [Self::Hour, Self::Day, Self::Always];

    const fn name(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Always => "always",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Hour => gettext("For an _Hour"),
            Self::Day => gettext("For a _Day"),
            Self::Always => gettext("Until I _Unmute"),
        }
    }

    /// The end in seconds since 1970, if there is one.
    pub const fn end(self, now: i64) -> Option<i64> {
        match self {
            Self::Hour => Some(now + HOUR),
            Self::Day => Some(now + DAY),
            Self::Always => None,
        }
    }
}

fn entry(label: &str, action: &str, target: &Variant) -> gio::MenuItem {
    let entry = gio::MenuItem::new(Some(label), None);
    entry.set_action_and_target_value(Some(&format!("win.{action}")), Some(target));
    entry
}

/// `choose` gets the chat and what the user chose for it.
pub fn connect_chats(
    window: &adw::ApplicationWindow,
    choose: impl Fn(Place, ChatChoice) + Clone + 'static,
) {
    for (name, choice) in [
        (PEEK, ChatChoice::Peek),
        (MARK_AS_READ, ChatChoice::MarkAsRead),
        (PIN, ChatChoice::Pin),
        (UNPIN, ChatChoice::Unpin),
        (UNMUTE, ChatChoice::Unmute),
        (MUTE_MENTIONS, ChatChoice::MuteMentions),
        (ALLOW_MENTIONS, ChatChoice::AllowMentions),
        (DETACH, ChatChoice::Detach),
        (ATTACH, ChatChoice::Attach),
        (COPY_ADDRESS, ChatChoice::CopyAddress),
        (SETTINGS, ChatChoice::Settings),
        (CLOSE, ChatChoice::Close),
    ] {
        let choose = choose.clone();
        let action = gio::ActionEntry::builder(name)
            .parameter_type(Some(&<(String, String)>::static_variant_type()))
            .activate(move |_: &adw::ApplicationWindow, _, place| {
                if let Some((network, chat)) = place.and_then(Variant::get::<(String, String)>) {
                    choose(Place { network, chat }, choice);
                }
            })
            .build();
        window.add_action_entries([action]);
    }
    let action = gio::ActionEntry::builder(MUTE)
        .parameter_type(Some(&<(String, String, String)>::static_variant_type()))
        .activate(move |_: &adw::ApplicationWindow, _, target| {
            let target = target.and_then(Variant::get::<(String, String, String)>);
            let Some((network, chat, name)) = target else { return };
            if let Some(quiet) = Quiet::ALL.into_iter().find(|quiet| quiet.name() == name) {
                choose(Place { network, chat }, ChatChoice::Mute(quiet));
            }
        })
        .build();
    window.add_action_entries([action]);
}

/// `choose` gets the network and what the user chose for it.
pub fn connect(window: &adw::ApplicationWindow, choose: impl Fn(&str, Choice) + Clone + 'static) {
    for (name, choice) in [
        (EDIT, Choice::Edit),
        (CONNECT, Choice::Connect),
        (REMOVE, Choice::Remove),
        (BROWSE, Choice::Browse),
        (SEE_ALL, Choice::MarkAsRead),
    ] {
        let choose = choose.clone();
        let action = gio::ActionEntry::builder(name)
            .parameter_type(Some(glib::VariantTy::STRING))
            .activate(move |_: &adw::ApplicationWindow, _, network| {
                if let Some(network) = network.and_then(Variant::str) {
                    choose(network, choice);
                }
            })
            .build();
        window.add_action_entries([action]);
    }
    let action = gio::ActionEntry::builder(DISCONNECT)
        .parameter_type(Some(&<(String, String)>::static_variant_type()))
        .activate(move |_: &adw::ApplicationWindow, _, target| {
            let Some((network, name)) = target.and_then(Variant::get::<(String, String)>) else {
                return;
            };
            let pause = Pause::ALL.into_iter().find(|pause| pause.name() == name);
            if let (Some(pause), Ok(now)) = (pause, glib::DateTime::now_local()) {
                choose(&network, Choice::Disconnect(pause.end(&now)));
            }
        })
        .build();
    window.add_action_entries([action]);
}

impl Pause {
    const ALL: [Self; 3] = [Self::Hour, Self::Tomorrow, Self::Always];

    const fn name(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Tomorrow => "tomorrow",
            Self::Always => "always",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Hour => gettext("For an _Hour"),
            Self::Tomorrow => gettext("Until _Tomorrow"),
            Self::Always => gettext("Until I _Connect Again"),
        }
    }

    /// When the pause ends, in seconds since 1970. The night still belongs to the day before.
    fn end(self, now: &glib::DateTime) -> Option<i64> {
        match self {
            Self::Hour => Some(now.to_unix() + HOUR),
            Self::Tomorrow => {
                let day = if now.hour() < MORNING { now.clone() } else { now.add_days(1).ok()? };
                let (year, month, day) = day.ymd();
                let zone = now.timezone();
                let morning = glib::DateTime::new(&zone, year, month, day, MORNING, 0, 0.0);
                morning.ok().map(|morning| morning.to_unix())
            }
            Self::Always => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use halfop_link::Cause;

    use super::*;

    fn network(state: State) -> Network {
        Network {
            name: "Two \"words\"".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: Vec::new(),
        }
    }

    /// The labels and the targets of a menu with everything inside it.
    fn entries(menu: &impl IsA<gio::MenuModel>) -> Vec<String> {
        let mut entries = Vec::new();
        for index in 0..menu.n_items() {
            let text = |name: &str| {
                let value = menu.item_attribute_value(index, name, None);
                value.map(|value| value.str().map_or_else(|| value.to_string(), str::to_owned))
            };
            if let Some(label) = text("label") {
                let action = text("action").unwrap_or_default();
                entries.push(format!("{label} {action} {}", text("target").unwrap_or_default()));
            }
            for link in ["section", "submenu"] {
                entries.extend(menu.item_link(index, link).iter().flat_map(entries_of));
            }
        }
        entries
    }

    fn entries_of(menu: &gio::MenuModel) -> Vec<String> {
        entries(menu)
    }

    #[test]
    fn the_menu_offers_what_the_network_can_do() {
        let name = "Two \"words\"";
        for state in [State::Offline, State::Refused { reason: String::new(), cause: Cause::Login }]
        {
            assert_eq!(
                entries(&NetworkMenu::of(&network(state)).model()),
                [
                    format!("_Edit… win.edit-network {name}"),
                    format!("_Connect win.connect-network {name}"),
                    format!("_Remove… win.remove-network {name}"),
                ]
            );
        }
        let waiting = State::Waiting { until: 0, reason: String::new() };
        for state in [State::Online, State::Connecting, waiting] {
            let entries = entries(&NetworkMenu::of(&network(state)).model());
            let labels: Vec<_> =
                entries.iter().map(|entry| entry.split(" win.").next().unwrap().trim()).collect();
            assert_eq!(
                labels,
                [
                    "_Browse Channels…",
                    "_Edit…",
                    "_Disconnect",
                    "For an _Hour",
                    "Until _Tomorrow",
                    "Until I _Connect Again",
                    "_Remove…"
                ]
            );
        }
    }

    #[test]
    fn the_menu_of_a_chat_offers_what_is_possible() {
        const MUTE: [&str; 4] = ["M_ute", "For an _Hour", "For a _Day", "Until I _Unmute"];
        let labels = |name: &str, unread, can_peek, mute: Option<bool>, section| {
            let chat = Chat {
                name: name.to_owned(),
                is_channel: name.starts_with('#'),
                unread,
                mute: mute.map(|has_mentions| Mute { until: None, has_mentions }),
                section,
                ..Chat::default()
            };
            let place = Place { network: "Test".to_owned(), chat: chat.name.clone() };
            let target = format!("('Test', '{name}'");
            let entries = entries(&ChatMenu::new(place, &chat, can_peek).model());
            let label = |entry: String| {
                let (label, action) = entry.split_once(" win.").unwrap_or((entry.trim(), ""));
                assert!(action.is_empty() || action.contains(&target), "{entry}");
                label.to_owned()
            };
            entries.into_iter().map(label).filter(|label| !label.is_empty()).collect::<Vec<_>>()
        };
        let list = Section::Network;
        let whole = [
            &["_Peek", "_Mark as Read", "Pin to _Top", "_Detach"],
            &MUTE[..],
            &["_Copy Address", "Chat _Settings…", "_Leave"],
        ];
        assert_eq!(labels("#gtk", 3, true, None, list), whole.concat());
        let person = [&["Pin to _Top"], &MUTE[..], &["Chat _Settings…", "_Close"]].concat();
        assert_eq!(labels("beth", 0, false, None, list), person);
        let pin = Section::Pinned { place: 0 };
        assert_eq!(
            labels("#gtk", 0, false, Some(false), pin),
            [
                "Un_pin",
                "Un_mute",
                "Mute _Mentions Too",
                "_Copy Address",
                "Chat _Settings…",
                "_Leave"
            ],
            "a pinned channel cannot disappear"
        );
        assert_eq!(
            labels("#gtk", 0, false, Some(true), Section::Detached),
            [
                "Pin to _Top",
                "_Attach",
                "Un_mute",
                "A_llow Mentions",
                "_Copy Address",
                "Chat _Settings…",
                "_Leave"
            ]
        );
        assert_eq!(
            labels("beth", 0, false, Some(true), list),
            ["Pin to _Top", "Un_mute", "Chat _Settings…", "_Close"],
            "each private message is for the user"
        );
    }

    #[test]
    fn a_quiet_time_ends_after_an_hour_or_a_day() {
        assert_eq!(Quiet::ALL.map(|quiet| quiet.end(100)), [Some(3700), Some(86_500), None]);
    }

    #[test]
    fn a_pause_ends_in_an_hour_or_in_the_morning() {
        // Germany changes from summer to winter time in the night to 25 October 2026.
        let zone = glib::TimeZone::new(Some("Europe/Berlin"));
        let time = |day, hour, minute| {
            glib::DateTime::new(&zone, 2026, 10, day, hour, minute, 0.0).unwrap()
        };
        let evening = time(24, 22, 30);
        assert_eq!(Pause::Hour.end(&evening), Some(time(24, 23, 30).to_unix()));
        assert_eq!(Pause::Tomorrow.end(&evening), Some(time(25, 6, 0).to_unix()));
        assert_eq!(time(25, 6, 0).to_unix() - evening.to_unix(), 8 * HOUR + HOUR / 2);
        assert_eq!(Pause::Tomorrow.end(&time(25, 1, 0)), Some(time(25, 6, 0).to_unix()));
        assert_eq!(Pause::Tomorrow.end(&time(25, 6, 0)), Some(time(26, 6, 0).to_unix()));
        assert_eq!(Pause::Tomorrow.end(&time(31, 12, 0)), {
            let morning = glib::DateTime::new(&zone, 2026, 11, 1, 6, 0, 0.0).unwrap();
            Some(morning.to_unix())
        });
        assert_eq!(Pause::Always.end(&evening), None);
    }
}
