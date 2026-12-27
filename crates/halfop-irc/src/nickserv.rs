//! The login by a message to `NickServ`, for a network without SASL.

use std::time::{Duration, Instant};

use crate::client::Client;
use crate::{Event, Message, Moment};

const NICKSERV: &str = "NickServ";
/// The time that the service has to answer.
const PATIENCE: Duration = Duration::from_secs(30);
/// The services of a network can go away and return, but they count wrong logins.
const MOST_ATTEMPTS: u8 = 3;
/// How the service refuses a login. Another answer, such as a request to log in, is no refusal.
const REFUSALS: [&str; 2] = ["Identify failed", "is not registered"];

/// Where the login of a connection is.
#[derive(Clone, Debug, Default)]
pub(crate) struct ServiceLogin {
    step: Step,
    attempts: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Step {
    #[default]
    None,
    /// The service got the login at this time.
    Asked(Instant),
    Unanswered,
    /// The channels do not wait for a login any more.
    Done,
}

impl ServiceLogin {
    pub fn next_tick(&self) -> Option<Instant> {
        match self.step {
            Step::Asked(start) => Some(start + PATIENCE),
            _ => None,
        }
    }
}

impl Client {
    /// Sends the login if the channels have to wait for it. The result is false if they do not.
    pub(crate) fn waits_for_nickserv(&mut self, now: Moment) -> bool {
        if self.settings.login.is_none() || !self.settings.uses_nickserv || self.has_sasl() {
            return false;
        }
        match self.service_login.step {
            Step::None => {
                self.ask_nickserv(now);
                true
            }
            Step::Asked(_) | Step::Unanswered => true,
            Step::Done => false,
        }
    }

    fn ask_nickserv(&mut self, now: Moment) {
        let Some(login) = &self.settings.login else { return };
        let mut command = format!("IDENTIFY {}", login.password);
        if !self.support.is_same(&self.nick, &login.account) {
            // The service then also gives the user the nick of the account.
            command = format!("{command} {}", login.account);
        }
        self.service_login.step = Step::Asked(now.at);
        self.service_login.attempts += 1;
        self.send_now(&Message::new("PRIVMSG", [NICKSERV, &command]));
    }

    /// A service or the server confirmed a login.
    pub(crate) fn has_logged_in(&mut self, now: Moment) {
        match std::mem::replace(&mut self.service_login.step, Step::Done) {
            Step::Asked(_) | Step::Unanswered => {
                self.event(Event::LoggedIn);
                self.join_wanted(now);
            }
            Step::None | Step::Done => self.join_refused(now),
        }
    }

    /// Whether the channels wait for the user, because the login has no answer.
    pub fn misses_login(&self) -> bool {
        self.service_login.step == Step::Unanswered
    }

    /// Joins the channels without the login, because the user wants that.
    pub fn join_anyway(&mut self, now: Moment) {
        if matches!(self.service_login.step, Step::Asked(_) | Step::Unanswered) {
            self.service_login.step = Step::Done;
            self.join_wanted(now);
        }
    }

    fn join_wanted(&mut self, now: Moment) {
        let missing = self.wanted.iter().filter(|name| self.channel(name).is_none());
        let missing = missing.cloned().collect();
        self.join_later(missing, now);
    }

    /// Reads a notice from the service.
    pub(crate) fn hear_nickserv(&mut self, nick: &str, text: &str, now: Moment) {
        if !nick.eq_ignore_ascii_case(NICKSERV) {
            return;
        }
        match self.service_login.step {
            Step::Asked(_) if REFUSALS.iter().any(|refusal| text.contains(refusal)) => {
                let text = text.split_ascii_whitespace().collect::<Vec<_>>().join(" ");
                self.refuse_login(None, &text);
            }
            Step::Unanswered if self.service_login.attempts < MOST_ATTEMPTS => {
                self.ask_nickserv(now);
            }
            _ => {}
        }
    }

    /// The server says that the service is away.
    pub(crate) fn misses_nickserv(&mut self, nick: &str) -> bool {
        let is_login = matches!(self.service_login.step, Step::Asked(_))
            && nick.eq_ignore_ascii_case(NICKSERV);
        if is_login {
            self.give_nickserv_up();
        }
        is_login
    }

    pub(crate) fn check_nickserv(&mut self, now: Instant) {
        if self.service_login.next_tick().is_some_and(|end| end <= now) {
            self.give_nickserv_up();
        }
    }

    fn give_nickserv_up(&mut self) {
        self.service_login.step = Step::Unanswered;
        self.event(Event::LoginUnanswered);
    }

    /// Whether a server returned the login itself, which has the password.
    pub(crate) fn is_login(&self, chat: &str, text: &str) -> bool {
        let login = self.settings.login.as_ref().filter(|_| self.settings.uses_nickserv);
        chat.eq_ignore_ascii_case(NICKSERV)
            && login.is_some_and(|login| {
                text.strip_prefix("IDENTIFY ").is_some_and(|rest| rest.starts_with(&login.password))
            })
    }
}
