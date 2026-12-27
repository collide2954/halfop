#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::path::Path;
use std::time::{Duration, Instant};

use halfop_irc::Moment;
use halfop_link::{Chat, NetworkSettings, Notice, Password, Request, State, VERSION};
use halfop_service::hub::{ConnectionId, Effect, Hub, WindowId};
use halfop_service::settings::SettingsFile;
use halfop_service::store::Store;
use tempfile::TempDir;

const WINDOW: WindowId = WindowId(1);

/// A hub whose network, keyring and clock the test plays.
struct World {
    hub: Hub,
    folder: TempDir,
    start: Instant,
    milliseconds: u64,
    connection: ConnectionId,
    effects: Vec<Effect>,
}

fn network() -> NetworkSettings {
    NetworkSettings {
        name: "Test".to_owned(),
        host: "irc.test".to_owned(),
        port: 6697,
        tls: true,
        nick: "ada".to_owned(),
        second_nick: None,
        real_name: None,
        account: None,
        channels: vec!["#rust".to_owned()],
        connect: true,
    }
}

fn hub(folder: &Path, now: Moment) -> Hub {
    let store = Store::open(&folder.join("history.db")).unwrap();
    let file = SettingsFile::open(&folder.join("settings.toml")).unwrap();
    Hub::new(store, file, now).unwrap()
}

impl World {
    fn empty() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let now = Moment { at: start, time: "2026-12-27T00:00:00Z".parse().unwrap() };
        let mut world = Self {
            hub: hub(folder.path(), now),
            folder,
            start,
            milliseconds: 0,
            connection: ConnectionId(0),
            effects: Vec::new(),
        };
        world.request(Request::Hello { version: VERSION });
        world
    }

    /// The network is online with ada and ben in `#rust`.
    fn online() -> Self {
        let mut world = Self::empty();
        world.request(Request::AddNetwork { settings: network(), password: None });
        world.accept();
        world.effects.clear();
        world
    }

    /// The server accepts the connection that the hub opened last.
    fn accept(&mut self) {
        self.connect();
        for line in [
            "CAP * LS :",
            "001 ada :Welcome",
            "005 ada CASEMAPPING=ascii :are supported",
            "422 ada :No message",
        ] {
            self.receive(&format!(":irc.test {line}"));
        }
        self.receive(":ada!a@test JOIN #rust");
        self.receive(":irc.test 353 ada = #rust :ada @ben");
        self.receive(":irc.test 366 ada #rust :End");
    }

    fn connect(&mut self) {
        let mut connections = self.effects.iter().filter_map(|effect| match effect {
            Effect::Open { connection, .. } => Some(*connection),
            _ => None,
        });
        self.connection = connections.next_back().unwrap();
        self.act(Hub::connected);
    }

    fn now(&self) -> Moment {
        let time = jiff::Timestamp::from_millisecond(
            1_800_000_000_000 + i64::try_from(self.milliseconds).unwrap(),
        );
        Moment { at: self.start + Duration::from_millis(self.milliseconds), time: time.unwrap() }
    }

    fn act(&mut self, action: impl FnOnce(&mut Hub, ConnectionId, Moment)) {
        let now = self.now();
        action(&mut self.hub, self.connection, now);
        self.effects.extend(std::iter::from_fn(|| self.hub.next_effect()));
    }

    fn request(&mut self, request: Request) {
        self.act(|hub, _, now| hub.request(WINDOW, request, now));
    }

    fn say(&mut self, chat: &str, text: &str) {
        let (network, chat, text) = ("Test".to_owned(), chat.to_owned(), text.to_owned());
        self.request(Request::Say { network, chat, text });
    }

    fn receive(&mut self, line: &str) {
        let line = format!("{line}\r\n");
        self.act(|hub, connection, now| hub.received(connection, line.as_bytes(), now));
    }

    fn lose(&mut self) {
        self.act(|hub, connection, now| hub.disconnected(connection, "lost".to_owned(), now));
    }

    /// Lets time pass until the hub opens a connection, and returns the seconds.
    fn wait_for_connection(&mut self) -> u64 {
        let start = self.milliseconds;
        self.effects.clear();
        while !self.effects.iter().any(|effect| matches!(effect, Effect::Open { .. })) {
            self.milliseconds += 100;
            self.act(|hub, _, now| hub.tick(now));
            assert!(self.milliseconds - start < 1_000_000, "no attempt");
        }
        (self.milliseconds - start) / 1000
    }

    fn sent(&self) -> Vec<String> {
        self.effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Send { bytes, .. } => {
                    Some(String::from_utf8(bytes.clone()).unwrap().trim_end().to_owned())
                }
                _ => None,
            })
            .collect()
    }

    fn notices(&self) -> Vec<&Notice> {
        self.effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Notice { notice, .. } => Some(notice),
                _ => None,
            })
            .collect()
    }

    fn problems(&self) -> Vec<&str> {
        self.notices()
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::Problem { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn state(&self) -> &State {
        self.notices()
            .into_iter()
            .rev()
            .find_map(|notice| match notice {
                Notice::Network { network } => Some(&network.state),
                _ => None,
            })
            .unwrap()
    }

    /// The last known state of a chat.
    fn chat(&self, name: &str) -> &Chat {
        self.notices()
            .into_iter()
            .rev()
            .find_map(|notice| match notice {
                Notice::Chat { chat, .. } if chat.name == name => Some(chat),
                _ => None,
            })
            .unwrap()
    }

    fn history(&mut self, chat: &str) -> Vec<String> {
        self.effects.clear();
        let (network, chat) = ("Test".to_owned(), chat.to_owned());
        self.request(Request::History { network, chat, before: None, limit: 100 });
        match self.notices()[..] {
            [Notice::History { lines, .. }] => {
                lines.iter().map(|line| format!("{} {}", line.nick, line.text)).collect()
            }
            _ => panic!("{:?}", self.effects),
        }
    }

    /// The background part ends and starts again, for example at the next login.
    fn restart(&mut self) {
        // The old hub keeps its database open until here, as a program that ends would not.
        self.hub = hub(self.folder.path(), self.now());
        self.effects.clear();
        self.request(Request::Hello { version: VERSION });
    }
}

#[test]
fn a_new_network_connects_and_starts_with_the_next_login() {
    let mut world = World::empty();
    let password = Password("secret".to_owned());
    let settings = NetworkSettings { account: Some("ada".to_owned()), ..network() };
    world.request(Request::AddNetwork { settings, password: Some(password.clone()) });
    let name = "Test".to_owned();
    assert!(world.effects.contains(&Effect::StartAtLogin { is_on: true }));
    let store = Effect::StorePassword { network: name.clone(), password: password.clone() };
    let load = Effect::LoadPassword { connection: ConnectionId(1), network: name };
    let place = |effect| world.effects.iter().position(|other| *other == effect).unwrap();
    assert!(place(store) < place(load));
    world.act(|hub, _, now| hub.password(ConnectionId(1), Ok(Some(password)), now));
    world.connect();
    world.receive(":irc.test CAP * LS :sasl");
    world.receive(":irc.test CAP * ACK :sasl");
    world.receive("AUTHENTICATE +");
    assert_eq!(world.sent().last().unwrap(), "AUTHENTICATE YWRhAGFkYQBzZWNyZXQ=");
}

#[test]
fn a_refused_login_waits_for_the_user() {
    let mut world = World::empty();
    let settings = NetworkSettings { account: Some("ada".to_owned()), ..network() };
    world.request(Request::AddNetwork { settings, password: None });
    world.act(|hub, _, now| hub.password(ConnectionId(1), Ok(None), now));
    assert!(matches!(world.state(), State::Refused { .. }));
    assert_eq!(world.hub.next_tick(), None, "no attempt follows");

    world.request(Request::Connect { network: "Test".to_owned() });
    let password = Password("wrong".to_owned());
    world.act(|hub, _, now| hub.password(ConnectionId(2), Ok(Some(password)), now));
    world.connect();
    world.receive(":irc.test CAP * LS :sasl");
    world.receive(":irc.test CAP * ACK :sasl");
    world.receive(":irc.test 904 ada :Invalid password");
    let reason = "Invalid password".to_owned();
    assert_eq!(world.state(), &State::Refused { reason });
    assert!(world.effects.contains(&Effect::Close { connection: ConnectionId(2) }));
    assert_eq!(world.hub.next_tick(), None);
}

#[test]
fn a_new_password_ends_a_refused_login() {
    let mut world = World::empty();
    let settings = NetworkSettings { account: Some("ada".to_owned()), ..network() };
    world.request(Request::AddNetwork { settings, password: None });
    world.act(|hub, _, now| hub.password(ConnectionId(1), Ok(None), now));

    let (network, password) = ("Test".to_owned(), Password("right".to_owned()));
    world.request(Request::LogIn {
        network: network.clone(),
        account: "lovelace".to_owned(),
        password: password.clone(),
    });
    let store = Effect::StorePassword { network: network.clone(), password: password.clone() };
    let load = Effect::LoadPassword { connection: ConnectionId(2), network };
    let place = |effect| world.effects.iter().position(|other| *other == effect).unwrap();
    assert!(place(store) < place(load));
    assert_eq!(world.state(), &State::Connecting);
    world.act(|hub, _, now| hub.password(ConnectionId(2), Ok(Some(password)), now));
    world.connect();
    world.receive(":irc.test CAP * LS :sasl");
    world.receive(":irc.test CAP * ACK :sasl");
    world.receive("AUTHENTICATE +");
    assert_eq!(world.sent().last().unwrap(), "AUTHENTICATE bG92ZWxhY2UAbG92ZWxhY2UAcmlnaHQ=");

    // The next start of the background part has the new account too.
    world.restart();
    assert!(world.effects.iter().any(|effect| matches!(
        effect,
        Effect::Notice { notice: Notice::Networks { networks }, .. }
            if networks[0].account.as_deref() == Some("lovelace")
    )));
}

#[test]
fn a_message_is_stored_and_counted_until_the_user_sees_it() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    world.receive(":ben!b@test PRIVMSG #Rust :ada: are you there?");
    assert_eq!((world.chat("#rust").unread, world.chat("#rust").mentions), (2, 1));
    world.say("#rust", "yes");
    assert_eq!(world.chat("#rust").unread, 2, "an own message is not unread");
    let last = world.notices().into_iter().rev().find_map(|notice| match notice {
        Notice::Line { line, .. } => Some(line.id),
        _ => None,
    });
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    world.request(Request::Seen { network, chat, line: last.unwrap() });
    assert_eq!((world.chat("#rust").unread, world.chat("#rust").mentions), (0, 0));
    let history = world.history("#rust");
    assert_eq!(history, ["ada ", "ben hello", "ben ada: are you there?", "ada yes"]);
}

#[test]
fn nothing_is_missed_while_no_window_is_open() {
    let mut world = World::online();
    world.act(|hub, _, _| hub.window_closed(WINDOW));
    world.receive(":ben!b@test PRIVMSG #rust :one");
    world.receive(":ben!b@test PRIVMSG ada :two");
    world.effects.clear();
    world.request(Request::Hello { version: VERSION });
    let [Notice::Hello { .. }, Notice::Networks { networks }] = world.notices()[..] else {
        panic!("{:?}", world.effects)
    };
    let unread: Vec<_> =
        networks[0].chats.iter().map(|chat| (chat.name.as_str(), chat.unread)).collect();
    assert_eq!(unread, [("", 0), ("#rust", 1), ("ben", 1)]);
    assert_eq!(world.history("ben"), ["ben two"]);
}

#[test]
fn a_restart_brings_the_chats_and_the_history_back() {
    let mut world = World::online();
    world.say("", "/join #gtk");
    world.receive(":ada!a@test JOIN #gtk");
    world.receive(":ben!b@test PRIVMSG ada :a private word");
    world.restart();
    world.accept();
    assert!(world.sent().contains(&"JOIN #gtk".to_owned()));
    let networks = world.notices().into_iter().find_map(|notice| match notice {
        Notice::Networks { networks } => Some(networks),
        _ => None,
    });
    let chats: Vec<_> = networks.unwrap()[0].chats.iter().map(|chat| chat.name.as_str()).collect();
    assert_eq!(chats, ["", "#rust", "#gtk", "ben"]);
    assert_eq!(world.history("ben"), ["ben a private word"]);
}

#[test]
fn a_lost_connection_returns_with_longer_pauses() {
    let mut world = World::online();
    let mut pauses = Vec::new();
    world.lose();
    assert!(matches!(world.state(), State::Waiting { .. }));
    assert!(!world.chat("#rust").is_joined);
    for _ in 0..10 {
        pauses.push(world.wait_for_connection());
        world.connection = ConnectionId(world.connection.0 + 1);
        world.lose();
    }
    assert!(pauses[0] <= 3, "{pauses:?}");
    assert!(pauses.windows(2).all(|pair| pair[0] <= pair[1] + 1), "{pauses:?}");
    assert!((300..=301).contains(pauses.last().unwrap()), "{pauses:?}");
}

#[test]
fn a_good_connection_starts_the_pauses_again() {
    let mut world = World::online();
    for _ in 0..5 {
        world.lose();
        world.wait_for_connection();
        world.accept();
    }
    world.milliseconds += 61_000;
    world.lose();
    assert!(world.wait_for_connection() <= 3);
}

#[test]
fn a_computer_that_wakes_up_connects_at_once() {
    let mut world = World::online();
    for _ in 0..6 {
        world.lose();
        world.wait_for_connection();
        world.connection = ConnectionId(world.connection.0 + 1);
    }
    world.lose();
    world.effects.clear();
    world.act(|hub, _, now| hub.wake(now));
    assert!(world.effects.iter().any(|effect| matches!(effect, Effect::Open { .. })));

    let mut world = World::online();
    world.act(|hub, _, now| hub.wake(now));
    assert_eq!(world.sent(), ["PING halfop"], "the connection can be dead without a sign");
}

#[test]
fn an_event_of_an_old_connection_means_nothing() {
    let mut world = World::online();
    let old = world.connection;
    world.lose();
    world.wait_for_connection();
    world.accept();
    world.effects.clear();
    world.act(|hub, _, now| hub.received(old, b":ben!b@test PRIVMSG #rust :late\r\n", now));
    world.act(|hub, _, now| hub.disconnected(old, "late".to_owned(), now));
    assert_eq!(world.effects, []);
}

#[test]
fn a_closed_channel_stays_closed_and_keeps_its_history() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    world.say("#rust", "/part");
    assert_eq!(world.sent(), ["PART #rust"]);
    world.effects.clear();
    world.receive(":ada!a@test PART #rust");
    assert!(!world.notices().iter().any(|notice| matches!(notice, Notice::Line { .. })));
    world.say("", "/join rust");
    world.receive(":ada!a@test JOIN #rust");
    assert!(world.history("#rust").contains(&"ben hello".to_owned()));
}

#[test]
fn a_wrong_text_is_never_sent() {
    let mut world = World::online();
    world.say("#rust", "/jion #gtk");
    world.say("", "hello");
    world.say("#gtk", "hello");
    world.say("#rust", "/nick 1ada");
    assert_eq!(world.sent(), [""; 0]);
    assert_eq!(world.problems().len(), 4);
    world.lose();
    world.effects.clear();
    world.say("#rust", "hello");
    assert_eq!(world.problems(), ["Not sent, because the network is not connected"]);
}

#[test]
fn members_go_to_the_window_that_shows_them() {
    let mut world = World::online();
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    world.request(Request::Members { network, chat });
    let nicks = |world: &World| match world.notices()[..] {
        [Notice::Members { members, .. }] => members
            .iter()
            .map(|member| format!("{}{}", member.sign, member.nick))
            .collect::<Vec<_>>(),
        _ => panic!("{:?}", world.effects),
    };
    assert_eq!(nicks(&world), ["@ben", "ada"]);
    world.receive(":cleo!c@test JOIN #rust");
    world.receive(":dana!d@test JOIN #rust");
    world.effects.clear();
    world.milliseconds += 250;
    world.act(|hub, _, now| hub.tick(now));
    assert_eq!(nicks(&world), ["@ben", "ada", "cleo", "dana"], "one list for both changes");
}

#[test]
fn a_network_can_be_removed() {
    let mut world = World::online();
    world.request(Request::RemoveNetwork { network: "Test".to_owned() });
    assert_eq!(world.sent(), ["QUIT"]);
    for effect in [
        Effect::Close { connection: world.connection },
        Effect::DeletePassword { network: "Test".to_owned() },
        Effect::StartAtLogin { is_on: false },
    ] {
        assert!(world.effects.contains(&effect), "{effect:?}");
    }
    world.restart();
    assert!(matches!(world.notices()[1], Notice::Networks { networks } if networks.is_empty()));
}

#[test]
fn wrong_settings_change_nothing() {
    let mut world = World::online();
    for settings in [
        network(),
        NetworkSettings { name: " ".to_owned(), ..network() },
        NetworkSettings { name: "Other".to_owned(), host: String::new(), ..network() },
        NetworkSettings { name: "Other".to_owned(), nick: "a da".to_owned(), ..network() },
    ] {
        world.effects.clear();
        world.request(Request::AddNetwork { settings, password: None });
        assert_eq!(world.effects.len(), 1);
        assert_eq!(world.problems().len(), 1);
    }
}

#[test]
fn a_window_of_another_version_learns_why_it_cannot_work() {
    let mut world = World::empty();
    world.effects.clear();
    world.request(Request::Hello { version: VERSION + 1 });
    assert!(matches!(
        world.effects[..],
        [
            Effect::Notice { notice: Notice::Hello { version: VERSION, .. }, .. },
            Effect::CloseWindow { .. }
        ]
    ));
}

#[test]
fn quit_says_goodbye_before_the_end() {
    let mut world = World::online();
    world.request(Request::Quit);
    assert_eq!(world.sent(), ["QUIT"]);
    assert_eq!(world.effects.last(), Some(&Effect::Exit));
}
