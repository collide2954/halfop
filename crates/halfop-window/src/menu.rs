//! The menu of a network, which the sidebar and the page of the network have.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib::Variant;
use gtk::{gio, glib};
use halfop_link::{Network, State};

const EDIT: &str = "edit-network";
const CONNECT: &str = "connect-network";
const DISCONNECT: &str = "disconnect-network";
const REMOVE: &str = "remove-network";

const HOUR: i64 = 60 * 60;
/// The hour at which a new day starts for a person.
const MORNING: i32 = 6;

/// What decides the entries of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkMenu {
    network: String,
    /// There is a connection, or Halfop tries to get one.
    is_active: bool,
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
        Self { network: network.name.clone(), is_active }
    }

    pub fn model(&self) -> gio::Menu {
        let name = &self.network;
        let menu = gio::Menu::new();
        menu.append_item(&entry(&gettext("_Edit…"), EDIT, &name.to_variant()));
        if self.is_active {
            let pauses = gio::Menu::new();
            for pause in Pause::ALL {
                let target = (name, pause.name()).to_variant();
                pauses.append_item(&entry(&pause.label(), DISCONNECT, &target));
            }
            menu.append_submenu(Some(&gettext("_Disconnect")), &pauses);
        } else {
            menu.append_item(&entry(&gettext("_Connect"), CONNECT, &name.to_variant()));
        }
        let end = gio::Menu::new();
        end.append_item(&entry(&gettext("_Remove…"), REMOVE, &name.to_variant()));
        menu.append_section(None, &end);
        menu
    }
}

fn entry(label: &str, action: &str, target: &Variant) -> gio::MenuItem {
    let entry = gio::MenuItem::new(Some(label), None);
    entry.set_action_and_target_value(Some(&format!("win.{action}")), Some(target));
    entry
}

/// `choose` gets the network and what the user chose for it.
pub fn connect(window: &adw::ApplicationWindow, choose: impl Fn(&str, Choice) + Clone + 'static) {
    for (name, choice) in
        [(EDIT, Choice::Edit), (CONNECT, Choice::Connect), (REMOVE, Choice::Remove)]
    {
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
            misses_login: false,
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
