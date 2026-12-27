use std::path::Path;
use std::time::{Duration, Instant};

use halfop_irc::Moment;
use halfop_link::{
    Chat, Delivery, Kind, Network, NetworkSettings, Notice, Request, State, VERSION,
};
use halfop_service::channel_lists::ChannelLists;
use halfop_service::hub::{ConnectionId, Effect, Hub, WindowId};
use halfop_service::settings::SettingsFile;
use halfop_service::store::Store;
use tempfile::TempDir;

pub const WINDOW: WindowId = WindowId(1);

/// A hub whose network, keyring and clock the test plays.
pub struct World {
    pub hub: Hub,
    pub folder: TempDir,
    start: Instant,
    pub milliseconds: u64,
    pub connection: ConnectionId,
    /// The connection that the hub opened last.
    opened: Option<ConnectionId>,
    pub effects: Vec<Effect>,
}

pub fn network() -> NetworkSettings {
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
    let (store, _) = Store::open_or_repair(&folder.join("history.db")).unwrap();
    let file = SettingsFile::open(&folder.join("settings.toml"), &folder.join("good.toml"));
    let mut hub = Hub::new(store, file, now).unwrap();
    hub.lists = Some(ChannelLists::new(folder.join("channels")));
    hub
}

impl World {
    pub fn empty() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let now = Moment { at: start, time: "2026-12-27T00:00:00Z".parse().unwrap() };
        let mut world = Self {
            hub: hub(folder.path(), now),
            folder,
            start,
            milliseconds: 0,
            connection: ConnectionId(0),
            opened: None,
            effects: Vec::new(),
        };
        world.request(Request::Hello { version: VERSION });
        world
    }

    /// The network is online with ada and ben in `#rust`.
    pub fn online() -> Self {
        let mut world = Self::empty();
        world.request(Request::AddNetwork { settings: network(), password: None });
        world.accept();
        world.effects.clear();
        world
    }

    /// The user takes private messages from these people, who have no chats yet.
    pub fn knows(&mut self, nicks: &[&str]) {
        for nick in nicks {
            let (network, nick) = ("Test".to_owned(), (*nick).to_owned());
            self.request(Request::Talk { network: network.clone(), nick: nick.clone() });
            self.request(Request::Close { network, chat: nick });
        }
        self.effects.clear();
    }

    /// The server accepts the connection that the hub opened last.
    pub fn accept(&mut self) {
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

    pub fn connect(&mut self) {
        self.connection = self.opened.take().unwrap();
        self.act(Hub::connected);
    }

    pub fn now(&self) -> Moment {
        let time = jiff::Timestamp::from_millisecond(
            1_800_000_000_000 + i64::try_from(self.milliseconds).unwrap(),
        );
        Moment { at: self.start + Duration::from_millis(self.milliseconds), time: time.unwrap() }
    }

    pub fn act(&mut self, action: impl FnOnce(&mut Hub, ConnectionId, Moment)) {
        let now = self.now();
        action(&mut self.hub, self.connection, now);
        for effect in std::iter::from_fn(|| self.hub.next_effect()) {
            if let Effect::Open { connection, .. } = effect {
                self.opened = Some(connection);
            }
            self.effects.push(effect);
        }
    }

    pub fn request(&mut self, request: Request) {
        self.act(|hub, _, now| hub.request(WINDOW, request, now));
    }

    pub fn say(&mut self, chat: &str, text: &str) {
        let (network, chat, text) = ("Test".to_owned(), chat.to_owned(), text.to_owned());
        self.request(Request::Say { network, chat, text, is_plain: false });
    }

    pub fn receive(&mut self, line: &str) {
        let line = format!("{line}\r\n");
        self.act(|hub, connection, now| hub.received(connection, line.as_bytes(), now));
    }

    pub fn lose(&mut self) {
        self.act(|hub, connection, now| hub.disconnected(connection, "lost".to_owned(), now));
    }

    /// Lets time pass until the hub opens a connection, and returns the seconds.
    pub fn wait_for_connection(&mut self) -> u64 {
        let start = self.milliseconds;
        self.effects.clear();
        while !self.effects.iter().any(|effect| matches!(effect, Effect::Open { .. })) {
            self.milliseconds += 100;
            self.act(|hub, _, now| hub.tick(now));
            assert!(self.milliseconds - start < 1_000_000, "no attempt");
        }
        (self.milliseconds - start) / 1000
    }

    /// Lets time pass in steps of a second.
    pub fn wait(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.milliseconds += 1000;
            self.act(|hub, _, now| hub.tick(now));
        }
    }

    /// The texts that the background part gave back, with the reasons.
    pub fn returned(&self) -> Vec<(&str, &str)> {
        self.notices()
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::Returned { text, reason, .. } => Some((text.as_str(), reason.as_str())),
                _ => None,
            })
            .collect()
    }

    /// The own lines of a chat, each with the first letter of its state: sent, waiting or failed.
    pub fn own_lines(&mut self, chat: &str) -> Vec<String> {
        let (network, chat) = ("Test".to_owned(), chat.to_owned());
        self.effects.clear();
        self.request(Request::History { network, chat, before: None, limit: 1000 });
        let [Notice::History { lines, .. }] = self.notices()[..] else {
            panic!("{:?}", self.effects)
        };
        let lines = lines.iter().filter(|line| line.is_own && line.kind != Kind::Join);
        lines
            .map(|line| {
                let state = match &line.delivery {
                    Delivery::Sent => "s".to_owned(),
                    Delivery::Waiting => "w".to_owned(),
                    Delivery::Failed { reason } => format!("f ({reason})"),
                    Delivery::Unconfirmed => "?".to_owned(),
                };
                format!("{state} {}", line.text)
            })
            .collect()
    }

    /// The ID of the last line with this text.
    pub fn line(&mut self, chat: &str, text: &str) -> i64 {
        let (network, chat) = ("Test".to_owned(), chat.to_owned());
        self.effects.clear();
        self.request(Request::History { network, chat, before: None, limit: 1000 });
        let [Notice::History { lines, .. }] = self.notices()[..] else {
            panic!("{:?}", self.effects)
        };
        lines.iter().rfind(|line| line.text == text).unwrap().id
    }

    /// The networks from the last greeting.
    pub fn networks(&self) -> &[Network] {
        self.notices()
            .into_iter()
            .rev()
            .find_map(|notice| match notice {
                Notice::Networks { networks } => Some(networks),
                _ => None,
            })
            .unwrap()
    }

    pub fn sent(&self) -> Vec<String> {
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

    pub fn notices(&self) -> Vec<&Notice> {
        self.effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Notice { notice, .. } => Some(notice),
                _ => None,
            })
            .collect()
    }

    pub fn problems(&self) -> Vec<&str> {
        self.notices()
            .into_iter()
            .filter_map(|notice| match notice {
                Notice::Problem { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    pub fn state(&self) -> &State {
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
    pub fn chat(&self, name: &str) -> &Chat {
        self.notices()
            .into_iter()
            .rev()
            .find_map(|notice| match notice {
                Notice::Chat { chat, .. } if chat.name == name => Some(chat),
                _ => None,
            })
            .unwrap()
    }

    pub fn history(&mut self, chat: &str) -> Vec<String> {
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
    pub fn restart(&mut self) {
        // The old hub keeps its database open until here, as a program that ends would not.
        self.hub = hub(self.folder.path(), self.now());
        self.effects.clear();
        self.request(Request::Hello { version: VERSION });
    }
}
