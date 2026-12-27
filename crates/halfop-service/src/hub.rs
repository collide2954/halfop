//! Decides what happens to the networks, the chats and the windows.
//!
//! The hub does not open connections itself. It returns each [`Effect`] for the runtime, so a test plays
//! the network, the keyring and the clock.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::time::{Duration, Instant};

use halfop_irc::{Client, Event, Login, Moment, Output, Settings};
use halfop_link::{
    Cause, Extent, Format, Ignored, Kind, Network, NetworkSettings, Notice, Password, Position,
    Query, Request, State, VERSION,
};

use crate::channel_lists::ChannelLists;
use crate::mention::Keywords;
use crate::notifications::{Change, Notifications, Subject};
use crate::settings::SettingsFile;
use crate::store::{EncryptionRule, Store, is_damage};

mod absence;
mod arrival;
mod chats;
mod commands;
mod encryption;
mod history;
mod ignoring;
mod keys;
mod list;
mod listing;
mod metered;
mod networks;
mod people;
mod presence;
mod requests;
mod room;
mod speech;
mod typing;
mod watching;
mod windows;

pub use chats::{memory_report, repair_report};

use arrival::Arrival;
use chats::{ChatState, Late};
use commands::Question;
use encryption::Way;
use history::Deletion;
use listing::Listing;
use people::People;
use presence::Presence;
use speech::Outgoing;
use typing::Writer;

/// The name of the program with its version.
pub const PROGRAM: &str = concat!("Halfop ", env!("CARGO_PKG_VERSION"));

/// The pause before the first new attempt. Each further one doubles it, up to the longest.
const FIRST_PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
/// A connection that lasted this long was good, so the pauses start again.
const GOOD: Duration = Duration::from_secs(60);
/// A network with one of these ends of its pause waits for the user, who disconnected this one or all of them.
const UNTIL_CHANGED: i64 = i64::MAX;
const WITH_ALL: i64 = i64::MAX - 1;
const UNTIL_UNMETERED: i64 = i64::MAX - 2;
/// A list of members goes to the windows at most this often.
const MEMBERS_PAUSE: Duration = Duration::from_millis(200);
/// The time that a service has to answer a command.
const ANSWER_TIME: Duration = Duration::from_secs(60);
/// The seconds that the clock of a server can be behind.
const CLOCK_ERROR: i64 = 10;

/// A window that is connected to the background part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

/// One attempt to connect to a network. An event of an older attempt means nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConnectionId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Sends a notice to one window, or to all of them.
    Notice {
        to: Option<WindowId>,
        notice: Notice,
    },
    /// Ends the connection of a window.
    CloseWindow {
        window: WindowId,
    },
    Open {
        connection: ConnectionId,
        host: String,
        port: u16,
        tls: bool,
    },
    Send {
        connection: ConnectionId,
        bytes: Vec<u8>,
    },
    Close {
        connection: ConnectionId,
    },
    /// Reads the password of a network from the keyring for [`Hub::password`].
    LoadPassword {
        connection: ConnectionId,
        network: String,
    },
    /// Reads the password of a channel from the keyring for [`Hub::key`].
    LoadKey {
        connection: ConnectionId,
        network: String,
        channel: String,
    },
    StoreKey {
        network: String,
        channel: String,
        password: Password,
    },
    /// Deletes the passwords of all channels of a network.
    DeleteKeys {
        network: String,
    },
    StorePassword {
        network: String,
        password: Password,
    },
    DeletePassword {
        network: String,
    },
    /// A network has another name, so its passwords get that too.
    MovePassword {
        from: String,
        to: String,
        /// Without a login, only channels can have a password.
        has_login: bool,
    },
    /// Starts the background part at each login, or no longer.
    StartAtLogin {
        is_on: bool,
    },
    Notification(Change),
    /// Measures the free space beside the history for [`Hub::room`].
    MeasureRoom,
    /// Counts the messages in a part of the history, for [`Notice::Counted`].
    Count {
        window: WindowId,
        extent: Extent,
    },
    /// Writes a part of the history into a new file, for [`Notice::Exported`].
    Export {
        window: WindowId,
        extent: Extent,
        format: Format,
        path: String,
    },
    /// Searches the history for [`Notice::Found`], and ends the search before.
    Search {
        window: WindowId,
        number: u64,
        query: Query,
        before: Option<i64>,
        limit: u32,
    },
    /// Opens the window at a chat, and there at a line.
    OpenWindow {
        subject: Subject,
        line: Option<i64>,
        token: Option<String>,
    },
    /// Deletes all data of the user at the end, for which [`Effect::Exit`] follows.
    DeleteEverything,
    /// Ends the background part once the connections are closed.
    Exit,
}

/// The last command of the user to a service of the network.
#[derive(Debug)]
struct Talk {
    /// The nick of the service, in the form that is equal for all its spellings.
    service: String,
    /// Where the user typed the command.
    chat: String,
    start: Instant,
}

#[derive(Debug)]
struct NetworkState {
    settings: NetworkSettings,
    client: Client,
    state: State,
    connection: Option<ConnectionId>,
    /// How this connection reaches the server.
    way: Way,
    /// The encrypted port that the server named on a connection without encryption.
    demand: Option<u16>,
    /// For how many seconds the server of this connection takes only encrypted ones.
    rule: Option<i64>,
    chats: Vec<ChatState>,
    /// The messages of the user that the server does not have.
    outgoing: Vec<Outgoing>,
    /// The last messages that went out.
    sent: VecDeque<Outgoing>,
    talk: Option<Talk>,
    question: Option<Question>,
    presence: Presence,
    listing: Option<Listing>,
    /// The list of channels that the user joins now.
    arrival: Option<Arrival>,
    /// The passwords of channels that the user typed, until the server takes them.
    typed_keys: Vec<(String, Password)>,
    people: People,
    writers: Vec<Writer>,
    /// The windows know this number of bytes for a message.
    room: usize,
    /// The window that asked for this attempt. It shows a refusal itself.
    asker: Option<WindowId>,
    /// The attempts since the last good connection.
    attempts: u32,
    /// When the network came online.
    online: Option<Moment>,
    /// When the server wrote last, in milliseconds since 1970.
    heard: Option<i64>,
    /// When the history got to know last that the user is online.
    noted: Option<Instant>,
    /// When the next attempt starts.
    next_attempt: Option<Instant>,
    /// The user disconnected the network until this time, in seconds since 1970. [`UNTIL_CHANGED`] and
    /// [`WITH_ALL`] stand for a decision of the user, and [`UNTIL_UNMETERED`] for a setting.
    offline_until: i64,
}

/// The chat whose members a window shows.
#[derive(Debug)]
struct Watch {
    window: WindowId,
    network: String,
    chat: String,
    has_changed: bool,
}

/// A channel that a window opens as soon as the network lets the user in.
#[derive(Debug)]
struct Wish {
    window: WindowId,
    network: String,
    channel: String,
}

#[derive(Debug)]
pub struct Hub {
    store: Store,
    file: SettingsFile,
    networks: Vec<NetworkState>,
    /// The servers that take only encrypted connections.
    rules: HashMap<String, EncryptionRule>,
    windows: Vec<WindowId>,
    /// The windows that crashed in a row.
    crashes: u32,
    watches: Vec<Watch>,
    wishes: Vec<Wish>,
    next_members: Option<Instant>,
    /// The lines that the history did not take yet.
    late: VecDeque<Late>,
    next_late: Option<Instant>,
    /// When the free space of the disk was measured last.
    measured: Option<Instant>,
    /// What the first window shows.
    reports: Vec<Notice>,
    last_connection: u64,
    notifications: Notifications,
    keywords: Keywords,
    /// The people whom the user ignores, as the windows know them.
    ignored: Vec<Ignored>,
    /// The setting that systemd got last.
    starts_at_login: bool,
    /// Somebody uses the computer.
    is_present: bool,
    effects: VecDeque<Effect>,
    /// Without a place for the lists of channels, each list comes from the server.
    pub lists: Option<ChannelLists>,
    /// The time of the last input.
    now: Moment,
    /// An update replaced the program on the disk.
    pub is_replaced: bool,
    /// The parts of the history that go away step by step.
    deletions: VecDeque<Deletion>,
    /// Whether the connection of the computer is metered, once the system has said it.
    is_metered: Option<bool>,
    /// Whether the networks are offline to save data.
    is_saving: Option<bool>,
}

impl Hub {
    /// Reads the networks, and connects those that connect by themselves.
    pub fn new(store: Store, file: SettingsFile, now: Moment) -> io::Result<Self> {
        let mut hub = Self {
            store,
            networks: Vec::new(),
            rules: HashMap::new(),
            windows: Vec::new(),
            crashes: 0,
            notifications: Notifications::new(file.preferences().notifications.clone()),
            keywords: Keywords::new(&file.preferences().notifications.keywords),
            starts_at_login: file.preferences().connections.start_at_login,
            is_present: true,
            ignored: Vec::new(),
            file,
            watches: Vec::new(),
            wishes: Vec::new(),
            next_members: None,
            late: VecDeque::new(),
            next_late: None,
            measured: None,
            reports: Vec::new(),
            last_connection: 0,
            effects: VecDeque::new(),
            lists: None,
            now,
            is_replaced: false,
            deletions: VecDeque::new(),
            is_metered: None,
            is_saving: None,
        };
        if let Err(error) = hub.load() {
            hub.replace_store(&error);
            hub.networks.clear();
            hub.load().map_err(io::Error::other)?;
        }
        hub.show_ignored();
        hub.measure_room(now);
        for index in 0..hub.networks.len() {
            let network = &hub.networks[index];
            if network.settings.connect && network.offline_until <= now.time.as_second() {
                hub.connect(index, now);
            }
        }
        Ok(hub)
    }

    /// Reads the networks with their chats.
    fn load(&mut self) -> rusqlite::Result<()> {
        match self.store.fail_waiting() {
            Err(error) if !is_damage(&error) => {
                tracing::warn!(%error, "the unsent messages keep their state");
            }
            result => result?,
        }
        self.rules = self.store.encryption_rules(self.now.time.as_second())?.into_iter().collect();
        for settings in self.file.networks().to_vec() {
            let network = self.new_network(settings)?;
            self.networks.push(network);
        }
        self.load_deletions()
    }

    pub fn next_effect(&mut self) -> Option<Effect> {
        self.effects.pop_front().or_else(|| self.notifications.poll().map(Effect::Notification))
    }

    /// Greets a window. A window with another version gets the greeting only, so it can say what is wrong.
    pub fn greet(&mut self, window: WindowId, version: u32) {
        let (program, is_replaced) = (PROGRAM.to_owned(), self.is_replaced);
        let crashes_often = self.crashes_often();
        let hello = Notice::Hello { version: VERSION, program, is_replaced, crashes_often };
        self.answer(window, hello);
        if version != VERSION {
            self.effects.push_back(Effect::CloseWindow { window });
            return;
        }
        self.windows.push(window);
        self.notifications.remove(&Subject::window());
        // A window without networks opens a form, but not after a mistake in the file.
        if let Some(mistake) = self.file.mistake().cloned() {
            self.answer(window, Notice::SettingsFile { mistake: Some(mistake) });
        }
        let preferences = self.file.preferences().clone();
        self.answer(window, Notice::Preferences { preferences });
        let networks = self.networks.iter().map(NetworkState::view).collect();
        self.answer(window, Notice::Networks { networks });
        self.answer(window, Notice::Ignored { people: self.ignored.clone() });
        for network in &self.networks {
            let (network, bytes) = (network.settings.name.clone(), network.client.room());
            self.effects.push_back(Effect::Notice {
                to: Some(window),
                notice: Notice::Room { network, bytes },
            });
        }
        if let Some(saved) = self.saved() {
            self.answer(window, saved);
        }
        for writers in self.all_writers() {
            self.answer(window, writers);
        }
        for report in std::mem::take(&mut self.reports) {
            self.answer(window, report);
        }
    }

    pub const fn store(&self) -> &Store {
        &self.store
    }

    /// Shows a text in the open windows, or in the next one.
    pub fn report(&mut self, report: Notice) {
        if self.windows.is_empty() {
            self.reports.push(report);
        } else {
            self.tell(report);
        }
    }

    /// Whether the background part has greeted this window. Another program can send a request without a greeting.
    pub fn has_window(&self, window: WindowId) -> bool {
        self.windows.contains(&window)
    }

    /// Forgets a window that is gone.
    pub fn window_closed(&mut self, window: WindowId) {
        self.windows.retain(|other| *other != window);
        self.wishes.retain(|wish| wish.window != window);
        self.watches.retain(|watch| watch.window != window);
        for network in &mut self.networks {
            network.asker.take_if(|asker| *asker == window);
        }
    }

    pub fn request(&mut self, window: WindowId, request: Request, now: Moment) {
        self.now = now;
        match request {
            Request::Hello { version } => self.greet(window, version),
            Request::AddNetwork { settings, password } => {
                self.add_network(window, settings, password, now);
            }
            Request::RemoveNetwork { network, deletes_history } => {
                self.remove_network(window, &network, deletes_history, now);
            }
            Request::ChangeNetwork { network, settings, password } => {
                self.change_network(window, &network, settings, password, now);
            }
            Request::Settings { network } => self.show_settings(window, &network),
            Request::LogIn { network, account, password } => {
                self.log_in(window, &network, account, password, now);
            }
            Request::History { network, chat, before, limit } => {
                self.show_history(window, network, chat, before, limit);
            }
            Request::Around { network, chat, line, limit } => {
                self.show_around(window, network, chat, line, limit);
            }
            Request::Newer { network, chat, after, limit } => {
                self.show_newer(window, network, chat, after, limit);
            }
            Request::Members { network, chat } => {
                self.watches.retain(|watch| watch.window != window);
                self.watches.push(Watch { window, network, chat, has_changed: true });
                self.send_members();
            }
            Request::Search { number, query, before, limit } => {
                self.effects.push_back(Effect::Search { window, number, query, before, limit });
            }
            Request::Stored
            | Request::Count { .. }
            | Request::Export { .. }
            | Request::Erase { .. } => self.request_history(window, request),
            Request::Seen { network, chat, line } => self.seen(&network, &chat, line),
            Request::Save { network, chat, line, note } => {
                self.save(network, chat, line, Some(note.trim()));
            }
            Request::Unsave { network, chat, line } => self.save(network, chat, line, None),
            Request::SeeAll { network } => self.see_all(network.as_deref()),
            Request::ChangePreferences { preferences } => {
                self.change_preferences(window, preferences);
            }
            Request::GoOffline => self.go_offline(now),
            Request::GoOnline => self.go_online(now),
            Request::DeleteEverything => {
                self.effects.push_back(Effect::DeleteEverything);
                self.quit(now);
            }
            Request::Quit => self.quit(now),
            Request::Connect { ref network }
            | Request::JoinAnyway { ref network }
            | Request::Disconnect { ref network, .. }
            | Request::Join { ref network, .. }
            | Request::JoinAll { ref network, .. }
            | Request::Close { ref network, .. }
            | Request::Channels { ref network, .. }
            | Request::Person { ref network, .. }
            | Request::AskProgram { ref network, .. }
            | Request::ChangePerson { ref network, .. }
            | Request::AcceptPerson { ref network, .. }
            | Request::DeleteRequest { ref network, .. }
            | Request::Say { ref network, .. }
            | Request::Typing { ref network, .. }
            | Request::StopSending { ref network, .. }
            | Request::SendAgain { ref network, .. }
            | Request::Discard { ref network, .. }
            | Request::Unsee { ref network, .. }
            | Request::Mute { ref network, .. }
            | Request::Arrange { ref network, .. }
            | Request::MoveChat { ref network, .. }
            | Request::Delete { ref network, .. }
            | Request::Talk { ref network, .. } => {
                if let Some(index) = self.find(network) {
                    self.request_in(window, index, request, now);
                }
            }
        }
    }

    /// Handles a request that belongs to one network.
    fn request_in(&mut self, window: WindowId, index: usize, request: Request, now: Moment) {
        let result = match request {
            Request::Connect { .. } => {
                self.connect_by_hand(window, index, now);
                Ok(())
            }
            Request::JoinAnyway { .. } => {
                self.join_anyway(index, now);
                Ok(())
            }
            Request::Disconnect { until, .. } => {
                self.disconnect_by_hand(index, until, None, now);
                Ok(())
            }
            Request::Join { channel, password, .. } => {
                self.join(window, index, &channel, password, now)
            }
            Request::JoinAll { channels, .. } => {
                self.join_all(window, index, channels, now);
                Ok(())
            }
            Request::Close { chat, .. } => self.close_chat(index, &chat, now),
            Request::Say { chat, text, is_plain, .. } => {
                self.say(window, index, &chat, &text, is_plain, now);
                Ok(())
            }
            Request::Channels { is_new, .. } => {
                self.show_channels(window, index, is_new, now);
                Ok(())
            }
            Request::Person { nick, .. } => {
                self.show_person(window, index, &nick, now);
                Ok(())
            }
            Request::AskProgram { nick, .. } => {
                self.networks[index].client.ask_program(&nick, now);
                self.take(index, now);
                Ok(())
            }
            Request::ChangePerson { nick, account, change, .. } => {
                self.change_person(index, &nick, account.as_deref(), change, now);
                Ok(())
            }
            Request::AcceptPerson { chat, .. } => self.accept_person(index, &chat),
            Request::DeleteRequest { chat, .. } => self.delete_request(index, &chat),
            Request::Typing { chat, is_active, .. } => {
                self.set_typing(index, &chat, is_active, now);
                Ok(())
            }
            Request::StopSending { chat, .. } => {
                self.stop_sending(index, &chat);
                Ok(())
            }
            Request::SendAgain { chat, line, .. } => {
                self.send_again(window, index, &chat, line, now);
                Ok(())
            }
            Request::Discard { chat, line, .. } => {
                self.discard(index, &chat, line);
                Ok(())
            }
            Request::Unsee { chat, line, .. } => {
                self.unsee(index, &chat, line);
                Ok(())
            }
            Request::Mute { chat, mute, .. } => {
                self.mute(index, &chat, mute);
                Ok(())
            }
            Request::Arrange { chat, section, .. } => self.arrange(index, &chat, section),
            Request::MoveChat { chat, before, .. } => {
                self.move_chat(index, &chat, before.as_deref());
                Ok(())
            }
            Request::Delete { chat, line, .. } => {
                self.delete_message(index, &chat, line);
                Ok(())
            }
            Request::Talk { nick, .. } => self.talk(window, index, &nick),
            _ => Ok(()),
        };
        if let Err(text) = result {
            let network = self.networks[index].settings.name.clone();
            self.problem(Some(window), Some(&network), None, text);
        }
        // The request can have opened or closed a private chat.
        if self.watch_people(index, now) {
            self.take(index, now);
        }
    }

    fn show_history(
        &mut self,
        window: WindowId,
        network: String,
        chat: String,
        before: Option<Position>,
        limit: u32,
    ) {
        let Some(id) = self.find(&network).and_then(|index| self.chat_id(index, &chat)) else {
            return;
        };
        // The user has moved on. The page of the network is only the place to wait.
        if before.is_none() && !chat.is_empty() {
            self.wishes.retain(|wish| wish.window != window);
        }
        let limit = limit.min(1000);
        match self.store.lines(id, before, limit) {
            Ok(lines) => {
                let has_more = lines.len() == limit as usize;
                self.answer(window, Notice::History { network, chat, lines, has_more });
            }
            Err(error) => self.store_failed(&error),
        }
    }

    /// Shows a line with half of the other lines before it. A closed chat opens again for it.
    fn show_around(
        &mut self,
        window: WindowId,
        network: String,
        chat: String,
        line: i64,
        limit: u32,
    ) {
        let Some(index) = self.find(&network) else {
            let text = format!("{network} is no longer in Halfop, so its chats cannot open");
            self.problem(Some(window), None, None, text);
            return;
        };
        let half = limit.clamp(2, 1000) / 2;
        let lines = self.open_chat(index, &chat).and_then(|place| {
            let id = self.networks[index].chats[place].id;
            let Some(found) = self.store.line(id, line)? else {
                return Ok((Vec::new(), false, false));
            };
            let mut lines = self.store.lines(id, Some(found.position()), half)?;
            let has_older = lines.len() == half as usize;
            let newer = self.store.lines_after(id, found.position(), half)?;
            let has_newer = newer.len() == half as usize;
            lines.push(found);
            lines.extend(newer);
            Ok((lines, has_older, has_newer))
        });
        match lines {
            Ok((lines, has_older, has_newer)) => {
                let notice = Notice::Around { network, chat, line, lines, has_older, has_newer };
                self.answer(window, notice);
            }
            Err(error) => self.store_failed(&error),
        }
    }

    fn show_newer(
        &mut self,
        window: WindowId,
        network: String,
        chat: String,
        after: Position,
        limit: u32,
    ) {
        let Some(id) = self.find(&network).and_then(|index| self.chat_id(index, &chat)) else {
            return;
        };
        let limit = limit.min(1000);
        match self.store.lines_after(id, after, limit) {
            Ok(lines) => {
                let has_newer = lines.len() == limit as usize;
                self.answer(window, Notice::Newer { network, chat, lines, has_newer });
            }
            Err(error) => self.store_failed(&error),
        }
    }

    fn quit(&mut self, now: Moment) {
        for network in &mut self.networks {
            if network.client.is_online() {
                network.client.quit(self.file.preferences().privacy.quit_text.as_deref());
            }
        }
        for index in 0..self.networks.len() {
            self.take(index, now);
            self.renew_rule(index, now);
            self.goes_offline(index, now.time.as_millisecond());
        }
        // The messages are worth more than the last room on the disk.
        self.write_held();
        self.effects.push_back(Effect::Exit);
    }

    pub fn tick(&mut self, now: Moment) {
        self.now = now;
        for index in 0..self.networks.len() {
            let network = &mut self.networks[index];
            if network.next_attempt.is_some_and(|next| next <= now.at) {
                self.connect(index, now);
            } else if network.connection.is_some() {
                network.client.tick(now);
                self.take(index, now);
            }
            self.fail_late(index, now);
            self.remove_writers(index, |_, writer| writer.end <= now.at);
        }
        self.end_pauses(now);
        self.end_mutes(now);
        self.save_late(now);
        self.measure_again(now);
        self.delete_more();
        if self.next_members.is_some_and(|next| next <= now.at) {
            self.next_members = None;
            self.send_members();
        }
        self.notifications.tick(now.at);
    }

    /// When the hub needs the next [`Hub::tick`].
    pub fn next_tick(&self) -> Option<Instant> {
        let networks = self.networks.iter().flat_map(|network| {
            let client = network.connection.and_then(|_| network.client.next_tick());
            let message = network.outgoing.iter().filter_map(Outgoing::end).min();
            let writer = network.writers.iter().map(|writer| writer.end).min();
            [network.next_attempt, client, message, writer, self.next_return(network)]
        });
        let others = [
            self.next_members,
            self.next_unmute(),
            self.next_late,
            self.next_measurement(),
            self.deletions.front().map(|_| self.now.at),
            self.notifications.next_tick(),
        ];
        networks.chain(others).flatten().min()
    }

    /// Takes all output of a client.
    fn take(&mut self, index: usize, now: Moment) {
        self.take_output(index, now);
        // An event can open or close a private chat.
        while self.watch_people(index, now) {
            self.take_output(index, now);
        }
        self.show_room(index);
    }

    fn take_output(&mut self, index: usize, now: Moment) {
        while let Some(output) = self.networks[index].client.poll() {
            match output {
                Output::Send(bytes) => {
                    if let Some(connection) = self.networks[index].connection {
                        self.effects.push_back(Effect::Send { connection, bytes });
                    }
                }
                Output::Close => {
                    if let Some(connection) = self.networks[index].connection {
                        self.effects.push_back(Effect::Close { connection });
                        self.disconnected(connection, "The server does not answer".to_owned(), now);
                    }
                }
                Output::Event(event) => self.event(index, event, now),
            }
        }
    }

    fn event(&mut self, index: usize, event: Event, now: Moment) {
        match event {
            Event::Online { .. } => {
                let network = &mut self.networks[index];
                network.state = State::Online;
                network.online = Some(now);
                network.asker = None;
                self.notifications.remove(&Subject::network(&network.settings.name));
                tracing::info!("{}: online", network.settings.name);
                self.show_network(index);
                self.send_waiting(index, now);
            }
            Event::Nick { .. } => self.show_network(index),
            // The user chose the name of the network.
            Event::Network { .. } => {}
            Event::CaseMapping => self.fold_again(index, now),
            Event::Joined { channel } => self.joined(index, &channel, now),
            Event::Left { channel } => self.left(index, &channel, now),
            Event::Forwarded { from, to } => self.forwarded(index, &from, &to),
            Event::Topic { channel, topic } => {
                self.change_chat(index, &channel, |chat| chat.topic = topic);
            }
            Event::Members { channel } => self.members_changed(index, &channel, now),
            Event::Renamed { from, to } => {
                let network = &mut self.networks[index];
                let (name, support) = (&network.settings.name, network.client.support());
                let renamed = network.people.renamed(&self.store, name, support, (&from, &to));
                self.check(renamed);
            }
            Event::Presence { nick, is_online } => self.set_presence(index, &nick, is_online),
            Event::Gone { nick } => {
                let network = &mut self.networks[index];
                let (name, support) = (&network.settings.name, network.client.support());
                let gone = network.people.gone(&self.store, name, support, &nick);
                self.check(gone);
                self.set_presence(index, &nick, false);
            }
            Event::Typing { chat, nick, typing } => self.typing(index, &chat, &nick, typing, now),
            Event::Line { chat, line } if self.is_late_copy(index, &chat, &line) => {}
            Event::Line { chat, line } if self.is_return(index, &chat, &line) => {}
            Event::Line { chat, line } if line.is_service => {
                self.service_line(index, &chat, line, now);
            }
            Event::Line { chat, line } => {
                self.notice_presence(index, &line);
                let kind = kind(&line.kind);
                if kind.is_text() && !line.is_old {
                    self.has_written(index, &chat, &line.nick);
                }
                self.line(index, &chat, line, kind, now);
            }
            Event::Deleted { chat, id, by } => self.deleted_for_all(index, &chat, &id, &by),
            Event::Sent { ticket, id } => self.sent(index, ticket, id.as_deref()),
            Event::NotSent { ticket, failure } => self.not_sent(index, ticket, failure, now),
            Event::Server { text } => {
                self.line(index, "", server_line(text, now), Kind::Server, now);
            }
            Event::Answer { text } => self.answered(index, text, now),
            Event::Listed { channels } => self.channels_listed(index, channels),
            Event::ListEnd { end } => self.list_ended(index, end, now),
            Event::Person(person) => self.person_found(index, person),
            Event::Program { nick, text } => self.program_found(index, &nick, &text),
            Event::MustEncrypt { port } => self.must_encrypt(index, port, now),
            Event::OnlyEncrypted { seconds } => self.only_encrypted(index, seconds, now),
            Event::Refused { code, chat, text } => self.refused(index, code, &chat, text, now),
            Event::LoggedIn => {
                let name = &self.networks[index].settings.name;
                tracing::info!("{name}: logged in");
                self.notifications.remove(&Subject::network(name));
                self.show_network(index);
            }
            Event::LoginUnanswered => {
                let name = &self.networks[index].settings.name;
                tracing::warn!("{name}: no answer to the login, so the channels wait");
                self.notifications.unanswered(name, now.at);
                self.show_network(index);
            }
            Event::LoginRefused { code, text } => {
                let name = &self.networks[index].settings.name;
                let code = code.map_or_else(|| "no login".to_owned(), |code| code.to_string());
                tracing::warn!("{name}: the server refused the login with {code}");
                self.refuse(index, Cause::Login, text, now);
            }
            Event::NickRefused { nick, text } => {
                let reason = format!("You cannot have the nick {nick}: {text}");
                self.refuse(index, Cause::Nick, reason, now);
            }
            Event::Banned { text } => self.refuse(index, Cause::Ban, text, now),
        }
    }

    fn show_network(&mut self, index: usize) {
        let network = self.networks[index].view();
        self.tell(Notice::Network { network });
        self.show_ignored();
        // The network can have another name now.
        self.networks[index].room = 0;
        self.show_room(index);
    }

    /// Tells the windows how long a message can be, if that is new.
    fn show_room(&mut self, index: usize) {
        let network = &mut self.networks[index];
        let bytes = network.client.room();
        if std::mem::replace(&mut network.room, bytes) != bytes {
            let network = network.settings.name.clone();
            self.tell(Notice::Room { network, bytes });
        }
    }

    fn tell(&mut self, notice: Notice) {
        self.effects.push_back(Effect::Notice { to: None, notice });
    }

    fn answer(&mut self, window: WindowId, notice: Notice) {
        self.effects.push_back(Effect::Notice { to: Some(window), notice });
    }

    /// Reports a problem to the window that asked, or to all of them.
    pub fn problem(
        &mut self,
        window: Option<WindowId>,
        network: Option<&str>,
        chat: Option<&str>,
        text: String,
    ) {
        let (network, chat) = (network.map(str::to_owned), chat.map(str::to_owned));
        self.effects.push_back(Effect::Notice {
            to: window,
            notice: Notice::Problem { network, chat, text },
        });
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.networks.iter().position(|network| network.settings.name == name)
    }

    fn find_connection(&self, connection: ConnectionId) -> Option<usize> {
        self.networks.iter().position(|network| network.connection == Some(connection))
    }
}

impl NetworkState {
    /// When the network returns by itself, in seconds since 1970.
    fn end_of_pause(&self) -> Option<i64> {
        let is_paused =
            self.state == State::Offline && (1..UNTIL_UNMETERED).contains(&self.offline_until);
        is_paused.then_some(self.offline_until)
    }

    fn view(&self) -> Network {
        Network {
            name: self.settings.name.clone(),
            nick: self.client.nick().to_owned(),
            account: self.settings.account.clone(),
            state: self.state.clone(),
            offline_until: self.end_of_pause(),
            saves_data: self.state == State::Offline && self.offline_until == UNTIL_UNMETERED,
            misses_login: self.client.misses_login(),
            host: self.settings.host.clone(),
            chats: self.chats.iter().map(|chat| chat.chat.clone()).collect(),
        }
    }
}

/// Whether a network takes logins only through `NickServ`. Elsewhere, a stranger could have that nick,
/// so a password never goes there by itself.
fn has_nickserv(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host.strip_suffix("oftc.net").is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

fn client_settings(settings: &NetworkSettings, login: Option<Login>) -> Settings {
    Settings {
        nick: settings.nick.clone(),
        second_nick: settings.second_nick.clone(),
        real_name: settings.real_name.clone(),
        login,
        uses_nickserv: has_nickserv(&settings.host),
        channels: settings.channels.clone(),
        version: Some(PROGRAM.to_owned()),
    }
}

/// A line that nobody wrote.
const fn server_line(text: String, now: Moment) -> halfop_irc::Line {
    halfop_irc::Line {
        time: now.time,
        id: None,
        nick: String::new(),
        account: None,
        address: None,
        kind: halfop_irc::Kind::Notice,
        text,
        is_own: false,
        is_old: false,
        is_service: false,
    }
}

fn kind(kind: &halfop_irc::Kind) -> Kind {
    match kind {
        halfop_irc::Kind::Message => Kind::Message,
        halfop_irc::Kind::Action => Kind::Action,
        halfop_irc::Kind::Notice => Kind::Notice,
        halfop_irc::Kind::Join => Kind::Join,
        halfop_irc::Kind::Leave => Kind::Leave,
        halfop_irc::Kind::Quit => Kind::Quit,
        halfop_irc::Kind::Nick => Kind::Nick,
        halfop_irc::Kind::Kick { who } => Kind::Kick { who: who.clone() },
        halfop_irc::Kind::Mode => Kind::Mode,
        halfop_irc::Kind::Topic => Kind::Topic,
        halfop_irc::Kind::File => Kind::File,
    }
}
