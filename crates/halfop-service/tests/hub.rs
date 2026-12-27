#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Cause, Kind, Line, NetworkSettings, Notice, Password, Request, State, VERSION};
use halfop_service::hub::{ConnectionId, Effect, WindowId};
use world::{WINDOW, World, network};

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
    assert_eq!(world.state(), &State::Refused { reason, cause: Cause::Login });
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
    let [
        Notice::Hello { .. },
        Notice::Preferences { .. },
        Notice::Networks { networks },
        Notice::Ignored { .. },
        Notice::Room { .. },
        Notice::Saved { count: 0 },
    ] = world.notices()[..]
    else {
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
    assert!(world.sent().contains(&"JOIN #rust,#gtk".to_owned()));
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
    assert!((5..=6).contains(&pauses[0]), "{pauses:?}");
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
    assert!(world.wait_for_connection() <= 6);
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
fn a_computer_that_goes_to_sleep_says_goodbye_and_returns() {
    let mut world = World::online();
    world.effects.clear();
    world.act(|hub, _, now| hub.sleep(now));
    assert_eq!(world.sent(), ["QUIT"]);
    let close = Effect::Close { connection: world.connection };
    assert!(world.effects.contains(&close));
    assert!(matches!(world.state(), State::Waiting { .. }));
    // The hours of the sleep are not in the clock for pauses.
    world.effects.clear();
    world.act(|hub, _, now| hub.wake(now));
    world.accept();
    assert!(world.sent().contains(&"JOIN #rust".to_owned()));

    // The user keeps a network offline over the night.
    world.request(Request::Disconnect { network: "Test".to_owned(), until: None });
    world.effects.clear();
    world.act(|hub, _, now| hub.sleep(now));
    world.act(|hub, _, now| hub.wake(now));
    assert_eq!(world.effects, []);
}

#[test]
fn a_computer_that_does_not_sleep_after_all_connects_again() {
    let mut world = World::online();
    world.act(|hub, _, now| hub.sleep(now));
    assert!(world.wait_for_connection() <= 31);
}

#[test]
fn an_unsent_message_never_goes_out_after_a_sleep() {
    let mut world = World::online();
    world.lose();
    world.say("#rust", "good night");
    world.act(|hub, _, now| hub.sleep(now));
    world.act(|hub, _, now| hub.wake(now));
    world.effects.clear();
    world.accept();
    assert!(!world.sent().iter().any(|line| line.contains("good night")));
    assert_eq!(world.own_lines("#rust"), ["f (The computer went to sleep) good night"]);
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
    world.say("#rust", "/msg a,b hello");
    world.say("#rust", "/msg = hello");
    world.say("#rust", "/msg :ben hello");
    world.say("#rust", "/etc/fstab has an error");
    assert_eq!(world.sent(), [""; 0]);
    let texts: Vec<_> = world.returned().into_iter().map(|(text, _)| text).collect();
    let expected = [
        "/jion #gtk",
        "hello",
        "hello",
        "/nick 1ada",
        "/msg a,b hello",
        "/msg = hello",
        "/msg :ben hello",
        "/etc/fstab has an error",
    ];
    assert_eq!(texts, expected, "the user gets each text back");
    world.request(Request::Disconnect { network: "Test".to_owned(), until: None });
    world.effects.clear();
    world.say("#rust", "hello");
    world.say("#rust", "/topic a new one");
    let reasons = [
        ("hello", "Not sent, because the network is not connected"),
        ("/topic a new one", "This works only while the network is connected"),
    ];
    assert_eq!(world.returned(), reasons);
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
    world.request(Request::RemoveNetwork { network: "Test".to_owned(), deletes_history: false });
    assert_eq!(world.sent(), ["QUIT"]);
    for effect in
        [Effect::Close { connection: world.connection }, Effect::StartAtLogin { is_on: false }]
    {
        assert!(world.effects.contains(&effect), "{effect:?}");
    }
    world.restart();
    assert!(matches!(world.notices()[2], Notice::Networks { networks } if networks.is_empty()));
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

/// The chats that the background part opened in a window.
fn opened(world: &World) -> Vec<(WindowId, &str)> {
    let effects = world.effects.iter().filter_map(|effect| match effect {
        Effect::Notice { to: Some(window), notice: Notice::Open { chat, .. } } => {
            Some((*window, chat.as_str()))
        }
        _ => None,
    });
    effects.collect()
}

fn join(channel: &str) -> Request {
    Request::Join { network: "Test".to_owned(), channel: channel.to_owned(), password: None }
}

#[test]
fn a_new_network_opens_its_page_and_then_its_first_channel() {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    assert_eq!(opened(&world), [(WINDOW, "")]);
    world.accept();
    assert_eq!(opened(&world), [(WINDOW, ""), (WINDOW, "#rust")]);

    // The window reads the page of the network while it waits.
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    let (network, chat) = ("Test".to_owned(), String::new());
    world.request(Request::History { network, chat, before: None, limit: 10 });
    world.accept();
    assert_eq!(opened(&world).last(), Some(&(WINDOW, "#rust")));
}

#[test]
fn a_joined_channel_opens_only_in_the_window_that_asked() {
    let mut world = World::online();
    world.request(join("#gtk"));
    assert_eq!(opened(&world), []);
    world.receive(":ada!a@test JOIN #GTK");
    assert_eq!(opened(&world), [(WINDOW, "#GTK")]);

    world.effects.clear();
    world.receive(":ada!a@test JOIN #qt");
    assert_eq!(opened(&world), []);
    // The user is already there.
    world.request(join("#gtk"));
    assert_eq!(opened(&world), [(WINDOW, "#GTK")]);
}

#[test]
fn a_channel_does_not_open_after_the_user_moved_on() {
    let mut world = World::online();
    world.request(join("#gtk"));
    world.history("#rust");
    world.receive(":ada!a@test JOIN #gtk");
    assert_eq!(opened(&world), []);

    world.request(join("#qt"));
    world.receive(":irc.test 473 ada #qt :Cannot join channel (+i)");
    world.receive(":ada!a@test JOIN #qt");
    assert_eq!(opened(&world), []);

    world.request(join("#kde"));
    world.act(|hub, _, _| hub.window_closed(WINDOW));
    world.receive(":ada!a@test JOIN #kde");
    assert_eq!(opened(&world), []);
}

#[test]
fn a_greeting_of_a_service_goes_to_its_channel() {
    let mut world = World::online();
    world.receive(":ChanServ!s@services.test NOTICE ada :[#Rust] Welcome to #Rust, ada");
    world.receive(":ChanServ!s@services.test NOTICE ada :[#other] Welcome");
    world.receive(":NickServ!s@services.test NOTICE ada :This nick is registered");
    let chats = world.notices().into_iter().filter_map(|notice| match notice {
        Notice::Line { chat, line, .. } => Some((chat.as_str(), &line.kind)),
        _ => None,
    });
    let expected = [("#rust", &Kind::Service), ("", &Kind::Service), ("", &Kind::Service)];
    assert_eq!(chats.collect::<Vec<_>>(), expected);
    let has_new = world.notices().iter().any(|notice| matches!(notice, Notice::Chat { .. }));
    assert!(!has_new, "neither a new chat nor an unread one");
    assert_eq!(world.history("#rust"), ["ada ", "ChanServ Welcome to #Rust, ada"]);
    let page = ["ChanServ [#other] Welcome", "NickServ This nick is registered"];
    assert!(world.history("").ends_with(&page.map(str::to_owned)));
}

#[test]
fn the_answer_of_a_service_goes_to_the_chat_of_the_command() {
    let mut world = World::online();
    world.say("#rust", "/msg nickserv identify secret");
    assert_eq!(world.sent(), ["PRIVMSG nickserv :identify secret"]);
    world.receive(":NickServ!s@services.test NOTICE ada :You are now identified");
    world.receive(":ChanServ!s@services.test NOTICE ada :of another service");
    world.milliseconds += 61_000;
    world.receive(":NickServ!s@services.test NOTICE ada :much later");
    let talk = ["ada ", "ada /msg nickserv identify …", "NickServ You are now identified"];
    assert_eq!(world.history("#rust"), talk);
    let page = ["ChanServ of another service", "NickServ much later"];
    assert!(world.history("").ends_with(&page.map(str::to_owned)));
}

#[test]
fn a_service_speaks_in_a_channel_like_a_person() {
    let mut world = World::online();
    world.receive(":ChanServ!s@services.test PRIVMSG #rust :hello");
    world.receive(":ChanServ!s@services.test NOTICE #rust :ben set the mode");
    assert_eq!(world.chat("#rust").unread, 1, "only the message is unread");
    let talk = ["ada ", "ChanServ hello", "ChanServ ben set the mode"];
    assert_eq!(world.history("#rust"), talk);
}

#[test]
fn a_joined_channel_opens_in_each_spelling() {
    let mut world = World::online();
    world.receive(":ada!a@test PART #rust");
    world.effects.clear();
    world.request(join("Rust"));
    world.receive(":ada!a@test JOIN #Rust");
    assert_eq!(opened(&world), [(WINDOW, "#rust")]);
}

#[test]
fn a_forwarded_channel_opens_in_place_of_the_wanted_one() {
    let mut world = World::online();
    world.request(join("c++"));
    world.receive(":irc.test 470 ada #c++ ##c++ :Forwarding to another channel");
    world.receive(":ada!a@test JOIN ##c++");
    assert_eq!(opened(&world), [(WINDOW, "##c++")]);
    assert_eq!(world.problems(), ["#c++ leads to ##c++ on this network"]);
}

#[test]
fn a_message_without_anything_to_see_is_no_message() {
    let mut world = World::online();
    world.effects.clear();
    for text in ["", "   ", "\u{2}\u{2}", "\u{3}04 \u{3}", "\u{200b}", "\u{1}ACTION \u{1}"] {
        world.receive(&format!(":ben!b@test PRIVMSG #rust :{text}"));
        world.receive(&format!(":ben!b@test PRIVMSG ada :{text}"));
    }
    assert!(world.notices().is_empty(), "{:?}", world.notices());
    let is_dot = |notice: &&Notice| matches!(notice, Notice::Line { line, .. } if line.text == ".");
    world.receive(":ben!b@test PRIVMSG #rust :.");
    assert_eq!(world.notices().into_iter().filter(is_dot).count(), 1);
}

#[test]
fn a_hit_opens_its_chat_with_the_lines_around_it() {
    let mut world = World::online();
    for number in 1..=9 {
        world.receive(&format!(":ben!b@test PRIVMSG ada :message {number}"));
    }
    let (network, chat) = ("Test".to_owned(), "ben".to_owned());
    let fifth = world.line("ben", "message 5");
    world.request(Request::Close { network: network.clone(), chat: chat.clone() });
    world.effects.clear();
    let around =
        |line| Request::Around { network: network.clone(), chat: chat.clone(), line, limit: 4 };
    world.request(around(fifth));
    let texts = |lines: &[Line]| lines.iter().map(|line| line.text.clone()).collect::<Vec<_>>();
    let last = match world.notices()[..] {
        [Notice::Chat { chat, .. }, Notice::Around { lines, has_older, has_newer, .. }] => {
            assert_eq!(chat.name, "ben");
            let numbers = texts(lines);
            assert_eq!(numbers, ["message 3", "message 4", "message 5", "message 6", "message 7"]);
            assert!(*has_older && *has_newer);
            lines[4].position()
        }
        ref other => panic!("{other:?}"),
    };
    world.effects.clear();
    let newer =
        Request::Newer { network: network.clone(), chat: chat.clone(), after: last, limit: 5 };
    world.request(newer);
    match world.notices()[..] {
        [Notice::Newer { lines, has_newer: false, .. }] => {
            assert_eq!(texts(lines), ["message 8", "message 9"]);
        }
        ref other => panic!("{other:?}"),
    }
    world.effects.clear();
    // Someone deleted the line in the meantime.
    world.request(around(999));
    assert!(matches!(world.notices()[..], [Notice::Around { lines, .. }] if lines.is_empty()));
}
