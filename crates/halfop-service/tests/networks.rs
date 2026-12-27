#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use std::fs;

use halfop_link::{
    Cause, Keyword, Kind, Line, Network, NetworkSettings, Notice, Password, Preferences, Request,
    State, VERSION, WhenClosed, WindowSettings,
};
use halfop_service::hub::Effect;
use world::{WINDOW, World, network};

fn name() -> String {
    "Test".to_owned()
}

fn change(settings: NetworkSettings, password: Option<&str>) -> Request {
    let password = password.map(|password| Password(password.to_owned()));
    Request::ChangeNetwork { network: name(), settings, password }
}

fn opens(world: &World) -> Vec<&str> {
    let effects = world.effects.iter();
    effects
        .filter_map(|effect| match effect {
            Effect::Open { host, .. } => Some(host.as_str()),
            _ => None,
        })
        .collect()
}

fn file(world: &World) -> String {
    fs::read_to_string(world.folder.path().join("settings.toml")).unwrap()
}

#[test]
fn a_nick_that_nobody_can_have_waits_for_the_user() {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    for _ in 0..20 {
        let nick = world.sent().last().unwrap().strip_prefix("NICK ").unwrap_or("ada").to_owned();
        world.receive(&format!(":irc.test 433 * {nick} :Nickname is already in use"));
    }
    assert!(world.sent().len() < 15, "{:?}", world.sent());
    let State::Refused { reason, cause: Cause::Nick } = world.state() else {
        panic!("{:?}", world.state())
    };
    assert_eq!(reason, "You cannot have the nick ada: Nickname is already in use");
    assert_eq!(world.hub.next_tick(), None, "no attempt follows");
    world.effects.clear();
    world.request(change(NetworkSettings { nick: "lovelace".to_owned(), ..network() }, None));
    assert_eq!(opens(&world), ["irc.test"], "a new nick starts another attempt");
}

#[test]
fn a_ban_ends_the_attempts() {
    let mut world = World::online();
    world.receive("ERROR :Closing Link: home.test (K-Lined)");
    assert!(matches!(world.state(), State::Refused { cause: Cause::Ban, .. }));
    assert_eq!(world.hub.next_tick().filter(|next| *next > world.now().at), None);
    world.effects.clear();
    world.wait(600);
    assert_eq!(opens(&world), [""; 0]);
    world.request(Request::Connect { network: name() });
    assert_eq!(opens(&world), ["irc.test"]);
}

#[test]
fn a_disconnected_network_stays_so_until_the_user_connects() {
    let mut world = World::online();
    world.request(Request::Disconnect { network: name(), until: None });
    assert_eq!(world.state(), &State::Offline);
    for _ in 0..2 {
        world.restart();
        world.act(|hub, _, now| hub.wake(now));
        world.wait(600);
        assert_eq!(opens(&world), [""; 0]);
    }
    assert!(file(&world).contains("connect = true"), "the switch for the login stays");
    world.request(Request::Connect { network: name() });
    world.restart();
    assert_eq!(world.networks()[0].state, State::Connecting);
}

#[test]
fn a_network_can_be_away_for_an_hour() {
    let mut world = World::online();
    let until = world.now().time.as_second() + 3600;
    world.request(Request::Disconnect { network: name(), until: Some(until) });
    let away = |world: &World| {
        world.notices().into_iter().rev().find_map(|notice| match notice {
            Notice::Network { network } => Some(network.offline_until),
            Notice::Networks { networks } => Some(networks[0].offline_until),
            _ => None,
        })
    };
    assert_eq!(away(&world), Some(Some(until)));
    world.wait(1800);
    world.restart();
    assert_eq!(away(&world), Some(Some(until)));
    world.wait(1795);
    assert_eq!(opens(&world), [""; 0]);
    world.wait(10);
    assert_eq!(opens(&world), ["irc.test"]);
    assert_eq!(away(&world), Some(None));
}

#[test]
fn settings_go_to_a_form_and_come_back() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    world.effects.clear();
    world.request(Request::Settings { network: name() });
    let [Notice::Settings { settings, messages: 1 }] = world.notices()[..] else {
        panic!("{:?}", world.effects)
    };
    assert_eq!(*settings, network());
    // The form was open while the user joined another channel.
    world.say("", "/join #gtk");
    world.receive(":ada!a@test JOIN #gtk");
    world.effects.clear();
    let second_nick = Some("ada2".to_owned());
    let settings = NetworkSettings { nick: "lovelace".to_owned(), second_nick, ..network() };
    world.request(change(settings, None));
    assert_eq!(world.sent(), ["NICK lovelace"]);
    assert_eq!(opens(&world), [""; 0]);
    let text = file(&world);
    assert!(text.contains("nick = \"lovelace\"") && text.contains("#gtk"), "{text}");
}

#[test]
fn a_new_server_waits_for_the_user_while_the_old_one_works() {
    let mut world = World::online();
    let settings = NetworkSettings { host: "other.test".to_owned(), ..network() };
    world.request(change(settings.clone(), None));
    assert!(world.sent().is_empty() && opens(&world).is_empty());
    world.request(Request::Connect { network: name() });
    assert_eq!(world.sent(), ["QUIT"]);
    assert_eq!(opens(&world), ["other.test"]);

    let mut world = World::online();
    world.lose();
    world.effects.clear();
    world.request(change(settings, None));
    assert_eq!(opens(&world), ["other.test"], "a waiting network has nothing to lose");
}

#[test]
fn a_network_can_have_another_name() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    world.effects.clear();
    let settings = NetworkSettings { name: "Home".to_owned(), ..network() };
    world.request(change(settings, None));
    let has_login = false;
    let moves = Effect::MovePassword { from: name(), to: "Home".to_owned(), has_login };
    assert!(world.effects.contains(&moves), "a channel can have a password");
    let last = world.notices().into_iter().last().unwrap();
    assert_eq!(*last, Notice::NetworkRemoved { network: name() });
    let (network, chat) = ("Home".to_owned(), "#rust".to_owned());
    world.effects.clear();
    world.request(Request::History { network, chat, before: None, limit: 9 });
    assert!(matches!(world.notices()[..], [Notice::History { lines, .. }] if lines.len() == 2));
    world.restart();
    assert_eq!(world.networks()[0].name, "Home");
}

#[test]
fn an_account_can_come_and_go() {
    let mut world = World::online();
    let settings = NetworkSettings { account: Some("ada".to_owned()), ..network() };
    world.request(change(settings.clone(), Some("secret")));
    let password = Password("secret".to_owned());
    let store = Effect::StorePassword { network: name(), password };
    assert!(world.effects.contains(&store));
    let home = "Home".to_owned();
    world.request(change(NetworkSettings { name: home.clone(), ..settings.clone() }, None));
    let moves = Effect::MovePassword { from: name(), to: home.clone(), has_login: true };
    assert!(world.effects.contains(&moves));
    // The windows know the length of a message by the name of its network.
    let has_room = |effect: &Effect| matches!(effect, Effect::Notice { notice: Notice::Room { network, .. }, .. } if *network == home);
    assert!(world.effects.iter().any(has_room));
    world.request(Request::ChangeNetwork { network: home, settings, password: None });
    world.effects.clear();
    world.request(change(network(), None));
    assert!(world.effects.contains(&Effect::DeletePassword { network: name() }));
    assert!(!file(&world).contains("account"));
}

#[test]
fn a_removed_account_leaves_no_password() {
    let mut world = World::online();
    let settings = NetworkSettings { account: Some("ada".to_owned()), ..network() };
    world.request(change(settings, Some("secret")));
    world.effects.clear();
    world.request(Request::RemoveNetwork { network: name(), deletes_history: false });
    assert!(world.effects.contains(&Effect::DeletePassword { network: name() }));
}

#[test]
fn wrong_changes_have_no_effect() {
    let mut world = World::online();
    let other = NetworkSettings { name: "Other".to_owned(), ..network() };
    world.request(Request::AddNetwork { settings: other.clone(), password: None });
    let before = file(&world);
    for settings in [
        other,
        NetworkSettings { name: String::new(), ..network() },
        NetworkSettings { nick: "a da".to_owned(), ..network() },
        NetworkSettings { second_nick: Some("José".to_owned()), ..network() },
    ] {
        world.effects.clear();
        world.request(change(settings, None));
        assert_eq!((world.effects.len(), world.problems().len()), (1, 1));
        assert_eq!(file(&world), before);
    }
}

#[test]
fn the_history_goes_only_if_the_user_wants_it() {
    for deletes_history in [false, true] {
        let mut world = World::online();
        world.receive(":ben!b@test PRIVMSG #rust :hello");
        world.request(Request::RemoveNetwork { network: name(), deletes_history });
        world.request(Request::AddNetwork { settings: network(), password: None });
        world.accept();
        let has_old = world.history("#rust").contains(&"ben hello".to_owned());
        assert_eq!(has_old, !deletes_history);
    }
}

#[test]
fn a_network_without_messages_leaves_nothing_behind() {
    let mut world = World::online();
    world.receive(":ben!b@test JOIN #rust");
    assert_eq!(world.history("#rust"), ["ada ", "ben "], "two people joined");
    // The question to the user says that there are no messages, and does not offer to delete them.
    world.request(Request::RemoveNetwork { network: name(), deletes_history: false });
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.accept();
    assert_eq!(world.history("#rust"), ["ada "], "the user joined again");
}

#[test]
fn a_channel_that_refuses_the_user_stays_and_can_be_closed() {
    let mut world = World::online();
    world.restart();
    world.connect();
    world.receive(":irc.test CAP * LS :");
    world.receive(":irc.test 001 ada :Welcome");
    world.receive(":irc.test 422 ada :No message");
    world.receive(":irc.test 477 ada #rust :You need a registered nick");
    assert!(file(&world).contains("\"#rust\""));
    // The login comes later, for example with a command for a service.
    world.effects.clear();
    world.receive(":irc.test 900 ada ada!a@test ada :You are now logged in");
    assert_eq!(world.sent(), ["JOIN #rust"]);
    world.receive(":irc.test 477 ada #rust :You need a registered nick");
    world.request(Request::Close { network: name(), chat: "#rust".to_owned() });
    assert!(!file(&world).contains("#rust"));
}

#[test]
fn a_kick_is_saved_and_a_closed_channel_stays_closed() {
    let mut world = World::online();
    world.receive(":ben!b@test KICK #rust ada :no");
    assert!(!world.chat("#rust").is_joined);
    assert!(!file(&world).contains("#rust"), "the next start does not go back");

    let mut world = World::online();
    world.request(Request::Close { network: name(), chat: "#rust".to_owned() });
    world.effects.clear();
    world.receive(":ben!b@test PRIVMSG #rust :one more word");
    world.receive(":irc.test 332 ada #rust :A topic");
    world.receive(":ada!a@test JOIN #rust");
    world.receive(":ada!a@test PART #rust");
    let is_chat = |notice: &&Notice| matches!(notice, Notice::Chat { .. } | Notice::Line { .. });
    assert_eq!(world.notices().iter().filter(|notice| is_chat(notice)).count(), 0);
}

#[test]
fn a_server_cannot_fill_the_settings() {
    let mut world = World::online();
    for number in 0..50 {
        world.receive(&format!(":ada!a@test JOIN #spam{number}"));
    }
    assert!(!file(&world).contains("spam"));
}

#[test]
fn a_channel_can_be_joined_before_the_network_is_there() {
    let mut world = World::online();
    world.lose();
    world.effects.clear();
    world.say("", "/join #gtk");
    assert!(!world.chat("#gtk").is_joined);
    let open = Notice::Open { network: name(), chat: "#gtk".to_owned() };
    assert!(world.notices().contains(&&open));
    world.wait_for_connection();
    world.accept();
    assert!(world.sent().contains(&"JOIN #rust,#gtk".to_owned()));
    world.receive(":ada!a@test JOIN #gtk");
    assert!(world.chat("#gtk").is_joined);
}

#[test]
fn a_changed_file_has_an_effect_at_once() {
    let mut world = World::online();
    let path = world.folder.path().join("settings.toml");
    let good = file(&world);
    let edit = |world: &mut World, text: &str| {
        fs::write(&path, text).unwrap();
        world.effects.clear();
        world.act(|hub, _, now| hub.check_file(now));
    };
    edit(&mut world, &good.replace("[\"#rust\"]", "[\"#gtk\"]"));
    assert_eq!(world.sent(), ["JOIN #gtk", "PART #rust"]);
    let more = "\n[[network]]\nname = \"Two\"\nhost = \"two.test\"\nnick = \"ada\"\n";
    edit(&mut world, &format!("{good}{more}"));
    assert_eq!(opens(&world), ["two.test"]);
    edit(&mut world, &good);
    let removed = Notice::NetworkRemoved { network: "Two".to_owned() };
    assert!(world.notices().contains(&&removed));
}

#[test]
fn a_mistake_in_the_file_is_shown_until_it_is_repaired() {
    let mut world = World::online();
    let path = world.folder.path().join("settings.toml");
    let good = file(&world);
    fs::write(&path, format!("{good}wrong = \n")).unwrap();
    world.effects.clear();
    world.act(|hub, _, now| hub.check_file(now));
    let line = |world: &World| {
        world.notices().into_iter().find_map(|notice| match notice {
            Notice::SettingsFile { mistake } => Some(mistake.as_ref().and_then(|wrong| wrong.line)),
            _ => None,
        })
    };
    let last = u32::try_from(good.lines().count() + 1).unwrap();
    assert_eq!(line(&world), Some(Some(last)));
    // The next start has the last good settings, and each window hears of the mistake.
    world.restart();
    assert_eq!(line(&world), Some(Some(last)));
    assert_eq!(world.networks().len(), 1);
    world.act(|hub, _, _| hub.window_closed(WINDOW));
    assert!(world.hub.follows_file(), "the user can repair it without a window");
    fs::write(&path, &good).unwrap();
    world.effects.clear();
    world.act(|hub, _, now| hub.check_file(now));
    assert_eq!(line(&world), Some(None));
    assert!(!world.hub.follows_file());
}

#[test]
fn a_report_waits_for_the_first_window() {
    let mut world = World::online();
    world.act(|hub, _, _| hub.window_closed(WINDOW));
    let report = Notice::Report { title: "A".to_owned(), text: "B".to_owned() };
    world.effects.clear();
    world.act(|hub, _, _| hub.report(report.clone()));
    assert_eq!(world.effects, []);
    for count in [1, 0] {
        world.effects.clear();
        world.request(Request::Hello { version: VERSION });
        assert_eq!(world.notices().iter().filter(|notice| ***notice == report).count(), count);
    }
}

fn opened(world: &World) -> Vec<(u16, bool)> {
    let ways = world.effects.iter().filter_map(|effect| match effect {
        Effect::Open { port, tls, .. } => Some((*port, *tls)),
        _ => None,
    });
    ways.collect()
}

fn without_encryption() -> NetworkSettings {
    NetworkSettings { port: 6667, tls: false, ..network() }
}

fn settings(world: &mut World) -> NetworkSettings {
    world.effects.clear();
    world.request(Request::Settings { network: "Test".to_owned() });
    let [Notice::Settings { settings, .. }] = world.notices()[..] else {
        panic!("{:?}", world.effects)
    };
    settings.clone()
}

#[test]
fn a_server_that_demands_encryption_gets_it_from_then_on() {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: without_encryption(), password: None });
    assert_eq!(opened(&world), [(6667, false)]);
    world.connect();
    world.effects.clear();
    world.receive(":irc.test CAP * LS :sts=duration=1000,port=7000 server-time");
    assert_eq!(opened(&world), [(7000, true)]);
    assert!(world.effects.iter().any(|effect| matches!(effect, Effect::Close { .. })));

    // Without the encrypted connection, there is none, and the reason says why.
    world.connect();
    world.lose();
    let State::Waiting { reason, .. } = world.state() else { panic!("{:?}", world.state()) };
    assert_eq!(reason, "lost. This server allows only encrypted connections");
    world.wait_for_connection();
    assert_eq!(opened(&world), [(7000, true)]);
    assert_eq!(settings(&mut world).port, 6667, "nobody has confirmed the rule yet");

    world.connect();
    world.receive(":irc.test CAP * LS :sts=duration=1000,port=7000");
    let settings = settings(&mut world);
    assert_eq!((settings.port, settings.tls), (7000, true));
    // The user cannot turn it off, and another network with this server has the same rule.
    for (name, host) in [("Test", "irc.test"), ("Other", "IRC.test.")] {
        world.effects.clear();
        let settings = NetworkSettings {
            name: name.to_owned(),
            host: host.to_owned(),
            ..without_encryption()
        };
        let request = if name == "Test" {
            Request::ChangeNetwork { network: name.to_owned(), settings, password: None }
        } else {
            Request::AddNetwork { settings, password: None }
        };
        world.request(request);
        assert_eq!(world.problems(), [format!("{host} allows only encrypted connections")]);
    }
}

#[test]
fn the_rule_of_a_server_ends_some_time_after_the_last_connection() {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    world.receive(":irc.test CAP * LS :sts=duration=1000");
    world.milliseconds += 900_000;
    world.lose();
    let path = world.folder.path().join("settings.toml");
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replace("tls = true", "tls = false").replace("6697", "6667");
    fs::write(&path, text).unwrap();
    world.milliseconds += 999_000;
    world.restart();
    assert_eq!(opened(&world), [(6697, true)], "the settings say something else");
    world.connect();
    world.lose();
    world.wait_for_connection();
    assert_eq!(opened(&world), [(6667, false)]);
}

#[test]
fn a_server_can_end_its_rule() {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    world.receive(":irc.test CAP * LS :sts=duration=1000");
    world.receive(":irc.test CAP * NEW :sts=duration=0");
    world.effects.clear();
    let request = Request::ChangeNetwork {
        network: "Test".to_owned(),
        settings: without_encryption(),
        password: None,
    };
    world.request(request);
    assert_eq!(world.problems(), [""; 0]);
    assert_eq!(opened(&world), [(6667, false)]);
}

/// The absences that a channel shows, in seconds before their lines, with those of its other lines as texts.
fn absences(world: &mut World, chat: &str) -> Vec<String> {
    world.effects.clear();
    let (network, chat) = ("Test".to_owned(), chat.to_owned());
    world.request(Request::History { network, chat, before: None, limit: 100 });
    let [Notice::History { lines, .. }] = world.notices()[..] else {
        panic!("{:?}", world.effects)
    };
    let text = |line: &Line| match &line.kind {
        Kind::Absence { since, is_one } => {
            let seconds = (line.time - since) / 1000;
            if *is_one { format!("{seconds} s") } else { format!("{seconds} s in parts") }
        }
        Kind::Join => format!("{} joined", line.nick),
        _ => line.text.clone(),
    };
    lines.iter().map(text).collect()
}

/// The connection ends, and the next one begins after this time.
fn be_away(world: &mut World, seconds: u64) {
    world.lose();
    world.milliseconds += seconds * 1000;
    world.act(|hub, _, now| hub.tick(now));
    world.accept();
}

#[test]
fn a_channel_shows_when_the_user_was_offline() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :one");
    // The server wrote last three seconds before Halfop notices the end.
    world.milliseconds += 3000;
    be_away(&mut world, 600);
    assert_eq!(absences(&mut world, "#rust"), ["ada joined", "one", "603 s"]);
    // Nothing happened in between, so one line is enough.
    world.milliseconds += 100_000;
    world.receive(":irc.test PONG irc.test :halfop");
    be_away(&mut world, 300);
    let removed = world.notices().iter().any(|notice| matches!(notice, Notice::LineRemoved { .. }));
    assert!(removed);
    assert_eq!(absences(&mut world, "#rust"), ["ada joined", "one", "1003 s in parts"]);
    world.receive(":ben!b@test PRIVMSG #rust :two");
    be_away(&mut world, 90);
    let lines = ["ada joined", "one", "1003 s in parts", "two", "90 s"];
    assert_eq!(absences(&mut world, "#rust"), lines);
    // A short absence is not worth a line.
    be_away(&mut world, 30);
    assert_eq!(absences(&mut world, "#rust")[5..], ["ada joined"]);
}

#[test]
fn a_crash_leaves_a_line_even_after_a_short_absence() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :one");
    world.receive(":ben!b@test PRIVMSG ada :a word");
    world.milliseconds += 5000;
    world.restart();
    world.accept();
    assert_eq!(absences(&mut world, "#rust"), ["ada joined", "one", "5 s"]);
    assert_eq!(absences(&mut world, "ben"), ["a word"], "ben knows that ada was not there");
}

#[test]
fn an_absence_starts_at_the_end_of_halfop() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :one");
    world.milliseconds += 50_000;
    world.request(Request::Quit);
    world.milliseconds += 8 * 3600 * 1000;
    world.restart();
    world.accept();
    // A channel that the user left has no absence.
    let (network, channel) = ("Test".to_owned(), "#gtk".to_owned());
    world.request(Request::Join { network, channel, password: None });
    world.receive(":ada!a@test JOIN #gtk");
    assert_eq!(absences(&mut world, "#rust"), ["ada joined", "one", "28800 s"]);
    assert_eq!(absences(&mut world, "#gtk"), ["ada joined"]);
}

#[test]
fn the_channels_that_the_user_read_last_come_first() {
    let mut world = World::empty();
    let channels = ["#rust", "#gtk", "#irc"].map(str::to_owned).to_vec();
    world.request(Request::AddNetwork {
        settings: NetworkSettings { channels, ..network() },
        password: None,
    });
    world.accept();
    for channel in ["#rust", "#gtk", "#irc"] {
        world.receive(&format!(":ada!a@test JOIN {channel}"));
        world.receive(&format!(":ben!b@test PRIVMSG {channel} :hello {channel}"));
    }
    for channel in ["#rust", "#gtk"] {
        let line = world.line(channel, &format!("hello {channel}"));
        let (network, chat) = ("Test".to_owned(), channel.to_owned());
        world.request(Request::Seen { network, chat, line });
    }
    world.restart();
    world.accept();
    let joins = world.effects.iter().find_map(|effect| match effect {
        Effect::Send { bytes, .. } if bytes.starts_with(b"JOIN") => {
            String::from_utf8(bytes.clone()).ok()
        }
        _ => None,
    });
    assert_eq!(joins.unwrap(), "JOIN #gtk,#rust,#irc\r\n");
}

/// The first letters of the states of all networks: online, connecting, waiting or offline.
fn states(world: &mut World) -> String {
    world.effects.clear();
    world.request(Request::Hello { version: VERSION });
    let letter = |network: &Network| match network.state {
        State::Offline => '-',
        State::Connecting => 'c',
        State::Online => 'o',
        State::Waiting { .. } => 'w',
        State::Refused { .. } => 'r',
    };
    world.networks().iter().map(letter).collect()
}

#[test]
fn all_networks_go_offline_and_return_together() {
    let mut world = World::online();
    for name in ["Left", "Paused", "Trying"] {
        let settings = NetworkSettings { name: name.to_owned(), ..network() };
        world.request(Request::AddNetwork { settings, password: None });
    }
    let until = Some(world.now().time.as_second() + 60);
    world.request(Request::Disconnect { network: "Left".to_owned(), until: None });
    world.request(Request::Disconnect { network: "Paused".to_owned(), until });
    assert_eq!(states(&mut world), "o--c");
    world.request(Request::GoOffline);
    assert_eq!(states(&mut world), "----");
    assert!(world.networks().iter().all(|network| network.offline_until.is_none()));
    world.wait(100);
    world.restart();
    assert_eq!(states(&mut world), "----", "the next login changes nothing");
    world.request(Request::GoOnline);
    assert_eq!(states(&mut world), "c-cc");
    for name in ["Test", "Paused", "Trying"] {
        world.request(Request::Disconnect { network: name.to_owned(), until: None });
    }
    world.request(Request::GoOnline);
    assert_eq!(states(&mut world), "cccc", "nothing else is left to do");
}

#[test]
fn an_answer_of_the_user_is_kept_unless_the_file_has_a_mistake() {
    let mut world = World::online();
    let last = |world: &mut World| {
        let preferences = |notice: &Notice| match notice {
            Notice::Preferences { preferences } => Some(preferences.clone()),
            _ => None,
        };
        let last = world.notices().into_iter().filter_map(preferences).next_back();
        world.effects.clear();
        last
    };
    let quits = Preferences {
        window: WindowSettings { when_closed: Some(WhenClosed::Quit) },
        ..Preferences::default()
    };
    world.request(Request::ChangePreferences { preferences: quits.clone() });
    assert_eq!(last(&mut world), Some(quits.clone()));
    world.restart();
    assert_eq!(world.networks().len(), 1);
    assert_eq!(last(&mut world), Some(quits.clone()), "a new window hears of it");

    let path = world.folder.path().join("settings.toml");
    let good = fs::read_to_string(&path).unwrap();
    fs::write(&path, format!("{good}wrong = \n")).unwrap();
    world.act(|hub, _, now| hub.check_file(now));
    world.effects.clear();
    world.request(Request::ChangePreferences { preferences: Preferences::default() });
    let is_problem = |notice: &&Notice| matches!(notice, Notice::Problem { .. });
    assert!(world.notices().iter().any(is_problem));
    assert_eq!(last(&mut world), Some(quits));
}

fn keyword(text: &str) -> Keyword {
    Keyword { text: text.to_owned(), ..Keyword::default() }
}

fn prefer(world: &mut World, change: impl FnOnce(&mut Preferences)) {
    let mut preferences = Preferences::default();
    change(&mut preferences);
    world.request(Request::ChangePreferences { preferences });
}

#[test]
fn a_keyword_counts_as_a_mention() {
    let mut world = World::online();
    prefer(&mut world, |preferences| {
        let here = Keyword { network: Some(name()), ..keyword("mesa") };
        preferences.notifications.keywords = vec![keyword("bz#[0-9]+"), here];
    });
    world.receive(":ben!b@test PRIVMSG #rust :bz#1 is not a word");
    assert_eq!(world.chat("#rust").mentions, 0);
    world.receive(":ben!b@test PRIVMSG #rust :the new \u{2}Mesa\u{2} is out");
    assert_eq!(world.chat("#rust").mentions, 1);
    let settings = NetworkSettings { name: "Chat".to_owned(), ..network() };
    world.request(change(settings, None));
    assert!(file(&world).contains(r#"network = "Chat""#), "{}", file(&world));
    world.receive(":ben!b@test PRIVMSG #rust :mesa again");
    assert_eq!(world.chat("#rust").mentions, 2, "the keyword follows its network");
}

#[test]
fn a_pattern_with_a_mistake_stops_at_the_file() {
    let mut world = World::online();
    let wrong = Keyword { is_pattern: true, ..keyword("[0-9") };
    prefer(&mut world, |preferences| preferences.notifications.keywords = vec![wrong]);
    assert!(world.problems()[0].contains("pattern"), "{:?}", world.problems());
    assert!(!file(&world).contains("[0-9"));
}

#[test]
fn the_user_decides_about_the_login_and_the_last_message() {
    let mut world = World::online();
    prefer(&mut world, |preferences| {
        preferences.connections.start_at_login = false;
        preferences.privacy.quit_text = Some("off to lunch".to_owned());
    });
    assert!(world.effects.contains(&Effect::StartAtLogin { is_on: false }));
    world.effects.clear();
    prefer(&mut world, |preferences| {
        preferences.privacy.quit_text = Some("off to lunch".to_owned());
    });
    assert_eq!(world.effects[0], Effect::StartAtLogin { is_on: true });
    world.request(Request::Quit);
    assert_eq!(world.sent().last().unwrap(), "QUIT :off to lunch");
}

/// What the server heard about the user since the last look.
fn presence(world: &mut World) -> Vec<String> {
    let sent = world.sent().into_iter().filter(|line| line.starts_with("AWAY")).collect();
    world.effects.clear();
    sent
}

fn be_present(world: &mut World, is_present: bool) {
    world.act(|hub, _, now| hub.set_present(is_present, now));
}

#[test]
fn the_user_is_away_while_the_screen_is_locked() {
    let mut world = World::online();
    be_present(&mut world, false);
    assert_eq!(presence(&mut world), ["AWAY Away"]);
    be_present(&mut world, false);
    assert_eq!(presence(&mut world), [""; 0], "the server knows it");
    be_present(&mut world, true);
    assert_eq!(presence(&mut world), ["AWAY"]);

    prefer(&mut world, |preferences| preferences.privacy.away_text = Some("At lunch".to_owned()));
    be_present(&mut world, false);
    assert_eq!(presence(&mut world), ["AWAY :At lunch"]);
    prefer(&mut world, |preferences| preferences.privacy.away_when_locked = false);
    assert_eq!(presence(&mut world), ["AWAY"], "the user changed the file from elsewhere");
}

#[test]
fn the_screen_does_not_undo_what_the_user_typed() {
    let mut world = World::online();
    world.say("#rust", "/away in a meeting");
    assert_eq!(presence(&mut world), ["AWAY :in a meeting"]);
    be_present(&mut world, false);
    be_present(&mut world, true);
    assert_eq!(presence(&mut world), [""; 0]);
    world.say("#rust", "/back");
    assert_eq!(presence(&mut world), ["AWAY"]);
    be_present(&mut world, false);
    assert_eq!(presence(&mut world), ["AWAY Away"], "the screen decides again");
}

#[test]
fn the_settings_of_a_chat_follow_its_network_until_that_is_gone() {
    let mut world = World::online();
    prefer(&mut world, |preferences| {
        preferences.chat_mut("Test", "#rust").monospace = Some(true);
        preferences.chat_mut("Other", "#rust").monospace = Some(true);
    });
    let settings = NetworkSettings { name: "Chat".to_owned(), ..network() };
    world.request(change(settings, None));
    let chats = |world: &World| file(world).split("[[chat]]").skip(1).count();
    assert!(file(&world).contains("[[chat]]\nnetwork = \"Chat\""), "{}", file(&world));
    assert_eq!(chats(&world), 2);
    world.request(Request::RemoveNetwork { network: "Chat".to_owned(), deletes_history: false });
    assert!(!file(&world).contains("Chat"), "{}", file(&world));
    assert_eq!(chats(&world), 1);
}
