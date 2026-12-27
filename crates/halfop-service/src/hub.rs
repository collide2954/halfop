//! Decides what happens to the networks, the chats and the windows.
//!
//! The hub does not open connections itself. It returns each [`Effect`] for the runtime, so a test plays
//! the network, the keyring and the clock.

use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};

use halfop_irc::{Client, Event, Login, Moment, Output, Settings, is_service};
use halfop_link::{
    Chat, Kind, Member, Network, NetworkSettings, Notice, Password, Request, State, VERSION,
};

use crate::command::{self, Command};
use crate::mention::mentions;
use crate::notifications::{Change, Click, MUTE_TIME, Notifications, Subject, notifies};
use crate::settings::SettingsFile;
use crate::store::{ChatId, NewLine, Store};

/// The name of the program with its version.
pub const PROGRAM: &str = concat!("Halfop ", env!("CARGO_PKG_VERSION"));

/// The pause before the first new attempt. Each further one doubles it, up to the longest.
const FIRST_PAUSE: Duration = Duration::from_secs(2);
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
/// A connection that lasted this long was good, so the pauses start again.
const GOOD: Duration = Duration::from_secs(60);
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
    StorePassword {
        network: String,
        password: Password,
    },
    DeletePassword {
        network: String,
    },
    /// Starts the background part at each login, or no longer.
    StartAtLogin {
        is_on: bool,
    },
    Notification(Change),
    /// Opens the window at a chat, and there at a line.
    OpenWindow {
        subject: Subject,
        line: Option<i64>,
        token: Option<String>,
    },
    /// Ends the background part once the connections are closed.
    Exit,
}

#[derive(Debug)]
struct ChatState {
    id: ChatId,
    /// The form of the name that is equal for all its spellings.
    folded: String,
    chat: Chat,
    /// The newest line since the start of the background part.
    last_line: i64,
    /// Seconds since 1970.
    muted_until: i64,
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
    chats: Vec<ChatState>,
    talk: Option<Talk>,
    /// The window that asked for this attempt. It shows a refusal itself.
    asker: Option<WindowId>,
    /// The attempts since the last good connection.
    attempts: u32,
    /// When the network came online.
    online: Option<Moment>,
    /// When the next attempt starts.
    next_attempt: Option<Instant>,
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
    watches: Vec<Watch>,
    wishes: Vec<Wish>,
    next_members: Option<Instant>,
    last_connection: u64,
    notifications: Notifications,
    effects: VecDeque<Effect>,
    /// An update replaced the program on the disk.
    pub is_replaced: bool,
}

impl Hub {
    /// Reads the networks, and connects those that connect by themselves.
    pub fn new(store: Store, file: SettingsFile, now: Moment) -> io::Result<Self> {
        let mut hub = Self {
            store,
            networks: Vec::new(),
            notifications: Notifications::new(file.notifications().clone()),
            file,
            watches: Vec::new(),
            wishes: Vec::new(),
            next_members: None,
            last_connection: 0,
            effects: VecDeque::new(),
            is_replaced: false,
        };
        for settings in hub.file.networks().to_vec() {
            let network = hub.new_network(settings)?;
            hub.networks.push(network);
        }
        for index in 0..hub.networks.len() {
            if hub.networks[index].settings.connect {
                hub.connect(index, now);
            }
        }
        Ok(hub)
    }

    pub fn next_effect(&mut self) -> Option<Effect> {
        self.effects.pop_front().or_else(|| self.notifications.poll().map(Effect::Notification))
    }

    fn new_network(&self, settings: NetworkSettings) -> io::Result<NetworkState> {
        let client = Client::new(client_settings(&settings, None));
        let mut chats = Vec::new();
        let mut stored =
            vec![self.store.open_chat(&settings.name, "", "", false).map_err(io::Error::other)?];
        let others = self.store.open_chats(&settings.name).map_err(io::Error::other)?;
        stored.extend(others.into_iter().filter(|chat| !chat.name.is_empty()));
        for chat in stored {
            let (unread, mentions) = self.store.unread(chat.id).map_err(io::Error::other)?;
            chats.push(ChatState {
                id: chat.id,
                folded: client.support().fold(&chat.name),
                chat: Chat {
                    is_joined: !chat.is_channel,
                    name: chat.name,
                    is_channel: chat.is_channel,
                    topic: String::new(),
                    unread,
                    mentions,
                    seen: chat.seen,
                },
                last_line: 0,
                muted_until: chat.muted_until,
            });
        }
        Ok(NetworkState {
            settings,
            client,
            state: State::Offline,
            connection: None,
            chats,
            talk: None,
            asker: None,
            attempts: 0,
            online: None,
            next_attempt: None,
        })
    }

    /// Greets a window. A window with another version gets the greeting only, so it can say what is wrong.
    pub fn greet(&mut self, window: WindowId, version: u32) {
        let (program, is_replaced) = (PROGRAM.to_owned(), self.is_replaced);
        let hello = Notice::Hello { version: VERSION, program, is_replaced };
        self.effects.push_back(Effect::Notice { to: Some(window), notice: hello });
        if version == VERSION {
            let networks = self.networks.iter().map(NetworkState::view).collect();
            self.answer(window, Notice::Networks { networks });
        } else {
            self.effects.push_back(Effect::CloseWindow { window });
        }
    }

    /// Forgets a window that is gone.
    pub fn window_closed(&mut self, window: WindowId) {
        self.wishes.retain(|wish| wish.window != window);
        self.watches.retain(|watch| watch.window != window);
        for network in &mut self.networks {
            network.asker.take_if(|asker| *asker == window);
        }
    }

    pub fn request(&mut self, window: WindowId, request: Request, now: Moment) {
        match request {
            Request::Hello { version } => self.greet(window, version),
            Request::AddNetwork { settings, password } => {
                self.add_network(window, settings, password, now);
            }
            Request::RemoveNetwork { network } => self.remove_network(window, &network, now),
            Request::Connect { network } => {
                if let Some(index) = self.find(&network)
                    && self.networks[index].connection.is_none()
                {
                    self.networks[index].attempts = 0;
                    self.networks[index].asker = Some(window);
                    self.connect(index, now);
                }
            }
            Request::LogIn { network, account, password } => {
                self.log_in(window, &network, account, password, now);
            }
            Request::Disconnect { network } => {
                if let Some(index) = self.find(&network) {
                    self.disconnect(index, now);
                }
            }
            Request::Join { network, channel } => {
                if let Some(index) = self.find(&network) {
                    self.join(window, index, &channel, now);
                }
            }
            Request::Close { network, chat } => {
                if let Some(index) = self.find(&network) {
                    self.close_chat(index, &chat, now);
                }
            }
            Request::Say { network, chat, text } => {
                if let Some(index) = self.find(&network) {
                    self.say(window, index, &chat, &text, now);
                }
            }
            Request::History { network, chat, before, limit } => {
                let Some(id) = self.find(&network).and_then(|index| self.chat_id(index, &chat))
                else {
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
            Request::Members { network, chat } => {
                self.watches.retain(|watch| watch.window != window);
                self.watches.push(Watch { window, network, chat, has_changed: true });
                self.send_members();
            }
            Request::Seen { network, chat, line } => self.seen(&network, &chat, line),
            Request::Quit => {
                for network in &mut self.networks {
                    if network.client.is_online() {
                        network.client.quit(None);
                    }
                }
                for index in 0..self.networks.len() {
                    self.take(index, now);
                }
                self.effects.push_back(Effect::Exit);
            }
        }
    }

    fn add_network(
        &mut self,
        window: WindowId,
        mut settings: NetworkSettings,
        password: Option<Password>,
        now: Moment,
    ) {
        settings.name = String::from(settings.name.trim());
        let problem = if settings.name.is_empty() || settings.host.trim().is_empty() {
            Some("A network needs a name and a server")
        } else if !is_nick(&settings.nick) {
            Some("This nick has a character that IRC does not allow")
        } else if self.find(&settings.name).is_some() {
            Some("Another network has this name")
        } else {
            None
        };
        if let Some(text) = problem {
            self.problem(Some(window), Some(&settings.name), None, text.to_owned());
            return;
        }
        let network = self.new_network(settings.clone());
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
        if self.networks.len() == 1 {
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

    /// Opens a channel in this window once the user is in it.
    fn wish(&mut self, window: WindowId, network: String, channel: String) {
        self.wishes.retain(|wish| wish.window != window);
        self.wishes.push(Wish { window, network, channel });
    }

    /// Takes the wishes for a channel, and returns their windows.
    fn take_wishes(&mut self, index: usize, channel: &str) -> Vec<WindowId> {
        let network = &self.networks[index];
        let support = network.client.support();
        let name = &network.settings.name;
        self.wishes
            .extract_if(.., |wish| wish.network == *name && support.is_same(&wish.channel, channel))
            .map(|wish| wish.window)
            .collect()
    }

    /// Keeps the new login, and connects with it.
    fn log_in(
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

    fn remove_network(&mut self, window: WindowId, name: &str, now: Moment) {
        let Some(index) = self.find(name) else { return };
        if let Err(error) = self.file.remove_network(name) {
            self.problem(Some(window), Some(name), None, error.to_string());
            return;
        }
        self.disconnect(index, now);
        self.networks.remove(index);
        self.notifications.remove_network(name);
        self.effects.push_back(Effect::DeletePassword { network: name.to_owned() });
        self.tell(Notice::NetworkRemoved { network: name.to_owned() });
        if self.networks.is_empty() {
            self.effects.push_back(Effect::StartAtLogin { is_on: false });
        }
    }

    fn connect(&mut self, index: usize, now: Moment) {
        self.last_connection += 1;
        let connection = ConnectionId(self.last_connection);
        let network = &mut self.networks[index];
        network.connection = Some(connection);
        network.next_attempt = None;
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
        let network = &mut self.networks[index];
        let mut settings = client_settings(&network.settings, login);
        // The channels of the last connection count, not those of the start.
        settings.channels = network.client.wanted().to_vec();
        network.client = Client::new(settings);
        let NetworkSettings { name, host, port, tls, .. } = network.settings.clone();
        let way = if tls { "with TLS" } else { "without encryption" };
        tracing::info!("{name}: connecting to {host} on port {port} {way}");
        self.effects.push_back(Effect::Open { connection, host, port, tls });
    }

    /// The answer to [`Effect::LoadPassword`].
    pub fn password(
        &mut self,
        connection: ConnectionId,
        answer: Result<Option<Password>, String>,
        now: Moment,
    ) {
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
                self.refuse(index, reason, now);
            }
            Err(error) => {
                let name = &self.networks[index].settings.name;
                tracing::warn!("{name}: the keyring cannot be read: {error}");
                self.refuse(index, format!("The keyring cannot be read: {error}"), now);
            }
        }
    }

    pub fn connected(&mut self, connection: ConnectionId, now: Moment) {
        if let Some(index) = self.find_connection(connection) {
            self.networks[index].client.open(now);
            self.take(index, now);
        }
    }

    pub fn received(&mut self, connection: ConnectionId, bytes: &[u8], now: Moment) {
        if let Some(index) = self.find_connection(connection) {
            self.networks[index].client.receive(bytes, now);
            self.take(index, now);
        }
    }

    /// A connection ended, or never began.
    pub fn disconnected(&mut self, connection: ConnectionId, reason: String, now: Moment) {
        let Some(index) = self.find_connection(connection) else { return };
        let network = &mut self.networks[index];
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

    /// The computer woke up, or its network came back. Waiting networks connect at once.
    pub fn wake(&mut self, now: Moment) {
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
    }

    fn disconnect(&mut self, index: usize, now: Moment) {
        let network = &mut self.networks[index];
        network.next_attempt = None;
        network.online = None;
        network.state = State::Offline;
        self.notifications.remove(&Subject::network(&network.settings.name));
        if let Some(connection) = network.connection.take() {
            tracing::info!("{}: disconnected", network.settings.name);
            if network.client.is_online() {
                network.client.quit(None);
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
    fn refuse(&mut self, index: usize, reason: String, now: Moment) {
        self.disconnect(index, now);
        let network = &mut self.networks[index];
        let name = &network.settings.name;
        tracing::warn!("{name}: waiting for the user");
        if network.asker.is_none() {
            self.notifications.login_refused(name, &reason, now.at);
        }
        network.state = State::Refused { reason };
        self.show_network(index);
    }

    pub fn tick(&mut self, now: Moment) {
        for index in 0..self.networks.len() {
            let network = &mut self.networks[index];
            if network.next_attempt.is_some_and(|next| next <= now.at) {
                self.connect(index, now);
            } else if network.connection.is_some() {
                network.client.tick(now);
                self.take(index, now);
            }
        }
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
            [network.next_attempt, client]
        });
        networks.chain([self.next_members, self.notifications.next_tick()]).flatten().min()
    }

    fn join(&mut self, window: WindowId, index: usize, channel: &str, now: Moment) {
        let network = &mut self.networks[index];
        let channel = channel.trim();
        let name = if network.client.support().is_channel(channel) {
            channel.to_owned()
        } else {
            format!("#{channel}")
        };
        if channel.is_empty() || name.contains([' ', ',', '\u{7}']) {
            let network = network.settings.name.clone();
            let text = "The name of a channel cannot contain a space or a comma".to_owned();
            self.problem(Some(window), Some(&network), None, text);
            return;
        }
        let folded = network.client.support().fold(&name);
        let joined = network.chats.iter().find(|chat| chat.folded == folded && chat.chat.is_joined);
        let network_name = network.settings.name.clone();
        if let Some(chat) = joined {
            let chat = chat.chat.name.clone();
            self.answer(window, Notice::Open { network: network_name, chat });
            return;
        }
        network.client.join(&name, now);
        self.wish(window, network_name, name);
        self.save_channels(index);
        self.take(index, now);
    }

    fn close_chat(&mut self, index: usize, name: &str, now: Moment) {
        let network = &mut self.networks[index];
        let folded = network.client.support().fold(name);
        // The page of the network stays.
        let Some(place) =
            network.chats.iter().position(|chat| chat.folded == folded && !folded.is_empty())
        else {
            return;
        };
        let chat = network.chats.remove(place);
        network.client.leave(&chat.chat.name, now);
        let (network, chat_name) = (network.settings.name.clone(), chat.chat.name);
        self.notifications.remove(&Subject { network: network.clone(), chat: chat_name.clone() });
        let notice = Notice::ChatClosed { network, chat: chat_name };
        if let Err(error) = self.store.close_chat(chat.id) {
            self.store_failed(&error);
        }
        self.tell(notice);
        self.save_channels(index);
        self.take(index, now);
    }

    fn say(&mut self, window: WindowId, index: usize, chat: &str, text: &str, now: Moment) {
        let network = &mut self.networks[index];
        let name = network.settings.name.clone();
        let command = match command::parse(text) {
            Ok(command) => command,
            Err(wrong) => {
                self.problem(Some(window), Some(&name), Some(chat), wrong.text());
                return;
            }
        };
        match command {
            Command::Join(channel) => return self.join(window, index, channel, now),
            Command::Close(other) => return self.close_chat(index, other.unwrap_or(chat), now),
            _ => {}
        }
        if !network.client.is_online() {
            let text = "Not sent, because the network is not connected".to_owned();
            self.problem(Some(window), Some(&name), Some(chat), text);
            return;
        }
        let client = &mut network.client;
        let is_channel = client.support().is_channel(chat);
        let problem = match command {
            Command::Say(_) | Command::Act(_) if chat.is_empty() => {
                Some("Only commands work on the page of a network")
            }
            Command::Say(_) | Command::Act(_) if is_channel && client.channel(chat).is_none() => {
                Some("Not sent, because you are not in this channel")
            }
            Command::Topic(_) if !is_channel => Some("Only a channel has a topic"),
            Command::Nick(nick) if !is_nick(nick) => {
                Some("This nick has a character that IRC does not allow")
            }
            _ => None,
        };
        if let Some(text) = problem {
            self.problem(Some(window), Some(&name), Some(chat), text.to_owned());
            return;
        }
        let to = match command {
            Command::Message { to, .. } => to,
            _ => chat,
        };
        if is_service(to) {
            let service = client.support().fold(to);
            network.talk = Some(Talk { service, chat: chat.to_owned(), start: now.at });
        }
        match command {
            Command::Say(text) => client.say(chat, text, now),
            Command::Act(text) => client.act(chat, text, now),
            Command::Nick(nick) => client.change_nick(nick, now),
            Command::Topic(topic) => client.change_topic(chat, topic, now),
            Command::Message { to, text } => client.say(to, text, now),
            Command::Join(_) | Command::Close(_) => {}
        }
        self.take(index, now);
    }

    fn seen(&mut self, name: &str, chat: &str, line: i64) {
        let Some((index, place)) = self.find_chat(name, chat) else { return };
        let chat = &mut self.networks[index].chats[place];
        if line <= chat.chat.seen {
            return;
        }
        let stored = self.store.set_seen(chat.id, line).and_then(|()| self.store.unread(chat.id));
        match stored {
            Ok((unread, mentions)) => {
                chat.chat.seen = line;
                chat.chat.unread = unread;
                chat.chat.mentions = mentions;
                let chat = chat.chat.clone();
                let subject = Subject { network: name.to_owned(), chat: chat.name.clone() };
                self.notifications.seen(&subject, line, for_user(&chat));
                self.tell(Notice::Chat { network: subject.network, chat });
            }
            Err(error) => self.store_failed(&error),
        }
    }

    /// The user clicked on a notification or on one of its buttons.
    pub fn clicked(&mut self, subject: Subject, click: Click, now: Moment) {
        let line = self.notifications.line(&subject);
        if let Click::Open { token } = click {
            self.effects.push_back(Effect::OpenWindow { subject, line, token });
            return;
        }
        let Some((index, place)) = self.find_chat(&subject.network, &subject.chat) else { return };
        let chat = &mut self.networks[index].chats[place];
        if click == Click::MarkAsRead {
            // A newer message that is not in the notification yet stays unread.
            let line = line.filter(|_| self.notifications.is_waiting(&subject));
            let line = line.unwrap_or(chat.last_line);
            self.seen(&subject.network, &subject.chat, line);
        } else {
            chat.muted_until = now.time.as_second() + MUTE_TIME;
            self.notifications.remove(&subject);
            if let Err(error) = self.store.mute(chat.id, chat.muted_until) {
                self.store_failed(&error);
            }
        }
    }

    /// Takes all output of a client.
    fn take(&mut self, index: usize, now: Moment) {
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
            }
            Event::Nick { .. } => self.show_network(index),
            // The user chose the name of the network.
            Event::Network { .. } => self.fold_again(index),
            Event::Joined { channel } => {
                self.change_chat(index, &channel, |chat| {
                    chat.is_joined = true;
                    chat.topic.clear();
                });
                // The chat can have another spelling from before.
                if let Some(place) = self.open_chat(index, &channel) {
                    let state = &self.networks[index];
                    let network = state.settings.name.clone();
                    let chat = state.chats[place].chat.name.clone();
                    for window in self.take_wishes(index, &channel) {
                        let (network, chat) = (network.clone(), chat.clone());
                        self.answer(window, Notice::Open { network, chat });
                    }
                }
                self.save_channels(index);
            }
            Event::Left { channel } => {
                let network = &self.networks[index];
                let folded = network.client.support().fold(&channel);
                // A chat that the user closed does not return.
                if network.chats.iter().any(|chat| chat.folded == folded) {
                    self.change_chat(index, &channel, |chat| chat.is_joined = false);
                }
                self.members_changed(index, &channel, now);
            }
            Event::Forwarded { from, to } => {
                let network = self.networks[index].settings.name.clone();
                for window in self.take_wishes(index, &from) {
                    let text = format!("{from} leads to {to} on this network");
                    self.problem(Some(window), Some(&network), None, text);
                    self.wish(window, network.clone(), to.clone());
                }
            }
            Event::Topic { channel, topic } => {
                self.change_chat(index, &channel, |chat| chat.topic = topic);
            }
            Event::Members { channel } => self.members_changed(index, &channel, now),
            Event::Line { chat, line } if line.is_service => {
                self.service_line(index, &chat, line, now);
            }
            Event::Line { chat, line } => self.line(index, &chat, &line, kind(&line.kind), now),
            Event::Server { text } => {
                let line = NewLine {
                    time: now.time.as_millisecond(),
                    nick: "",
                    account: None,
                    kind: Kind::Server,
                    text: &text,
                    is_own: false,
                    is_mention: false,
                    message: None,
                };
                self.add_line(index, "", &line, false, now);
            }
            // The texts of the server can have a nick, so the journal gets only the number.
            Event::Refused { code, chat, text } => {
                let name = self.networks[index].settings.name.clone();
                tracing::info!("{name}: the server refused an action with {code}");
                self.take_wishes(index, &chat);
                self.problem(None, Some(&name), Some(&chat), text);
                self.save_channels(index);
            }
            Event::LoginRefused { code, text } => {
                let name = &self.networks[index].settings.name;
                let code = code.map_or_else(|| "no login".to_owned(), |code| code.to_string());
                tracing::warn!("{name}: the server refused the login with {code}");
                self.refuse(index, text, now);
            }
        }
    }

    /// Puts a line of a service where it belongs. A service never gets a chat of its own.
    fn service_line(&mut self, index: usize, chat: &str, mut line: halfop_irc::Line, now: Moment) {
        let network = &self.networks[index];
        let support = network.client.support();
        if support.is_channel(chat) {
            // The whole channel sees it.
            let is_notice = line.kind == halfop_irc::Kind::Notice;
            let kind = if is_notice { Kind::Service } else { kind(&line.kind) };
            self.line(index, chat, &line, kind, now);
            return;
        }
        // A greeting names its channel: "[#rust] Welcome".
        let greeting = line.text.strip_prefix('[').and_then(|text| text.split_once("] "));
        let greeting = greeting.filter(|(channel, _)| {
            support.is_channel(channel) && self.chat_id(index, channel).is_some()
        });
        let greeting = greeting.map(|(channel, text)| (channel.to_owned(), text.to_owned()));
        let place = if let Some((channel, text)) = greeting {
            line.text = text;
            channel
        } else {
            let service = support.fold(chat);
            let talk = network.talk.as_ref().filter(|talk| {
                talk.service == service && now.at.duration_since(talk.start) < ANSWER_TIME
            });
            let place = talk.map(|talk| talk.chat.clone());
            place.filter(|place| self.chat_id(index, place).is_some()).unwrap_or_default()
        };
        if line.is_own {
            // The line says that only the service got it.
            line.text = format!("/msg {chat} {}", command::without_secrets(&line.text));
        }
        self.line(index, &place, &line, Kind::Service, now);
    }

    fn line(&mut self, index: usize, chat: &str, line: &halfop_irc::Line, kind: Kind, now: Moment) {
        let network = &self.networks[index];
        // Only a text opens a chat. The end of a channel that the user closed does not bring it back.
        if !kind.is_text() && self.chat_id(index, chat).is_none() {
            return;
        }
        let is_mention = kind.is_text()
            && !line.is_own
            && mentions(network.client.support(), &line.text, network.client.nick());
        // A bouncer sends what it kept without a word that it is old.
        let is_old = line.is_old
            || network.online.is_some_and(|online| {
                online.time.as_second() - line.time.as_second() > CLOCK_ERROR
            });
        let line = NewLine {
            time: line.time.as_millisecond(),
            nick: &line.nick,
            account: line.account.as_deref(),
            kind,
            text: &line.text,
            is_own: line.is_own,
            is_mention,
            message: line.id.as_deref(),
        };
        self.add_line(index, chat, &line, is_old, now);
    }

    fn add_line(
        &mut self,
        index: usize,
        chat: &str,
        line: &NewLine<'_>,
        is_old: bool,
        now: Moment,
    ) {
        let Some(place) = self.open_chat(index, chat) else { return };
        let network = &mut self.networks[index];
        let state = &mut network.chats[place];
        match self.store.add_line(state.id, line) {
            Ok(Some(line)) => {
                let (name, chat) = (network.settings.name.clone(), state.chat.name.clone());
                let is_unread = line.kind.is_text() && !line.is_own;
                if is_unread {
                    state.chat.unread += 1;
                    state.chat.mentions += u32::from(line.is_mention);
                }
                state.last_line = line.id;
                let is_muted = now.time.as_second() < state.muted_until;
                if notifies(&line, &state.chat, is_old, is_muted) {
                    let subject = Subject { network: name.clone(), chat: chat.clone() };
                    let count = for_user(&state.chat);
                    self.notifications.message(subject, &state.chat, &line, count, now.at);
                }
                let view = is_unread.then(|| state.chat.clone());
                self.tell(Notice::Line { network: name.clone(), chat, line });
                if let Some(chat) = view {
                    self.tell(Notice::Chat { network: name, chat });
                }
            }
            Ok(None) => {}
            Err(error) => self.store_failed(&error),
        }
    }

    /// The place of a chat in its network. A new chat opens.
    fn open_chat(&mut self, index: usize, name: &str) -> Option<usize> {
        let network = &mut self.networks[index];
        let support = network.client.support();
        let folded = support.fold(name);
        if let Some(place) = network.chats.iter().position(|chat| chat.folded == folded) {
            return Some(place);
        }
        let is_channel = support.is_channel(name);
        let stored = self.store.open_chat(&network.settings.name, &folded, name, is_channel);
        match stored.and_then(|stored| Ok((self.store.unread(stored.id)?, stored))) {
            Ok(((unread, mentions), stored)) => {
                let chat = Chat {
                    name: stored.name,
                    is_channel,
                    is_joined: !is_channel || network.client.channel(name).is_some(),
                    topic: String::new(),
                    unread,
                    mentions,
                    seen: stored.seen,
                };
                network.chats.push(ChatState {
                    id: stored.id,
                    folded,
                    chat: chat.clone(),
                    last_line: 0,
                    muted_until: stored.muted_until,
                });
                let place = network.chats.len() - 1;
                let network = network.settings.name.clone();
                self.tell(Notice::Chat { network, chat });
                Some(place)
            }
            Err(error) => {
                self.store_failed(&error);
                None
            }
        }
    }

    fn change_chat(&mut self, index: usize, name: &str, change: impl FnOnce(&mut Chat)) {
        if let Some(place) = self.open_chat(index, name) {
            let network = &mut self.networks[index];
            change(&mut network.chats[place].chat);
            let chat = network.chats[place].chat.clone();
            let network = network.settings.name.clone();
            self.tell(Notice::Chat { network, chat });
        }
    }

    /// The rule for equal names came from the server, so the known names follow it.
    fn fold_again(&mut self, index: usize) {
        let network = &mut self.networks[index];
        for chat in &mut network.chats {
            chat.folded = network.client.support().fold(&chat.chat.name);
        }
    }

    fn members_changed(&mut self, index: usize, channel: &str, now: Moment) {
        let network = &self.networks[index];
        let support = network.client.support();
        for watch in &mut self.watches {
            if watch.network == network.settings.name && support.is_same(&watch.chat, channel) {
                watch.has_changed = true;
                self.next_members.get_or_insert(now.at + MEMBERS_PAUSE);
            }
        }
    }

    fn send_members(&mut self) {
        for watch in &mut self.watches {
            if !std::mem::take(&mut watch.has_changed) {
                continue;
            }
            let network = self.networks.iter().find(|other| other.settings.name == watch.network);
            let members = network.map_or_else(Vec::new, |network| members(network, &watch.chat));
            self.effects.push_back(Effect::Notice {
                to: Some(watch.window),
                notice: Notice::Members {
                    network: watch.network.clone(),
                    chat: watch.chat.clone(),
                    members,
                },
            });
        }
    }

    /// Writes the channels to the settings file, so that the next start joins them again.
    fn save_channels(&mut self, index: usize) {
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

    fn show_network(&mut self, index: usize) {
        let network = self.networks[index].view();
        self.tell(Notice::Network { network });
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

    fn store_failed(&mut self, error: &rusqlite::Error) {
        tracing::error!(%error, "the history cannot be read or written");
        self.problem(None, None, None, format!("The history cannot be saved: {error}"));
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.networks.iter().position(|network| network.settings.name == name)
    }

    fn find_connection(&self, connection: ConnectionId) -> Option<usize> {
        self.networks.iter().position(|network| network.connection == Some(connection))
    }

    /// The place of a network, and the place of the chat in it.
    fn find_chat(&self, network: &str, name: &str) -> Option<(usize, usize)> {
        let index = self.find(network)?;
        let network = &self.networks[index];
        let folded = network.client.support().fold(name);
        Some((index, network.chats.iter().position(|chat| chat.folded == folded)?))
    }

    fn chat_id(&self, index: usize, name: &str) -> Option<ChatId> {
        let network = &self.networks[index];
        let folded = network.client.support().fold(name);
        network.chats.iter().find(|chat| chat.folded == folded).map(|chat| chat.id)
    }
}

impl NetworkState {
    fn view(&self) -> Network {
        Network {
            name: self.settings.name.clone(),
            nick: self.client.nick().to_owned(),
            account: self.settings.account.clone(),
            state: self.state.clone(),
            chats: self.chats.iter().map(|chat| chat.chat.clone()).collect(),
        }
    }
}

/// The number of unread messages for the user, which the window shows beside the chat.
const fn for_user(chat: &Chat) -> u32 {
    if chat.is_channel { chat.mentions } else { chat.unread }
}

fn members(network: &NetworkState, chat: &str) -> Vec<Member> {
    let Some(channel) = network.client.channel(chat) else { return Vec::new() };
    let members = channel.members(network.client.support()).into_iter();
    members
        .map(|member| Member {
            nick: member.nick.clone(),
            sign: member.signs.chars().take(1).collect(),
            is_away: member.is_away,
        })
        .collect()
}

fn client_settings(settings: &NetworkSettings, login: Option<Login>) -> Settings {
    Settings {
        nick: settings.nick.clone(),
        second_nick: settings.second_nick.clone(),
        real_name: settings.real_name.clone(),
        login,
        channels: settings.channels.clone(),
        version: Some(PROGRAM.to_owned()),
    }
}

/// Servers allow different letters. No server allows these.
fn is_nick(nick: &str) -> bool {
    !nick.is_empty()
        && !nick.starts_with(|first: char| first.is_ascii_digit() || "-#&:$+~@%".contains(first))
        && !nick.contains(|letter: char| {
            letter.is_whitespace() || letter.is_control() || ",*?!@.".contains(letter)
        })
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
    }
}
