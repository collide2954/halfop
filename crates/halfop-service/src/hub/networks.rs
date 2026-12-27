//! The networks with their settings and connections.

use std::cmp::Reverse;
use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

use halfop_irc::{Client, Login, Moment, Output};
use halfop_link::{Cause, NetworkSettings, Notice, Password, Preferences, State};

use super::absence::Absence;
use super::encryption::Way;
use super::people::People;
use super::presence::Presence;
use super::{
    ConnectionId, Effect, FIRST_PAUSE, GOOD, Hub, LONGEST_PAUSE, NetworkState, UNTIL_CHANGED,
    UNTIL_UNMETERED, WITH_ALL, WindowId, chats, client_settings,
};
use crate::mention::Keywords;
use crate::notifications::Subject;
use crate::settings;

/// After this time awake, the computer did not go to sleep.
const SLEEP_TIME: Duration = Duration::from_secs(30);

impl Hub {
    pub(super) fn new_network(&self, settings: NetworkSettings) -> rusqlite::Result<NetworkState> {
        let mut client = Client::new(client_settings(&settings, None));
        // The names of the history follow the rule that the server named last.
        let stored = self.store.network(&settings.name)?;
        client.assume(stored.case_mapping);
        let mut chats = chats::load(&self.store, &settings.name, &client, self.now)?;
        for chat in &mut chats {
            chat.follow(self.file.preferences(), &settings.name);
        }
        if stored.online_until > 0 {
            let last = chats.iter().map(|chat| chat.last_time).max().unwrap_or_default();
            let since = if stored.is_online { last } else { 0 }.max(stored.online_until);
            let absence = Absence { since, is_crash: stored.is_online };
            for chat in chats.iter_mut().filter(|chat| client.wants(&chat.chat.name)) {
                chat.absence = Some(absence);
            }
        }
        let people = People::load(&self.store, &settings.name)?;
        Ok(NetworkState {
            chats,
            settings,
            client,
            state: State::Offline,
            connection: None,
            way: Way::default(),
            demand: None,
            rule: None,
            outgoing: Vec::new(),
            sent: VecDeque::new(),
            talk: None,
            question: None,
            presence: Presence::default(),
            listing: None,
            arrival: None,
            typed_keys: Vec::new(),
            people,
            writers: Vec::new(),
            room: 0,
            asker: None,
            attempts: 0,
            online: None,
            heard: None,
            noted: None,
            next_attempt: None,
            offline_until: stored.offline_until,
        })
    }

    /// What is wrong in new settings. The name can be that of the network itself.
    fn problem_in(&self, settings: &NetworkSettings, name: Option<&str>) -> Option<String> {
        let problem = settings::check(settings).map(|(_, problem)| problem);
        problem.or_else(|| self.breaks_rule(settings)).or_else(|| {
            let is_taken = name != Some(&settings.name) && self.find(&settings.name).is_some();
            is_taken.then(|| "Another network has this name".to_owned())
        })
    }

    pub(super) fn add_network(
        &mut self,
        window: WindowId,
        mut settings: NetworkSettings,
        password: Option<Password>,
        now: Moment,
    ) {
        settings.name = String::from(settings.name.trim());
        if let Some(text) = self.problem_in(&settings, None) {
            self.problem(Some(window), Some(&settings.name), None, text);
            return;
        }
        let network = self.new_network(settings.clone()).map_err(io::Error::other);
        let saved = network.and_then(|network| {
            self.file.set_network(settings.clone())?;
            Ok(network)
        });
        let network = match saved {
            Ok(network) => NetworkState { asker: Some(window), ..network },
            Err(error) => {
                self.problem(Some(window), Some(&settings.name), None, error.to_string());
                return;
            }
        };
        if let Some(password) = password {
            self.effects
                .push_back(Effect::StorePassword { network: settings.name.clone(), password });
        }
        self.networks.push(network);
        if self.networks.len() == 1 && self.starts_at_login {
            self.effects.push_back(Effect::StartAtLogin { is_on: true });
        }
        let index = self.networks.len() - 1;
        self.show_network(index);
        self.answer(window, Notice::Open { network: settings.name.clone(), chat: String::new() });
        if let Some(channel) = settings.channels.into_iter().next() {
            self.wish(window, settings.name, channel);
        }
        self.connect(index, now);
    }

    /// Sends the settings of a network for a form.
    pub(super) fn show_settings(&mut self, window: WindowId, name: &str) {
        let Some(index) = self.find(name) else { return };
        let settings = self.networks[index].settings.clone();
        match self.store.messages(name) {
            Ok(messages) => self.answer(window, Notice::Settings { settings, messages }),
            Err(error) => self.store_failed(&error),
        }
    }

    pub(super) fn change_network(
        &mut self,
        window: WindowId,
        name: &str,
        mut settings: NetworkSettings,
        password: Option<Password>,
        now: Moment,
    ) {
        let Some(index) = self.find(name) else { return };
        settings.name = String::from(settings.name.trim());
        // The form can be older than the last join.
        settings.channels = self.networks[index].client.wanted().to_vec();
        let new = settings.name.clone();
        let is_renamed = new != name;
        let problem = self.problem_in(&settings, Some(name)).or_else(|| {
            self.file.change_network(name, settings.clone()).err().map(|error| error.to_string())
        });
        if let Some(text) = problem {
            self.problem(Some(window), Some(name), None, text);
            return;
        }
        let had_login = self.networks[index].settings.account.is_some();
        if is_renamed {
            self.rename(name, &new);
            let (from, to) = (name.to_owned(), new.clone());
            self.effects.push_back(Effect::MovePassword { from, to, has_login: had_login });
        }
        match password {
            _ if settings.account.is_none() => {
                if had_login {
                    self.effects.push_back(Effect::DeletePassword { network: new.clone() });
                }
            }
            Some(password) => {
                self.effects.push_back(Effect::StorePassword { network: new.clone(), password });
            }
            None => {}
        }
        self.networks[index].asker = Some(window);
        self.apply(index, settings, now);
        self.show_network(index);
        if is_renamed {
            self.tell(Notice::NetworkRemoved { network: name.to_owned() });
        }
    }

    /// Moves all that belongs to a network to its new name.
    fn rename(&mut self, name: &str, new: &str) {
        if let Err(error) = self.store.rename_network(name, new) {
            self.store_failed(&error);
        }
        self.change_names(name, Some(new));
        self.notifications.remove_network(name);
        self.wishes.retain(|wish| wish.network != name);
        self.watches.retain(|watch| watch.network != name);
    }

    /// The keywords and the chats of a network stay with it. Without a new name, the network is gone, and its chats have
    /// no settings any more.
    fn change_names(&mut self, name: &str, new: Option<&str>) {
        let mut preferences = self.file.preferences().clone();
        if let Some(new) = new {
            let keywords = preferences.notifications.keywords.iter_mut();
            let keywords = keywords.filter_map(|keyword| keyword.network.as_mut());
            let chats = preferences.chats.iter_mut().map(|chat| &mut chat.network);
            for network in keywords.chain(chats).filter(|network| *network == name) {
                new.clone_into(network);
            }
        } else {
            preferences.chats.retain(|chat| chat.network != name);
        }
        if preferences != *self.file.preferences() {
            if let Err(error) = self.file.set_preferences(preferences) {
                tracing::warn!(%error, "the settings still have the old name of a network");
            }
            self.show_preferences();
        }
    }

    /// Uses new settings. An open connection stays, because only the user knows a good moment for a new one.
    fn apply(&mut self, index: usize, settings: NetworkSettings, now: Moment) {
        let network = &mut self.networks[index];
        let old = std::mem::replace(&mut network.settings, settings);
        if (&old.host, old.port) != (&network.settings.host, network.settings.port) {
            network.demand = None;
        }
        let settings = client_settings(&network.settings, None);
        match network.state {
            State::Offline => network.client.set_settings(settings),
            State::Online => {
                if old.nick != network.settings.nick {
                    network.client.change_nick(&network.settings.nick, now);
                }
                network.client.set_settings(settings);
                self.take(index, now);
            }
            State::Connecting | State::Waiting { .. } | State::Refused { .. } => {
                if network.connection.is_some() {
                    self.disconnect(index, now);
                }
                self.networks[index].attempts = 0;
                self.connect(index, now);
            }
        }
    }

    /// Keeps the new login, and connects with it.
    pub(super) fn log_in(
        &mut self,
        window: WindowId,
        name: &str,
        account: String,
        password: Password,
        now: Moment,
    ) {
        let Some(index) = self.find(name) else { return };
        let settings =
            NetworkSettings { account: Some(account), ..self.networks[index].settings.clone() };
        if let Err(error) = self.file.set_network(settings.clone()) {
            self.problem(Some(window), Some(name), None, error.to_string());
            return;
        }
        self.networks[index].settings = settings;
        self.effects.push_back(Effect::StorePassword { network: name.to_owned(), password });
        if self.networks[index].connection.is_some() {
            self.disconnect(index, now);
        }
        self.networks[index].attempts = 0;
        self.networks[index].asker = Some(window);
        self.connect(index, now);
    }

    pub(super) fn remove_network(
        &mut self,
        window: WindowId,
        name: &str,
        deletes_history: bool,
        now: Moment,
    ) {
        let Some(index) = self.find(name) else { return };
        if let Err(error) = self.file.remove_network(name) {
            self.problem(Some(window), Some(name), None, error.to_string());
            return;
        }
        let had_login = self.networks[index].settings.account.is_some();
        self.forget(index, now);
        self.change_names(name, None);
        if had_login {
            self.effects.push_back(Effect::DeletePassword { network: name.to_owned() });
        }
        self.effects.push_back(Effect::DeleteKeys { network: name.to_owned() });
        // Without a message, only lines such as those about people who join are left, and nobody can see them again.
        let is_empty = self.store.messages(name).is_ok_and(|count| count == 0);
        if (deletes_history || is_empty)
            && let Err(error) = self.store.delete_network(name)
        {
            self.store_failed(&error);
        }
        self.tell_saved();
        if self.networks.is_empty() {
            self.effects.push_back(Effect::StartAtLogin { is_on: false });
        }
    }

    /// Ends a network that is no longer in the settings.
    fn forget(&mut self, index: usize, now: Moment) {
        self.disconnect(index, now);
        let network = self.networks.remove(index);
        let name = network.settings.name;
        self.notifications.remove_network(&name);
        self.late.retain(|late| late.network != name);
        self.tell(Notice::NetworkRemoved { network: name });
        self.show_ignored();
    }

    /// Whether a change of the settings file matters now. A mistake can be repaired without a window.
    pub fn follows_file(&self) -> bool {
        !self.windows.is_empty() || self.file.mistake().is_some()
    }

    /// Follows the settings file after the user changed it with another program.
    pub fn check_file(&mut self, now: Moment) {
        self.now = now;
        if !self.file.refresh() {
            return;
        }
        self.show_preferences();
        let new = self.file.networks().to_vec();
        for index in (0..self.networks.len()).rev() {
            let name = &self.networks[index].settings.name;
            if new.iter().all(|settings| settings.name != *name) {
                // The history and the password stay, because the name can come back.
                self.forget(index, now);
            }
        }
        for settings in new {
            let Some(index) = self.find(&settings.name) else {
                self.add_from_file(settings, now);
                continue;
            };
            if self.networks[index].settings != settings {
                self.follow_channels(index, &settings.channels, now);
                self.apply(index, settings, now);
                self.show_network(index);
            }
        }
        self.tell(Notice::SettingsFile { mistake: self.file.mistake().cloned() });
    }

    pub(super) fn change_preferences(&mut self, window: WindowId, preferences: Preferences) {
        let wrong = preferences.mistake().map(|mistake| mistake.text);
        let wrong = wrong.or_else(|| {
            self.file.set_preferences(preferences).err().map(|error| error.to_string())
        });
        if let Some(text) = wrong {
            self.problem(Some(window), None, None, text);
        }
        // After a failure, the window learns that nothing has changed.
        self.show_preferences();
    }

    fn show_preferences(&mut self) {
        let preferences = self.file.preferences().clone();
        self.notifications.set_settings(preferences.notifications.clone());
        self.keywords = Keywords::new(&preferences.notifications.keywords);
        let starts = preferences.connections.start_at_login;
        if self.starts_at_login != starts && !self.networks.is_empty() {
            self.effects.push_back(Effect::StartAtLogin { is_on: starts });
        }
        self.starts_at_login = starts;
        for index in 0..self.networks.len() {
            self.follow_chat_settings(index);
        }
        self.follow_presence(self.now);
        self.follow_meter(self.now);
        self.tell(Notice::Preferences { preferences });
    }

    fn add_from_file(&mut self, settings: NetworkSettings, now: Moment) {
        match self.new_network(settings) {
            Ok(network) => {
                let connects = network.settings.connect;
                self.networks.push(network);
                let index = self.networks.len() - 1;
                self.show_network(index);
                if connects {
                    self.connect(index, now);
                }
            }
            Err(error) => self.store_failed(&error),
        }
    }

    /// Joins and leaves channels until they are those of the settings.
    fn follow_channels(&mut self, index: usize, channels: &[String], now: Moment) {
        let client = &mut self.networks[index].client;
        let support = client.support().clone();
        let is_in = |list: &[String], name: &str| list.iter().any(|one| support.is_same(one, name));
        let old = client.wanted().to_vec();
        for channel in channels.iter().filter(|channel| !is_in(&old, channel)) {
            client.join(channel, now);
        }
        for channel in old.iter().filter(|channel| !is_in(channels, channel)) {
            client.leave(channel, now);
        }
        self.take(index, now);
    }

    /// Writes the channels to the settings file, so that the next start joins them again.
    pub(super) fn save_channels(&mut self, index: usize) {
        let network = &mut self.networks[index];
        let channels = network.client.wanted().to_vec();
        if network.settings.channels == channels {
            return;
        }
        let name = network.settings.name.clone();
        network.settings.channels.clone_from(&channels);
        if let Err(error) = self.file.set_channels(&name, &channels) {
            self.problem(None, Some(&name), None, error.to_string());
        }
    }

    pub(super) fn connect_by_hand(&mut self, window: WindowId, index: usize, now: Moment) {
        let network = &mut self.networks[index];
        if network.state == State::Connecting {
            return;
        }
        if network.connection.is_some() {
            self.disconnect(index, now);
        }
        self.networks[index].attempts = 0;
        self.networks[index].asker = Some(window);
        self.connect(index, now);
    }

    /// Joins the channels although the network does not confirm the login.
    pub(super) fn join_anyway(&mut self, index: usize, now: Moment) {
        let network = &mut self.networks[index];
        network.client.join_anyway(now);
        self.notifications.remove(&Subject::network(&network.settings.name));
        self.take(index, now);
        self.show_network(index);
    }

    /// Stays offline until this time, or until the user connects again.
    pub(super) fn disconnect_by_hand(
        &mut self,
        index: usize,
        until: Option<i64>,
        reason: Option<&str>,
        now: Moment,
    ) {
        let until = until.unwrap_or(UNTIL_CHANGED);
        self.pause(index, until, "You disconnected the network", reason, now);
    }

    /// Stays offline until this time. `cause` is for the messages that wait, and others see `reason`.
    pub(super) fn pause(
        &mut self,
        index: usize,
        until: i64,
        cause: &str,
        reason: Option<&str>,
        now: Moment,
    ) {
        self.disconnect_with(index, reason, now);
        self.fail_waiting(index, cause);
        let network = &mut self.networks[index];
        network.offline_until = until;
        let stored = self.store.set_offline_until(&network.settings.name, network.offline_until);
        if let Err(error) = stored {
            self.store_failed(&error);
        }
        self.show_network(index);
    }

    /// Leaves all networks, also those that would come back by themselves.
    pub(super) fn go_offline(&mut self, now: Moment) {
        for index in 0..self.networks.len() {
            if self.networks[index].offline_until != UNTIL_CHANGED {
                self.disconnect_by_hand(index, Some(WITH_ALL), None, now);
            }
        }
    }

    /// Returns to the networks of the time before. If the user had left each of them, all of them come back.
    pub(super) fn go_online(&mut self, now: Moment) {
        let has_left = self.networks.iter().any(|network| network.offline_until == WITH_ALL);
        for index in 0..self.networks.len() {
            let network = &mut self.networks[index];
            let is_with_all = [WITH_ALL, UNTIL_UNMETERED].contains(&network.offline_until);
            if network.state == State::Offline && (!has_left || is_with_all) {
                network.attempts = 0;
                self.connect(index, now);
            }
        }
    }

    /// When a network comes back that the user disconnected for a while.
    pub(super) fn next_return(&self, network: &NetworkState) -> Option<Instant> {
        let seconds = network.end_of_pause()? - self.now.time.as_second();
        Some(self.now.at + Duration::from_secs(u64::try_from(seconds).unwrap_or_default()))
    }

    /// Connects the networks whose pause is over.
    pub(super) fn end_pauses(&mut self, now: Moment) {
        for index in 0..self.networks.len() {
            if self.next_return(&self.networks[index]).is_some_and(|end| end <= now.at) {
                self.connect(index, now);
            }
        }
    }

    pub(super) fn connect(&mut self, index: usize, now: Moment) {
        self.last_connection += 1;
        let connection = ConnectionId(self.last_connection);
        let network = &mut self.networks[index];
        network.connection = Some(connection);
        network.next_attempt = None;
        if std::mem::take(&mut network.offline_until) != 0
            && let Err(error) = self.store.set_offline_until(&network.settings.name, 0)
        {
            tracing::warn!(%error, "the end of a pause cannot be saved");
        }
        let name = network.settings.name.clone();
        if let State::Refused { .. } = std::mem::replace(&mut network.state, State::Connecting) {
            self.notifications.remove(&Subject::network(&name));
        }
        if network.settings.account.is_some() {
            self.effects.push_back(Effect::LoadPassword { connection, network: name });
        } else {
            self.open(index, connection, None);
        }
        self.show_network(index);
        self.take(index, now);
    }

    fn open(&mut self, index: usize, connection: ConnectionId, login: Option<Login>) {
        let way = self.way(index);
        let first = self.first_channels(index);
        let network = &mut self.networks[index];
        network.client.set_settings(client_settings(&network.settings, login));
        network.client.join_first(first);
        network.way = way.clone();
        network.rule = None;
        let name = &network.settings.name;
        let Way { host, port, is_encrypted: tls } = way;
        let text = if tls { "with TLS" } else { "without encryption" };
        tracing::info!("{name}: connecting to {host} on port {port} {text}");
        self.effects.push_back(Effect::Open { connection, host, port, tls });
    }

    /// The channels that a window waits for, and then those that the user read last.
    fn first_channels(&self, index: usize) -> Vec<String> {
        let network = &self.networks[index];
        let wishes = self.wishes.iter().filter(|wish| wish.network == network.settings.name);
        let mut chats: Vec<_> = network.chats.iter().map(|chat| &chat.chat).collect();
        chats.sort_by_key(|chat| Reverse(chat.seen));
        let chats = chats.into_iter().map(|chat| &chat.name);
        wishes.map(|wish| &wish.channel).chain(chats).cloned().collect()
    }

    /// The answer to [`Effect::LoadPassword`].
    pub fn password(
        &mut self,
        connection: ConnectionId,
        answer: Result<Option<Password>, String>,
        now: Moment,
    ) {
        self.now = now;
        let Some(index) = self.find_connection(connection) else { return };
        let account = self.networks[index].settings.account.clone().unwrap_or_default();
        match answer {
            Ok(Some(Password(password))) => {
                self.open(index, connection, Some(Login { account, password }));
            }
            Ok(None) => {
                let reason = "The keyring lacks a password for this network".to_owned();
                tracing::warn!(
                    "{}: no password in the keyring",
                    self.networks[index].settings.name
                );
                self.refuse(index, Cause::Login, reason, now);
            }
            Err(error) => {
                let name = &self.networks[index].settings.name;
                tracing::warn!("{name}: the keyring cannot be read: {error}");
                let reason = "The keyring for passwords is not available".to_owned();
                self.refuse(index, Cause::Login, reason, now);
            }
        }
    }

    pub fn connected(&mut self, connection: ConnectionId, now: Moment) {
        self.now = now;
        if let Some(index) = self.find_connection(connection) {
            let network = &mut self.networks[index];
            network.client.open(network.way.is_encrypted, now);
            self.take(index, now);
        }
    }

    pub fn received(&mut self, connection: ConnectionId, bytes: &[u8], now: Moment) {
        self.now = now;
        if let Some(index) = self.find_connection(connection) {
            self.networks[index].client.receive(bytes, now);
            self.take(index, now);
            self.is_online(index, now);
        }
    }

    /// A connection ended, or never began.
    pub fn disconnected(&mut self, connection: ConnectionId, reason: String, now: Moment) {
        self.now = now;
        let Some(index) = self.find_connection(connection) else { return };
        self.renew_rule(index, now);
        let heard = self.networks[index].heard.unwrap_or(now.time.as_millisecond());
        self.goes_offline(index, heard);
        self.remove_writers(index, |_, _| true);
        let network = &mut self.networks[index];
        let reason = if network.way.is_encrypted && !network.settings.tls {
            // The user expects a connection without encryption, and another reason would only confuse.
            format!("{reason}. This server allows only encrypted connections")
        } else {
            reason
        };
        network.connection = None;
        network.asker = None;
        network.client.closed();
        if network.online.take().is_some_and(|online| now.at.duration_since(online.at) >= GOOD) {
            network.attempts = 0;
        }
        let pause = FIRST_PAUSE.saturating_mul(1 << network.attempts.min(16)).min(LONGEST_PAUSE);
        // Without a difference, all networks and all users would return at the same moment.
        let spread = u64::from(now.time.subsec_nanosecond().unsigned_abs()) % 1000;
        let pause = pause + Duration::from_millis(spread);
        network.attempts += 1;
        network.next_attempt = Some(now.at + pause);
        let name = &network.settings.name;
        tracing::warn!("{name}: {reason}. The next attempt is in {} s", pause.as_secs());
        self.notifications.away(name, &reason, now.at);
        let until = now.time.as_second() + i64::try_from(pause.as_secs()).unwrap_or_default();
        network.state = State::Waiting { until, reason };
        self.take(index, now);
        self.show_network(index);
    }

    /// The connection of the computer to the internet came back or went away.
    pub fn set_online(&mut self, is_online: bool, now: Moment) {
        self.notifications.set_online(is_online, now.at);
        if is_online {
            self.wake(now);
        }
    }

    /// The computer goes to sleep. The servers hear a goodbye, because the others would otherwise see the
    /// user for some more minutes.
    pub fn sleep(&mut self, now: Moment) {
        self.now = now;
        tracing::info!("The computer goes to sleep");
        for index in 0..self.networks.len() {
            let network = &self.networks[index];
            if network.connection.is_none() && network.next_attempt.is_none() {
                continue;
            }
            self.disconnect(index, now);
            // An answer from yesterday does not fit into the conversation of today.
            let reason = "The computer went to sleep";
            self.fail_waiting(index, reason);
            let network = &mut self.networks[index];
            network.attempts = 0;
            // The computer can also stay awake, and then nothing else brings the network back.
            network.next_attempt = Some(now.at + SLEEP_TIME);
            let until = now.time.as_second() + SLEEP_TIME.as_secs().cast_signed();
            network.state = State::Waiting { until, reason: reason.to_owned() };
            self.show_network(index);
        }
    }

    /// The computer woke up, or its network came back. Waiting networks connect at once.
    pub fn wake(&mut self, now: Moment) {
        self.now = now;
        tracing::info!("The computer or its network is back");
        self.notifications.wake(now.at);
        for index in 0..self.networks.len() {
            let network = &mut self.networks[index];
            if network.next_attempt.is_some() {
                network.attempts = 0;
                self.connect(index, now);
            } else {
                network.client.check(now);
                self.take(index, now);
            }
        }
        self.end_pauses(now);
    }

    pub(super) fn disconnect(&mut self, index: usize, now: Moment) {
        self.disconnect_with(index, None, now);
    }

    /// Disconnects with a text that others see.
    fn disconnect_with(&mut self, index: usize, reason: Option<&str>, now: Moment) {
        if self.networks[index].connection.is_some() {
            self.renew_rule(index, now);
            self.goes_offline(index, now.time.as_millisecond());
        }
        let network = &mut self.networks[index];
        network.next_attempt = None;
        network.online = None;
        network.state = State::Offline;
        self.notifications.remove(&Subject::network(&network.settings.name));
        if let Some(connection) = network.connection.take() {
            tracing::info!("{}: disconnected", network.settings.name);
            if network.client.is_online() {
                let usual = self.file.preferences().privacy.quit_text.as_deref();
                network.client.quit(reason.or(usual));
                while let Some(output) = network.client.poll() {
                    if let Output::Send(bytes) = output {
                        self.effects.push_back(Effect::Send { connection, bytes });
                    }
                }
            }
            self.effects.push_back(Effect::Close { connection });
        }
        self.networks[index].client.closed();
        self.take(index, now);
        self.show_network(index);
    }

    /// Stops until the user changes something.
    pub(super) fn refuse(&mut self, index: usize, cause: Cause, reason: String, now: Moment) {
        self.disconnect(index, now);
        self.fail_waiting(index, "The network does not let you in");
        let network = &mut self.networks[index];
        let name = &network.settings.name;
        tracing::warn!("{name}: waiting for the user");
        if network.asker.is_none() {
            self.notifications.refused(name, cause, &reason, now.at);
        }
        network.state = State::Refused { reason, cause };
        self.show_network(index);
    }
}
