#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use std::time::Duration;

use halfop_link::{NetworkSettings, Notice, Password, Preferences, Request, State, VERSION};
use halfop_service::hub::{ConnectionId, Effect, WindowId};
use halfop_service::notifications::{Change, Click, Notification, Subject};
use world::{WINDOW, World, network};

const MINUTE: u64 = 60_000;

fn subject(chat: &str) -> Subject {
    Subject { network: "Test".to_owned(), chat: chat.to_owned() }
}

/// Lets time pass, in steps as the runtime does it.
fn wait(world: &mut World, milliseconds: u64) {
    let end = world.milliseconds + milliseconds;
    while let Some(next) = world.hub.next_tick() {
        let next = u64::try_from(next.saturating_duration_since(world.now().at).as_millis());
        let next = world.milliseconds + next.unwrap().max(1);
        if next > end {
            break;
        }
        world.milliseconds = next;
        world.act(|hub, _, now| hub.tick(now));
    }
    world.milliseconds = end;
    world.act(|hub, _, now| hub.tick(now));
}

/// What happened to the notifications since the last look, in one line for each change.
fn changes(world: &mut World) -> Vec<String> {
    let effects = std::mem::take(&mut world.effects);
    let changes = effects.into_iter().filter_map(|effect| match effect {
        Effect::Notification(Change::Show(_, Notification { title, body, .. })) => {
            Some(format!("{title}: {body}"))
        }
        Effect::Notification(Change::Remove(subject)) => Some(format!("removed {}", subject.chat)),
        _ => None,
    });
    changes.collect()
}

/// The number of the newest line in a chat.
fn last_line(world: &mut World, chat: &str) -> i64 {
    let (network, chat) = ("Test".to_owned(), chat.to_owned());
    world.request(Request::History { network, chat, before: None, limit: 1 });
    match world.notices().last() {
        Some(Notice::History { lines, .. }) => lines[0].id,
        _ => panic!("{:?}", world.effects),
    }
}

fn see(world: &mut World, chat: &str, line: i64) {
    let (network, chat) = ("Test".to_owned(), chat.to_owned());
    world.request(Request::Seen { network, chat, line });
}

fn click(world: &mut World, chat: &str, click: Click) {
    world.act(|hub, _, now| hub.clicked(subject(chat), click, now));
}

fn window_ends(world: &mut World, seconds: u64, has_crashed: bool) {
    world.act(|hub, _, now| {
        hub.window_closed(WINDOW);
        hub.window_ended(Duration::from_secs(seconds), has_crashed, now);
    });
}

/// Opens the window, and says whether it opens without a chat.
fn window_opens(world: &mut World) -> bool {
    world.request(Request::Hello { version: VERSION });
    let hello = world.notices().into_iter().rev().find_map(|notice| match notice {
        Notice::Hello { crashes_often, .. } => Some(*crashes_often),
        _ => None,
    });
    hello.unwrap()
}

fn mention(world: &mut World) {
    world.receive(":ben!b@test PRIVMSG #rust :ada: hello");
}

#[test]
fn a_mention_notifies_and_the_next_one_replaces_it() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :ada: are you there?");
    wait(&mut world, 900);
    assert_eq!(changes(&mut world), [""; 0], "a window can still report that the user sees it");
    wait(&mut world, 200);
    assert_eq!(changes(&mut world), ["ben in #rust: ada: are you there?"]);
    world.receive(":cleo!c@test PRIVMSG #Rust :yes, ada is");
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), ["cleo in #rust (2): yes, ada is"]);
}

#[test]
fn messages_in_the_same_moment_make_one_notification() {
    let mut world = World::online();
    world.knows(&["ben"]);
    for text in ["one", "two", "three"] {
        world.receive(&format!(":ben!b@test PRIVMSG ada :{text}"));
        wait(&mut world, 300);
    }
    wait(&mut world, 5000);
    assert_eq!(changes(&mut world), ["ben (3): three"]);
}

#[test]
fn each_chat_has_its_own_notification() {
    let mut world = World::online();
    world.knows(&["ben", "cleo"]);
    mention(&mut world);
    world.receive(":ben!b@test PRIVMSG ada :a word");
    world.receive(":cleo!c@test PRIVMSG ada :\u{1}ACTION waves\u{1}");
    wait(&mut world, 1000);
    let expected = ["ben in #rust: ada: hello", "ben: a word", "cleo: cleo waves"];
    assert_eq!(changes(&mut world), expected);
}

#[test]
fn only_a_message_for_the_user_notifies() {
    let mut world = World::online();
    for line in [
        ":ben!b@test PRIVMSG #rust :hello all",
        ":ada!a@test PRIVMSG #rust :ada is my name",
        ":cleo!c@test JOIN #rust",
        ":ben!b@test TOPIC #rust :ask ada",
        ":irc.test NOTICE ada :ada, welcome",
        ":NickServ!s@services.test NOTICE ada :ada is registered",
        ":ChanServ!s@services.test NOTICE #rust :ada has the mode",
    ] {
        world.receive(line);
    }
    world.say("ben", "hi");
    wait(&mut world, 5000);
    assert_eq!(changes(&mut world), [""; 0]);
}

#[test]
fn a_chat_that_the_user_reads_never_notifies() {
    let mut world = World::online();
    mention(&mut world);
    wait(&mut world, 100);
    let line = last_line(&mut world, "#rust");
    see(&mut world, "#rust", line);
    wait(&mut world, 5000);
    assert_eq!(changes(&mut world), [""; 0]);
}

#[test]
fn a_notification_disappears_when_the_chat_is_read() {
    let mut world = World::online();
    mention(&mut world);
    wait(&mut world, 1000);
    world.receive(":ben!b@test PRIVMSG #rust :hello all");
    let line = last_line(&mut world, "#rust");
    changes(&mut world);
    see(&mut world, "#rust", line - 2);
    assert_eq!(changes(&mut world), [""; 0], "the mention is still unread");
    see(&mut world, "#rust", line);
    assert_eq!(changes(&mut world), ["removed #rust"]);
    mention(&mut world);
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), ["ben in #rust: ada: hello"], "the count starts again");
}

#[test]
fn a_message_after_the_seen_one_still_notifies() {
    let mut world = World::online();
    world.knows(&["ben"]);
    world.receive(":ben!b@test PRIVMSG ada :one");
    let line = last_line(&mut world, "ben");
    world.receive(":ben!b@test PRIVMSG ada :two");
    see(&mut world, "ben", line);
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), ["ben: two"]);
}

#[test]
fn mark_as_read_works_without_a_window() {
    let mut world = World::online();
    mention(&mut world);
    wait(&mut world, 1000);
    world.receive(":ben!b@test PRIVMSG #rust :hello all");
    click(&mut world, "#rust", Click::MarkAsRead);
    assert_eq!((world.chat("#rust").unread, world.chat("#rust").mentions), (0, 0));
    changes(&mut world);

    // The user has not seen a message that came at the same moment as the click.
    mention(&mut world);
    wait(&mut world, 1000);
    world.receive(":ben!b@test PRIVMSG #rust :ada, one more");
    click(&mut world, "#rust", Click::MarkAsRead);
    assert_eq!(world.chat("#rust").mentions, 1);
    changes(&mut world);
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), ["ben in #rust: ada, one more"]);
}

#[test]
fn a_muted_chat_is_silent_for_an_hour_and_also_after_a_restart() {
    let mut world = World::online();
    world.knows(&["ben"]);
    mention(&mut world);
    wait(&mut world, 1000);
    mention(&mut world);
    changes(&mut world);
    click(&mut world, "#rust", Click::Mute);
    assert_eq!(changes(&mut world), ["removed #rust"]);
    mention(&mut world);
    world.receive(":ben!b@test PRIVMSG ada :a word");
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), ["ben: a word"], "only the one chat is silent");

    world.restart();
    world.accept();
    world.milliseconds += 58 * MINUTE;
    mention(&mut world);
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), [""; 0]);
    world.milliseconds += 2 * MINUTE;
    mention(&mut world);
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), ["ben in #rust (5): ada: hello"]);
}

#[test]
fn a_click_opens_the_chat_at_the_message() {
    let mut world = World::online();
    mention(&mut world);
    let line = last_line(&mut world, "#rust");
    wait(&mut world, 1000);
    world.receive(":ben!b@test PRIVMSG #rust :hello all");
    world.effects.clear();
    let token = Some("token".to_owned());
    click(&mut world, "#rust", Click::Open { token: token.clone() });
    let open = Effect::OpenWindow { subject: subject("#rust"), line: Some(line), token };
    assert_eq!(world.effects, [open]);
}

#[test]
fn old_history_never_notifies() {
    let mut world = World::online();
    world.knows(&["ben"]);
    world.milliseconds += 10 * MINUTE;
    world.lose();
    wait(&mut world, MINUTE);
    world.accept();
    let time = |world: &World, before: i64| {
        let time = world.now().time.as_millisecond() - before;
        jiff::Timestamp::from_millisecond(time).unwrap().to_string()
    };
    world.receive(":irc.test BATCH +1 chathistory #rust");
    let new = time(&world, 0);
    world.receive(&format!("@batch=1;time={new} :ben!b@test PRIVMSG #rust :ada: in a batch"));
    world.receive(":irc.test BATCH -1");
    let old = time(&world, 90_000);
    world.receive(&format!("@time={old} :ben!b@test PRIVMSG ada :from a bouncer"));
    wait(&mut world, 5000);
    assert_eq!(changes(&mut world), [""; 0]);

    let late = time(&world, 4000);
    world.receive(&format!("@time={late} :ben!b@test PRIVMSG ada :a slow server"));
    wait(&mut world, 1000);
    assert_eq!(changes(&mut world), ["ben (2): a slow server"]);
}

#[test]
fn the_settings_hide_the_text_and_turn_the_sound_on() {
    let mut world = World::online();
    world.knows(&["cleo"]);
    let sound = |world: &World| {
        world.effects.iter().find_map(|effect| match effect {
            Effect::Notification(Change::Show(_, notification)) => Some(notification.has_sound),
            _ => None,
        })
    };
    mention(&mut world);
    wait(&mut world, 1000);
    assert_eq!(sound(&world), Some(false));

    let path = world.folder.path().join("settings.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{text}\n[notifications]\nshow-text = false\nsound = true\n"))
        .unwrap();
    world.restart();
    world.accept();
    mention(&mut world);
    world.receive(":cleo!c@test PRIVMSG ada :a secret");
    wait(&mut world, 1000);
    assert_eq!(sound(&world), Some(true));
    assert_eq!(changes(&mut world), ["ben in #rust (2): ", "cleo: "]);
}

/// Lets time pass while the server refuses each connection.
fn fail(world: &mut World, milliseconds: u64) {
    for _ in 0..milliseconds / 1000 {
        wait(world, 1000);
        let opened = world.effects.iter().rev().find_map(|effect| match effect {
            Effect::Open { connection, .. } => Some(*connection),
            _ => None,
        });
        if let Some(connection) = opened.filter(|opened| *opened != world.connection) {
            world.connection = connection;
            world.lose();
        }
    }
}

#[test]
fn a_network_that_stays_unreachable_notifies_once() {
    let mut world = World::online();
    world.lose();
    fail(&mut world, 4 * MINUTE);
    assert_eq!(changes(&mut world), [""; 0]);
    fail(&mut world, 60 * MINUTE);
    assert_eq!(changes(&mut world), ["Test is unreachable: lost. Halfop keeps trying."]);
    world.wait_for_connection();
    world.accept();
    assert_eq!(changes(&mut world), ["removed "]);
}

#[test]
fn a_computer_without_a_network_says_nothing() {
    let mut world = World::online();
    world.lose();
    fail(&mut world, 3 * MINUTE);
    world.act(|hub, _, now| hub.set_online(false, now));
    fail(&mut world, 60 * MINUTE);
    assert_eq!(changes(&mut world), [""; 0]);
    world.act(|hub, _, now| hub.set_online(true, now));
    fail(&mut world, 4 * MINUTE);
    assert_eq!(changes(&mut world), [""; 0], "the network gets its five minutes again");
    // The computer slept, so the pause was not the fault of the network.
    world.act(|hub, _, now| hub.wake(now));
    fail(&mut world, 4 * MINUTE);
    assert_eq!(changes(&mut world), [""; 0]);
    fail(&mut world, 2 * MINUTE);
    assert_eq!(changes(&mut world).len(), 1);
}

#[test]
fn a_network_that_the_user_disconnects_is_not_unreachable() {
    let mut world = World::online();
    world.lose();
    fail(&mut world, MINUTE);
    world.request(Request::Disconnect { network: "Test".to_owned(), until: None });
    wait(&mut world, 10 * MINUTE);
    assert_eq!(changes(&mut world), [""; 0]);
}

/// A network with a login that the server refuses.
fn refused() -> World {
    let mut world = World::empty();
    let settings = NetworkSettings { account: Some("ada".to_owned()), ..network() };
    world.request(Request::AddNetwork { settings, password: None });
    refuse(&mut world);
    world
}

/// The newest connection that needs a password.
fn login(world: &World) -> ConnectionId {
    let mut logins = world.effects.iter().filter_map(|effect| match effect {
        Effect::LoadPassword { connection, .. } => Some(*connection),
        _ => None,
    });
    logins.next_back().unwrap()
}

fn refuse(world: &mut World) {
    let load = login(world);
    let password = Password("wrong".to_owned());
    world.act(|hub, _, now| hub.password(load, Ok(Some(password)), now));
    world.connect();
    world.receive(":irc.test CAP * LS :sasl");
    world.receive(":irc.test CAP * ACK :sasl");
    world.receive(":irc.test 904 ada :Invalid password");
    assert!(matches!(world.state(), State::Refused { .. }));
    wait(world, 0);
}

#[test]
fn a_refused_login_notifies_until_the_user_acts() {
    let mut world = refused();
    assert_eq!(changes(&mut world), [""; 0], "the window that asked shows the answer");
    world.restart();
    refuse(&mut world);
    assert_eq!(changes(&mut world), ["Cannot log in to Test: Invalid password"]);
    wait(&mut world, 60 * MINUTE);
    assert_eq!(changes(&mut world), [""; 0]);
    click(&mut world, "", Click::Open { token: None });
    let open = Effect::OpenWindow { subject: subject(""), line: None, token: None };
    assert_eq!(world.effects, [open]);
    world.request(Request::Connect { network: "Test".to_owned() });
    world.connection = login(&world);
    assert_eq!(changes(&mut world), ["removed "]);

    // After a lost connection, the user no longer waits for an answer.
    world.lose();
    wait(&mut world, 5000);
    refuse(&mut world);
    assert_eq!(changes(&mut world), ["Cannot log in to Test: Invalid password"]);

    // The user closed the window before the answer came.
    world.request(Request::Disconnect { network: "Test".to_owned(), until: None });
    world.request(Request::Connect { network: "Test".to_owned() });
    world.act(|hub, _, _| hub.window_closed(WINDOW));
    refuse(&mut world);
    let expected = ["removed ", "Cannot log in to Test: Invalid password"];
    assert_eq!(changes(&mut world), expected);
}

/// A network that takes logins only through `NickServ`, which does not answer.
fn unanswered() -> World {
    let mut world = World::empty();
    let settings = NetworkSettings {
        account: Some("ada".to_owned()),
        host: "irc.oftc.net".to_owned(),
        ..network()
    };
    world.request(Request::AddNetwork { settings, password: None });
    let load = login(&world);
    let password = Password("secret".to_owned());
    world.act(|hub, _, now| hub.password(load, Ok(Some(password)), now));
    world.connect();
    for line in ["CAP * LS :", "001 ada :Welcome", "422 ada :No message"] {
        world.receive(&format!(":irc.test {line}"));
    }
    assert_eq!(world.sent().last().unwrap(), "PRIVMSG NickServ :IDENTIFY secret");
    wait(&mut world, 30_000);
    world
}

const UNANSWERED: &str = "Test does not confirm your login: \
                          Your channels wait, because others could see your address there.";

fn misses_login(world: &World) -> bool {
    let mut networks = world.notices().into_iter().filter_map(|notice| match notice {
        Notice::Network { network } => Some(network.misses_login),
        _ => None,
    });
    networks.next_back().unwrap()
}

#[test]
fn a_login_without_an_answer_lets_the_user_join_anyway() {
    let mut world = unanswered();
    assert_eq!(world.state(), &State::Online);
    assert!(misses_login(&world));
    assert!(!world.sent().iter().any(|line| line.starts_with("JOIN")));
    assert_eq!(changes(&mut world), [UNANSWERED]);
    click(&mut world, "", Click::JoinAnyway);
    assert_eq!(world.sent(), ["JOIN #rust"]);
    assert!(!misses_login(&world));
    assert_eq!(changes(&mut world), ["removed "]);

    let mut world = unanswered();
    world.effects.clear();
    world.request(Request::JoinAnyway { network: "Test".to_owned() });
    assert_eq!(world.sent(), ["JOIN #rust"], "the window has the same button");
}

#[test]
fn a_late_answer_to_the_login_joins_the_channels() {
    let mut world = unanswered();
    world.effects.clear();
    world.receive(":NickServ MODE ada :+R");
    assert_eq!(world.sent(), ["JOIN #rust"]);
    assert!(!misses_login(&world));
    assert_eq!(changes(&mut world), ["removed "]);

    let mut world = unanswered();
    world.effects.clear();
    world.lose();
    assert_eq!(changes(&mut world), ["removed "], "the button needs a connection");
}

#[test]
fn a_password_never_goes_to_a_nick_that_anyone_can_have() {
    for host in ["irc.test", "notoftc.net", "oftc.net.example.org"] {
        let mut world = World::empty();
        let settings =
            NetworkSettings { account: Some("ada".to_owned()), host: host.to_owned(), ..network() };
        world.request(Request::AddNetwork { settings, password: None });
        let load = login(&world);
        let password = Password("secret".to_owned());
        world.act(|hub, _, now| hub.password(load, Ok(Some(password)), now));
        world.connect();
        world.receive(":irc.test CAP * LS :");
        assert!(matches!(world.state(), State::Refused { .. }), "{host}");
        assert!(!world.sent().iter().any(|line| line.contains("secret")), "{host}");
    }
}

#[test]
fn a_closed_chat_and_a_removed_network_take_their_notifications_with_them() {
    let mut world = World::online();
    world.knows(&["ben", "cleo", "dana"]);
    for chat in ["#rust", "ben"] {
        mention(&mut world);
        world.receive(":ben!b@test PRIVMSG ada :a word");
        wait(&mut world, 1000);
        changes(&mut world);
        world.request(Request::Close { network: "Test".to_owned(), chat: chat.to_owned() });
        assert_eq!(changes(&mut world), [format!("removed {chat}")]);
    }
    world.receive(":cleo!c@test PRIVMSG ada :a word");
    wait(&mut world, 1000);
    changes(&mut world);
    world.receive(":dana!d@test PRIVMSG ada :a word");
    world.request(Request::RemoveNetwork { network: "Test".to_owned(), deletes_history: false });
    let removed = changes(&mut world);
    assert!(removed.contains(&"removed cleo".to_owned()), "{removed:?}");
    wait(&mut world, 5000);
    assert_eq!(changes(&mut world), [""; 0]);
}

#[test]
fn an_offered_file_opens_a_chat_and_notifies() {
    let mut world = World::online();
    world.knows(&["ben"]);
    world.effects.clear();
    world.receive(":ben!b@test PRIVMSG ada :\u{1}DCC SEND notes.pdf 3232235777 5000 1024\u{1}");
    let chat = world.notices().into_iter().rev().find_map(|notice| match notice {
        Notice::Chat { chat, .. } => Some((chat.name.clone(), chat.unread)),
        _ => None,
    });
    assert_eq!(chat, Some(("ben".to_owned(), 1)));
    wait(&mut world, 2000);
    assert_eq!(changes(&mut world), ["ben: Offers the file notes.pdf"]);
}

#[test]
fn a_crash_of_the_window_says_that_the_connections_go_on() {
    let mut world = World::online();
    window_ends(&mut world, 3600, true);
    wait(&mut world, 1);
    let text =
        "The Halfop window crashed: Your connections go on. Open it to continue where you were.";
    assert_eq!(changes(&mut world), [text]);
    world.act(|hub, _, now| hub.clicked(Subject::window(), Click::Open { token: None }, now));
    let subject = Subject::window();
    assert!(subject.network.is_empty(), "the window opens as the user left it");
    let expected = Effect::OpenWindow { subject, line: None, token: None };
    assert!(world.effects.contains(&expected), "{:?}", world.effects);
    assert!(!window_opens(&mut world));
    assert_eq!(changes(&mut world), ["removed window"]);

    window_ends(&mut world, 3600, false);
    wait(&mut world, MINUTE);
    assert_eq!(changes(&mut world), [""; 0], "the user closed it");
}

#[test]
fn the_notification_promises_no_connection_that_is_not_there() {
    let mut world = World::empty();
    window_ends(&mut world, 3600, true);
    wait(&mut world, 1);
    let text = "The Halfop window crashed: Open it to continue where you were.";
    assert_eq!(changes(&mut world), [text]);
}

#[test]
fn a_user_who_opens_the_window_at_once_gets_no_notification() {
    let mut world = World::online();
    world.act(|hub, _, now| {
        hub.window_closed(WINDOW);
        hub.request(WindowId(2), Request::Hello { version: VERSION }, now);
        hub.window_ended(Duration::from_secs(1), true, now);
    });
    wait(&mut world, 1);
    assert_eq!(changes(&mut world), [""; 0]);
}

#[test]
fn after_three_crashes_in_a_row_the_window_opens_without_a_chat() {
    let mut world = World::online();
    // The first one worked for a while, and the others crash at once.
    for (seconds, often) in [(3600, false), (59, false), (2, true), (2, true)] {
        world.effects.clear();
        window_ends(&mut world, seconds, true);
        wait(&mut world, 1);
        let news = changes(&mut world);
        assert_eq!(news[0].ends_with("It opens without your last chat now."), often, "{news:?}");
        assert_eq!(window_opens(&mut world), often);
    }
    // It worked for a minute, so another reason is likely.
    window_ends(&mut world, 60, true);
    assert!(!window_opens(&mut world));
    for _ in 0..2 {
        window_ends(&mut world, 2, true);
    }
    assert!(window_opens(&mut world));
    window_ends(&mut world, 2, false);
    assert!(!window_opens(&mut world), "a normal end starts a new count too");
}

#[test]
fn a_channel_can_notify_of_each_message() {
    let mut world = World::online();
    let always = |is_on: bool| {
        let mut preferences = Preferences::default();
        preferences.chat_mut("Test", "#RUST").notify_always = is_on;
        Request::ChangePreferences { preferences }
    };
    world.receive(":ben!b@test PRIVMSG #rust :first");
    assert_eq!(world.chat("#rust").count(), 0);
    world.effects.clear();
    world.request(always(true));
    assert_eq!(world.chat("#rust").count(), 1);
    world.receive(":ben!b@test PRIVMSG #rust :second");
    wait(&mut world, 2_000);
    let changes = changes(&mut world);
    assert!(changes.len() == 1 && changes[0].contains("second"), "{changes:?}");

    // A channel that comes back has its settings again.
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    world.request(Request::Close { network: network.clone(), chat: chat.clone() });
    world.request(Request::Join { network, channel: chat, password: None });
    world.receive(":ada!a@test JOIN #rust");
    assert!(world.chat("#rust").notifies_always);
    world.request(always(false));
    assert!(!world.chat("#rust").notifies_always);
}
