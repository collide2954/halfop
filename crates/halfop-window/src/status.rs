//! Shows a problem with one action. It is a banner above a chat, or a page while there is no chat.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Cause, Chat, Network, Outside, State};

use crate::announce::announce;
use crate::rows::Clock;

/// Something that the user has to know, and what they can do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub text: String,
    pub icon: Option<&'static str>,
    pub action: Option<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Replaces the background part.
    Restart,
    Connect,
    LogIn,
    EditNick,
    /// Joins the channels without a login.
    JoinAnyway,
    /// Joins the open channel.
    Join,
    EnterPassword,
    /// Shows what is wrong in the settings file.
    ShowMistake,
}

impl Action {
    fn label(self) -> String {
        match self {
            Self::Restart => gettext("Restart"),
            Self::Connect => gettext("Connect"),
            Self::LogIn => gettext("Log In…"),
            Self::EditNick => gettext("Edit…"),
            Self::JoinAnyway => gettext("Join Anyway"),
            Self::Join => gettext("Join"),
            Self::EnterPassword => gettext("Enter Password…"),
            Self::ShowMistake => gettext("Show"),
        }
    }
}

impl Problem {
    pub const fn new(text: String, action: Option<Action>) -> Self {
        Self { text, icon: None, action }
    }

    pub const fn warning(text: String, action: Option<Action>) -> Self {
        Self { text, icon: Some("dialog-warning-symbolic"), action }
    }

    /// Why a network is not online, or not in its channels.
    pub fn of(network: &Network, clock: &Clock) -> Option<Self> {
        let because = |text: String, reason: &str| text.replace("{reason}", reason);
        let (text, action) = match &network.state {
            State::Online if network.misses_login => {
                let text = gettext("NickServ does not confirm your login, so your channels wait");
                (text, Some(Action::JoinAnyway))
            }
            State::Online => return None,
            State::Offline if network.saves_data => {
                let text = gettext("Not connected, because this connection is metered");
                (text, Some(Action::Connect))
            }
            State::Offline => {
                let text = network.offline_until.map_or_else(
                    || gettext("Not connected"),
                    |until| {
                        let time = clock.minute(until * 1000);
                        gettext("Not connected until {time}").replace("{time}", &time)
                    },
                );
                (text, Some(Action::Connect))
            }
            State::Connecting => (gettext("Connecting…"), None),
            State::Waiting { reason, .. } => {
                let text = gettext("{reason}. Halfop tries again soon.");
                (because(text, reason), Some(Action::Connect))
            }
            State::Refused { reason, cause } => {
                let (text, action) = match cause {
                    // Another attempt with the same password would fail again.
                    Cause::Login => {
                        (gettext("The server refused the login: {reason}"), Action::LogIn)
                    }
                    // The reason is a whole sentence.
                    Cause::Nick => ("{reason}".to_owned(), Action::EditNick),
                    Cause::Ban => {
                        (gettext("The network does not let you in: {reason}"), Action::Connect)
                    }
                };
                (because(text, reason), Some(action))
            }
        };
        Some(Self::new(text, action))
    }

    /// Why the user is not in a channel of a network that is online.
    pub fn of_channel(chat: &Chat) -> Option<Self> {
        let (text, action) = match chat.outside.as_ref()? {
            Outside::Left => (gettext("You are not in this channel"), Action::Join),
            // The server explains it, for example with "Cannot join channel (+i) - you must be invited".
            Outside::Refused { reason } => (reason.clone(), Action::Join),
            Outside::Password => (gettext("This channel has a password"), Action::EnterPassword),
        };
        Some(Self::new(text, Some(action)))
    }
}

/// The banner above a chat.
#[derive(Clone, Debug)]
pub struct StatusBanner {
    pub banner: adw::Banner,
    action: Rc<Cell<Option<Action>>>,
}

impl StatusBanner {
    /// `press` runs when the user chooses the action.
    pub fn new(press: impl Fn(Action) + 'static) -> Self {
        // The text can be from a server.
        let banner = adw::Banner::builder().use_markup(false).build();
        let action = Rc::new(Cell::new(None));
        let current = Rc::clone(&action);
        banner.connect_button_clicked(move |_| {
            if let Some(action) = current.get() {
                press(action);
            }
        });
        Self { banner, action }
    }

    pub fn show(&self, problem: &Problem) {
        let Problem { text, action, .. } = problem;
        if !self.banner.is_revealed() || self.banner.title() != *text {
            announce(&self.banner, text, gtk::AccessibleAnnouncementPriority::Medium);
        }
        self.action.set(*action);
        self.banner.set_title(text);
        self.banner.set_button_label(action.map(Action::label).as_deref());
        self.banner.set_revealed(true);
    }

    pub fn hide(&self) {
        self.banner.set_revealed(false);
    }
}

/// The page of a window that has nothing else to show.
#[derive(Clone, Debug)]
pub struct StatusPage {
    pub page: adw::StatusPage,
    button: gtk::Button,
    action: Rc<Cell<Option<Action>>>,
}

impl StatusPage {
    /// `press` runs when the user chooses the action.
    pub fn new(press: impl Fn(Action) + 'static) -> Self {
        let button = gtk::Button::builder()
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let action = Rc::new(Cell::new(None));
        let current = Rc::clone(&action);
        button.connect_clicked(move |_| {
            if let Some(action) = current.get() {
                press(action);
            }
        });
        let page = adw::StatusPage::builder().css_classes(["compact"]).child(&button).build();
        Self { page, button, action }
    }

    pub fn show(&self, problem: &Problem) {
        let Problem { text, icon, action } = problem;
        announce(&self.button, text, gtk::AccessibleAnnouncementPriority::Medium);
        self.page.set_icon_name(*icon);
        self.page.set_title(text);
        self.action.set(*action);
        self.button.set_label(&action.map_or_default(Action::label));
        self.button.set_visible(action.is_some());
    }
}

/// Tells the user something that happened while no window was open.
pub fn report(title: &str, text: &str) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::builder().heading(title).body(text).build();
    dialog.add_response("close", &gettext("_Close"));
    dialog
}

#[cfg(test)]
mod tests {
    use gtk::glib;

    use super::*;

    fn problem(state: State, offline_until: Option<i64>, has_24_hours: bool) -> Option<Problem> {
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state,
            offline_until,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: Vec::new(),
        };
        Problem::of(&network, &Clock { zone: glib::TimeZone::utc(), has_24_hours })
    }

    #[test]
    fn each_refusal_has_its_own_action() {
        for (cause, action, text) in [
            (Cause::Login, Action::LogIn, "The server refused the login: No"),
            (Cause::Nick, Action::EditNick, "No"),
            (Cause::Ban, Action::Connect, "The network does not let you in: No"),
        ] {
            let refused = State::Refused { reason: "No".to_owned(), cause };
            assert_eq!(
                problem(refused, None, true),
                Some(Problem::new(text.to_owned(), Some(action)))
            );
        }
        assert_eq!(problem(State::Online, None, true), None);
    }

    #[test]
    fn a_login_without_an_answer_leaves_the_channels_to_the_user() {
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: Some("ada".to_owned()),
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: true,
            host: "irc.example.org".to_owned(),
            chats: Vec::new(),
        };
        let clock = Clock { zone: glib::TimeZone::utc(), has_24_hours: true };
        let action = Problem::of(&network, &clock).and_then(|problem| problem.action);
        assert_eq!(action, Some(Action::JoinAnyway));
    }

    #[test]
    fn a_channel_says_why_the_user_is_not_there() {
        let problem = |outside| Problem::of_channel(&Chat { outside, ..Chat::default() });
        assert_eq!(problem(None), None);
        let reason = "Cannot join channel (+i)".to_owned();
        for (outside, text, action) in [
            (Outside::Left, "You are not in this channel", Action::Join),
            (Outside::Refused { reason }, "Cannot join channel (+i)", Action::Join),
            (Outside::Password, "This channel has a password", Action::EnterPassword),
        ] {
            assert_eq!(problem(Some(outside)), Some(Problem::new(text.to_owned(), Some(action))));
        }
    }

    #[test]
    fn a_metered_connection_is_the_reason_until_the_user_connects() {
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Offline,
            offline_until: None,
            saves_data: true,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: Vec::new(),
        };
        let clock = Clock { zone: glib::TimeZone::utc(), has_24_hours: true };
        let problem = Problem::of(&network, &clock).unwrap();
        assert_eq!(problem.text, "Not connected, because this connection is metered");
        assert_eq!(problem.action, Some(Action::Connect));
    }

    #[test]
    fn a_pause_says_when_it_ends_in_the_clock_of_the_user() {
        let morning = 1_798_524_000;
        let connect = Some(Action::Connect);
        for (until, has_24_hours, text) in [
            (None, true, "Not connected"),
            (Some(morning), true, "Not connected until 06:00"),
            (Some(morning), false, "Not connected until 6:00 AM"),
        ] {
            let expected = Problem::new(text.to_owned(), connect);
            assert_eq!(problem(State::Offline, until, has_24_hours), Some(expected));
        }
    }
}
