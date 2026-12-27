//! The end of the window, and the way out of all networks at once.
//!
//! A closed window looks as if Halfop has ended. So the first time, it asks what the user wants, and later it does that.

use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};
use halfop_link::{Network, Preferences, Request, State, WhenClosed};

use super::Window;
use crate::dialogs;

/// The last requests reach the background part in this time.
const FAREWELL: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Closing {
    /// Only the window goes away.
    Leave,
    Quit,
    Ask,
}

/// Without networks, there is nothing to stay connected to. Without the background part, nobody can keep an answer.
fn on_close(preferences: Option<&Preferences>, networks: &[Network]) -> Closing {
    match preferences.map(|preferences| preferences.window.when_closed) {
        Some(Some(WhenClosed::Quit)) => Closing::Quit,
        Some(None) if !networks.is_empty() => Closing::Ask,
        _ => Closing::Leave,
    }
}

/// Whether each network waits for the user, so that Halfop has no connection and makes none.
fn is_offline(networks: &[Network]) -> bool {
    networks.iter().all(|network| network.state == State::Offline)
}

fn question() -> adw::AlertDialog {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Stay Connected?"))
        .body(gettext(
            "Halfop can stay in your channels and collect messages while its window is closed. It remembers your answer.",
        ))
        .default_response("stay")
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("quit", &gettext("_Quit"));
    dialog.add_response("stay", &gettext("_Stay Connected"));
    dialog.set_response_appearance("stay", adw::ResponseAppearance::Suggested);
    dialog
}

impl Window {
    pub(super) fn connect_closing(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.frame.connect_close_request(move |_| {
            weak.upgrade().map_or(glib::Propagation::Proceed, |window| window.close())
        });
        for (name, request) in
            [("go-offline", Request::GoOffline), ("go-online", Request::GoOnline)]
        {
            let action = gio::SimpleAction::new(name, None);
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(window) = weak.upgrade() {
                    window.link.send(request.clone());
                }
            });
            action.set_enabled(false);
            self.frame.add_action(&action);
        }
    }

    /// The menu has only the entry that changes something.
    pub(super) fn show_offline(&self) {
        let networks = &self.model.borrow().networks;
        let (has_networks, is_offline) = (!networks.is_empty(), is_offline(networks));
        for (name, is_enabled) in [("go-offline", !is_offline), ("go-online", is_offline)] {
            let action = self.frame.lookup_action(name).and_downcast::<gio::SimpleAction>();
            if let Some(action) = action {
                action.set_enabled(has_networks && is_enabled);
            }
        }
    }

    fn close(self: &Rc<Self>) -> glib::Propagation {
        self.keep_drafts();
        let closing = {
            let model = self.model.borrow();
            on_close(model.preferences.as_ref(), &model.networks)
        };
        match closing {
            Closing::Leave => return glib::Propagation::Proceed,
            Closing::Quit => self.quit(),
            Closing::Ask => self.ask_about_closing(),
        }
        glib::Propagation::Stop
    }

    fn ask_about_closing(self: &Rc<Self>) {
        // The shortcut works above the question too.
        if self.asks.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let question = question();
        question.connect_response(None, move |_, answer| {
            let Some(window) = weak.upgrade() else { return };
            window.asks.set(false);
            match answer {
                "stay" => {
                    window.remember_closing(WhenClosed::StayConnected);
                    window.leave();
                }
                "quit" => {
                    window.remember_closing(WhenClosed::Quit);
                    window.quit();
                }
                _ => {}
            }
        });
        dialogs::ask(&question, &self.frame);
    }

    fn remember_closing(&self, when_closed: WhenClosed) {
        let mut preferences = self.model.borrow().preferences.clone().unwrap_or_default();
        preferences.window.when_closed = Some(when_closed);
        self.link.send(Request::ChangePreferences { preferences });
    }

    /// Ends the background part too.
    pub fn quit(&self) {
        self.link.send(Request::Quit);
        self.leave();
    }

    /// Ends only the window. It goes away at once, and the program a moment later.
    pub(super) fn leave(&self) {
        self.frame.set_visible(false);
        let app = self.frame.application();
        glib::timeout_add_local_once(FAREWELL, move || {
            if let Some(app) = app {
                app.quit();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use halfop_link::WindowSettings;

    use super::*;

    fn network(state: State) -> Network {
        Network {
            name: "Test".to_owned(),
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

    #[test]
    fn a_closed_window_asks_once_and_only_when_the_answer_matters() {
        let preferences = |when_closed| Preferences {
            window: WindowSettings { when_closed },
            ..Preferences::default()
        };
        let networks = [network(State::Online)];
        let (stay, quit) = (Some(WhenClosed::StayConnected), Some(WhenClosed::Quit));
        for (answer, networks, expected) in [
            (None, &networks[..], Closing::Ask),
            (stay, &networks, Closing::Leave),
            (quit, &networks, Closing::Quit),
            (None, &[], Closing::Leave),
            (quit, &[], Closing::Quit),
        ] {
            assert_eq!(on_close(Some(&preferences(answer)), networks), expected, "{answer:?}");
        }
        assert_eq!(on_close(None, &networks), Closing::Leave, "nobody can keep the answer");
    }

    #[test]
    fn halfop_is_offline_when_no_network_connects() {
        let waiting = State::Waiting { reason: String::new(), until: 0 };
        for (states, expected) in [
            (vec![State::Offline, State::Offline], true),
            (vec![State::Offline, State::Online], false),
            (vec![State::Offline, State::Connecting], false),
            (vec![waiting], false),
        ] {
            let networks: Vec<_> = states.into_iter().map(network).collect();
            assert_eq!(is_offline(&networks), expected, "{networks:?}");
        }
    }
}
