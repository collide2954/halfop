#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

mod world;

use halfop_link::{Delivery, Kind, NetworkSettings, Notice, Query, Request, State, Term};
use halfop_service::hub::Effect;
use halfop_service::notifications::Change;
use world::{WINDOW, World, network};

/// The network is online and returns each message to its author.
fn with_echo() -> World {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    world.receive(":irc.test CAP * LS :echo-message message-tags");
    world.receive(":irc.test CAP * ACK :echo-message message-tags");
    welcome(&mut world);
    world.effects.clear();
    world
}

fn welcome(world: &mut World) {
    world.receive(":irc.test 001 ada :Welcome");
    world.receive(":irc.test 422 ada :No message");
    world.receive(":ada!a@test JOIN #rust");
    world.receive(":irc.test 366 ada #rust :End");
}

fn say(chat: &str, text: &str, is_plain: bool) -> Request {
    let (network, chat, text) = ("Test".to_owned(), chat.to_owned(), text.to_owned());
    Request::Say { network, chat, text, is_plain }
}

fn deliveries(world: &World) -> Vec<Delivery> {
    let notices = world.notices().into_iter();
    notices
        .filter_map(|notice| match notice {
            Notice::Line { line, .. } | Notice::LineChanged { line, .. } => {
                Some(line.delivery.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn an_own_message_is_shown_at_once_and_confirmed_by_the_server() {
    let mut world = with_echo();
    world.say("#rust", "hello");
    assert_eq!(world.sent(), ["PRIVMSG #rust hello"]);
    assert_eq!(deliveries(&world), [Delivery::Waiting]);
    world.receive("@msgid=a :ada!a@test PRIVMSG #rust :hello");
    assert_eq!(deliveries(&world), [Delivery::Waiting, Delivery::Sent]);
    // The history of the server has it too.
    world.receive("@msgid=a :ada!a@test PRIVMSG #rust :hello");
    assert_eq!(world.own_lines("#rust"), ["s hello"]);
    world.restart();
    assert_eq!(world.networks()[0].chats.len(), 2);
}

#[test]
fn a_refused_message_keeps_its_reason_and_can_go_out_again() {
    let mut world = with_echo();
    world.say("#rust", "/me waves");
    world.receive(":irc.test 404 ada #rust :You are muted");
    assert_eq!(world.own_lines("#rust"), ["f (You are muted) waves"]);
    let line = world.line("#rust", "waves");
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    world.effects.clear();
    world.request(Request::SendAgain { network: network.clone(), chat: chat.clone(), line });
    assert_eq!(world.sent(), ["PRIVMSG #rust :\u{1}ACTION waves\u{1}"]);
    world.receive(":ada!a@test PRIVMSG #rust :\u{1}ACTION waves\u{1}");
    assert_eq!(world.own_lines("#rust"), ["s waves"], "one line, at the end of the chat");

    // The same works after a restart of the background part.
    world.say("#rust", "again");
    world.receive(":irc.test 404 ada #rust :You are muted");
    let line = world.line("#rust", "again");
    world.restart();
    world.request(Request::Discard { network, chat, line });
    assert_eq!(world.own_lines("#rust"), ["s waves"]);
}

#[test]
fn a_server_without_copies_can_still_refuse_a_message() {
    let mut world = World::online();
    world.say("#rust", "one");
    world.say("#rust", "two");
    assert_eq!(world.own_lines("#rust"), ["s one", "s two"]);
    world.receive(":irc.test 404 ada #rust :You are muted");
    assert_eq!(world.own_lines("#rust"), ["s one", "f (You are muted) two"]);
}

#[test]
fn a_message_waits_for_a_lost_network_and_then_goes_out() {
    let mut world = with_echo();
    world.lose();
    world.say("#rust", "are you there?");
    world.say("ben", "psst");
    assert_eq!(world.returned(), []);
    assert_eq!(world.own_lines("#rust"), ["w are you there?"]);
    world.wait_for_connection();
    world.connect();
    world.receive(":irc.test CAP * LS :");
    world.receive(":irc.test 001 ada :Welcome");
    world.receive(":irc.test 422 ada :No message");
    assert_eq!(world.sent()[3..], ["CAP END", "PRIVMSG ben psst", "JOIN #rust"]);
    world.receive(":ada!a@test JOIN #rust");
    assert_eq!(world.sent().last().unwrap(), "PRIVMSG #rust :are you there?");
    assert_eq!(world.own_lines("#rust"), ["s are you there?"]);
}

#[test]
fn a_message_that_waited_a_minute_needs_the_user() {
    let mut world = World::online();
    world.lose();
    world.say("#rust", "hello");
    world.wait(59);
    assert_eq!(world.own_lines("#rust"), ["w hello"]);
    world.wait(2);
    assert_eq!(world.own_lines("#rust"), ["f (The network was not connected) hello"]);
    world.accept();
    assert!(!world.sent().iter().any(|line| line.contains("hello")));
}

#[test]
fn no_message_of_a_long_text_disappears_with_the_connection() {
    for has_echo in [false, true] {
        let mut world = if has_echo { with_echo() } else { World::online() };
        let text: Vec<_> = (0..20).map(|number| format!("line {number}")).collect();
        world.request(say("#rust", &text.join("\n"), true));
        world.lose();
        let lines = world.own_lines("#rust");
        assert_eq!(lines.len(), 20);
        let count = |state: &str| lines.iter().filter(|line| line.starts_with(state)).count();
        let sent = if has_echo { count("?") } else { count("s") };
        assert!((4..=5).contains(&sent), "{lines:?}");
        assert_eq!(count("w"), 20 - sent);
        world.wait_for_connection();
        world.accept();
        world.wait(60);
        let lines = world.own_lines("#rust");
        assert_eq!(lines.iter().filter(|line| line.starts_with('w')).count(), 0, "{lines:?}");
        assert!(lines.iter().zip(&text).all(|(line, text)| line.ends_with(text)), "in order");
    }
}

#[test]
fn a_restart_marks_what_was_not_sent() {
    let mut world = World::online();
    world.lose();
    world.say("#rust", "hello");
    world.restart();
    assert_eq!(world.own_lines("#rust"), ["? hello"]);
}

#[test]
fn the_rest_of_a_long_text_can_be_stopped() {
    let mut world = World::online();
    let text: Vec<_> = (0..20).map(|number| number.to_string()).collect();
    world.request(say("#rust", &text.join("\n"), true));
    world.say("ben", "another chat");
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    world.request(Request::StopSending { network, chat });
    let lines = world.own_lines("#rust");
    assert!((4..=5).contains(&lines.len()) && lines.iter().all(|line| line.starts_with('s')));
    world.effects.clear();
    world.wait(30);
    assert_eq!(world.sent(), ["PRIVMSG ben :another chat"]);
}

#[test]
fn code_is_sent_as_it_is() {
    let mut world = World::online();
    let code = "// a comment\n/join #gtk\n/* a comment */\n  indented";
    world.request(say("#rust", code, true));
    world.say("#rust", "// alone");
    world.wait(10);
    let expected = [
        "PRIVMSG #rust :// a comment",
        "PRIVMSG #rust :/join #gtk",
        "PRIVMSG #rust :/* a comment */",
        "PRIVMSG #rust :  indented",
        "PRIVMSG #rust :// alone",
    ];
    assert_eq!(world.sent(), expected);
}

#[test]
fn a_text_that_is_much_too_long_comes_back() {
    let mut world = World::online();
    for text in ["word ".repeat(20_000), "a\n".repeat(501)] {
        world.effects.clear();
        world.request(say("#rust", &text, true));
        assert_eq!(world.returned().len(), 1);
        assert_eq!(world.returned()[0].0, text);
        assert_eq!(world.sent(), [""; 0]);
    }
}

#[test]
fn a_command_with_a_password_waits_too_and_never_shows_it() {
    let mut world = World::online();
    world.lose();
    world.say("#rust", "/msg NickServ identify #hunter2");
    assert_eq!(world.own_lines("#rust"), ["w /msg NickServ identify …"]);
    world.wait_for_connection();
    world.accept();
    assert!(world.sent().contains(&"PRIVMSG NickServ :identify #hunter2".to_owned()));
    let bytes = std::fs::read(world.folder.path().join("history.db")).unwrap();
    assert!(!bytes.windows(7).any(|part| part == b"hunter2"));
}

#[test]
fn a_waiting_message_fails_when_the_channel_does_not_let_the_user_in() {
    let mut world = World::online();
    world.lose();
    world.say("#rust", "hello");
    world.wait_for_connection();
    world.connect();
    world.receive(":irc.test CAP * LS :");
    world.receive(":irc.test 001 ada :Welcome");
    world.receive(":irc.test 422 ada :No message");
    world.receive(":irc.test 474 ada #rust :You are banned");
    assert_eq!(world.own_lines("#rust"), ["f (You are banned) hello"]);
}

#[test]
fn a_locked_history_loses_no_line() {
    let mut world = World::online();
    let other = rusqlite::Connection::open(world.folder.path().join("history.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    world.receive(":ben!b@test PRIVMSG #rust :one");
    world.receive(":ben!b@test PRIVMSG cleo :not for ada");
    world.receive(":ben!b@test PRIVMSG #rust :two");
    assert_eq!(world.problems().len(), 1, "one text for all of them");
    world.say("#rust", "three");
    assert_eq!(world.returned()[0].0, "three");
    world.wait(2);
    other.execute_batch("ROLLBACK").unwrap();
    world.wait(2);
    let history = world.history("#rust");
    assert_eq!(history[history.len() - 2..], ["ben one", "ben two"]);
}

/// The lines of the chat that are on the disk.
fn on_the_disk(world: &World) -> i64 {
    let disk = rusqlite::Connection::open(world.folder.path().join("history.db")).unwrap();
    let count = "SELECT count(*) FROM line WHERE nick = 'ben' AND kind = 0";
    disk.query_row(count, [], |row| row.get(0)).unwrap()
}

fn measures(world: &World) -> usize {
    world.effects.iter().filter(|effect| **effect == Effect::MeasureRoom).count()
}

fn notifications(world: &mut World) -> Vec<String> {
    let effects = std::mem::take(&mut world.effects).into_iter();
    let changes = effects.filter_map(|effect| match effect {
        Effect::Notification(Change::Show(_, notification)) => Some(notification.title),
        Effect::Notification(Change::Remove(_)) => Some("removed".to_owned()),
        _ => None,
    });
    changes.collect()
}

#[test]
fn a_nearly_full_disk_keeps_new_messages_in_memory() {
    let mut world = World::online();
    world.wait(20);
    world.effects.clear();
    world.receive(":ben!b@test PRIVMSG #rust :one");
    world.receive(":ben!b@test PRIVMSG #rust :two");
    assert_eq!(measures(&world), 1, "one measurement is enough for ten seconds");
    world.act(|hub, _, now| hub.room(499_000_000, now));
    world.receive(":ben!b@test PRIVMSG #rust :three");
    world.wait(1);
    assert_eq!(notifications(&mut world), ["The disk is nearly full"]);
    let history = world.history("#rust");
    assert_eq!(history[history.len() - 3..], ["ben one", "ben two", "ben three"]);
    assert_eq!(on_the_disk(&world), 2);

    // The measurements go on without a message, and the user hears about it once.
    world.effects.clear();
    world.wait(60);
    assert_eq!(measures(&world), 1);
    world.act(|hub, _, now| hub.room(510_000_000, now));
    world.wait(1);
    assert_eq!(notifications(&mut world), [""; 0]);
    assert_eq!(on_the_disk(&world), 2);
    world.act(|hub, _, now| hub.room(560_000_000, now));
    assert_eq!(notifications(&mut world), ["removed"]);
    assert_eq!(on_the_disk(&world), 3);
    world.wait(120);
    assert_eq!(measures(&world), 0);
}

#[test]
fn messages_in_memory_go_to_the_disk_when_halfop_ends() {
    let mut world = World::online();
    world.act(|hub, _, now| hub.room(1000, now));
    world.receive(":ben!b@test PRIVMSG #rust :one");
    assert_eq!(on_the_disk(&world), 0);
    world.request(Request::Quit);
    assert_eq!(on_the_disk(&world), 1);
}

#[test]
fn a_history_with_damaged_pages_is_repaired_at_the_start() {
    let mut world = World::online();
    for number in 0..500 {
        world.receive(&format!(":ben!b@test PRIVMSG #rust :line {number}"));
    }
    world.restart();
    let path = world.folder.path().join("history.db");
    let size = usize::try_from(std::fs::metadata(&path).unwrap().len()).unwrap();
    let mut good = std::fs::read(&path).unwrap();
    good.truncate(size);
    // Each part of the file has its turn. The first page alone says what the file is.
    for start in (4096..size).step_by(4096 * 2) {
        let mut bytes = good.clone();
        let end = size.min(start + 4096);
        bytes[start..end].fill(b'x');
        for name in ["history.db-wal", "history.db-shm"] {
            let _ = std::fs::remove_file(world.folder.path().join(name));
        }
        std::fs::write(&path, bytes).unwrap();
        world.restart();
        assert_eq!(world.networks()[0].name, "Test", "damage at {start}");
        world.accept();
        world.receive(":ben!b@test PRIVMSG #rust :after the damage");
        assert_eq!(world.history("#rust").last().unwrap(), "ben after the damage");
    }
}

#[test]
fn a_wrong_clock_does_not_change_the_order() {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    world.receive(":irc.test CAP * LS :server-time message-tags");
    world.receive(":irc.test CAP * ACK :server-time message-tags");
    welcome(&mut world);
    world.receive("@time=2099-01-01T00:00:00.000Z :ben!b@test PRIVMSG #rust :from 2099");
    world.say("#rust", "one");
    // The clock of the server is some seconds behind.
    let time = world.now().time - std::time::Duration::from_secs(5);
    world.receive(&format!("@time={time} :ben!b@test PRIVMSG #rust :two"));
    world.say("#rust", "three");
    let history = world.history("#rust");
    let expected = ["ben from 2099", "ada one", "ben two", "ada three"];
    assert_eq!(history[history.len() - 4..], expected);
}

#[test]
fn a_change_of_the_rule_for_names_keeps_one_chat() {
    let mut world = World::empty();
    let settings = NetworkSettings { channels: vec!["#a[b]".to_owned()], ..network() };
    world.request(Request::AddNetwork { settings, password: None });
    let start = |world: &mut World| {
        world.connect();
        for line in [
            ":irc.test CAP * LS :",
            ":irc.test 001 ada :Welcome",
            ":irc.test 005 ada CASEMAPPING=ascii :are supported",
            ":irc.test 422 ada :No message",
            ":ada!a@test JOIN #a[b]",
        ] {
            world.receive(line);
        }
    };
    start(&mut world);
    world.receive(":ben!b@test PRIVMSG #a[b] :one");
    // The names stay the same while the network is away, and after a restart.
    world.lose();
    assert!(!world.chat("#a[b]").is_joined);
    world.say("#a[b]", "two");
    world.wait_for_connection();
    start(&mut world);
    world.restart();
    start(&mut world);
    world.receive(":ben!b@test PRIVMSG #a[b] :three");
    let history = world.history("#a[b]");
    let texts: Vec<_> = history.iter().filter(|line| !line.ends_with(' ')).collect();
    assert_eq!(texts, ["ben one", "ada two", "ben three"]);
    let chats = world.notices();
    assert!(!chats.iter().any(|notice| matches!(notice, Notice::ChatClosed { .. })));
}

#[test]
fn two_chats_become_one_when_the_network_calls_their_names_equal() {
    let mut world = World::online();
    world.receive(":eve[a]!e@test PRIVMSG ada :one");
    world.receive(":eve{a}!e@test PRIVMSG ada :two");
    assert_eq!(world.history("eve[a]"), ["eve[a] one"]);
    // Here, `[` and `{` are the two cases of one letter.
    world.receive(":irc.test 005 ada CASEMAPPING=rfc1459 :are supported");
    let closed = world.notices().into_iter().filter_map(|notice| match notice {
        Notice::ChatClosed { chat, .. } => Some(chat.clone()),
        _ => None,
    });
    let [closed] = closed.collect::<Vec<_>>().try_into().unwrap();
    let left = if closed == "eve[a]" { "eve{a}" } else { "eve[a]" };
    assert_eq!(world.history(left), ["eve[a] one", "eve{a} two"]);
    world.restart();
    let names = world.networks()[0].chats.iter().map(|chat| chat.name.as_str());
    assert_eq!(names.filter(|name| name.starts_with("eve")).collect::<Vec<_>>(), [left]);
}

#[test]
fn a_closed_chat_sends_nothing_later() {
    let mut world = World::online();
    world.lose();
    world.say("ben", "hello");
    let (network, chat) = ("Test".to_owned(), "ben".to_owned());
    world.request(Request::Close { network, chat });
    world.wait_for_connection();
    world.accept();
    assert!(!world.sent().iter().any(|line| line.contains("ben")));
    assert!(matches!(world.state(), State::Online));
    world.act(|hub, _, _| hub.window_closed(WINDOW));
}

fn delete(chat: &str, line: i64) -> Request {
    Request::Delete { network: "Test".to_owned(), chat: chat.to_owned(), line }
}

#[test]
fn a_deleted_message_goes_from_the_own_history_and_stays_away() {
    let mut world = with_echo();
    world.receive("@msgid=a :ben!b@test PRIVMSG #rust :ada: a secret");
    world.receive("@msgid=b :ben!b@test PRIVMSG #rust :hello");
    let line = world.line("#rust", "ada: a secret");
    world.wait(10);
    world.effects.clear();
    world.request(delete("#rust", line));
    let removed = Notice::LineRemoved { network: "Test".into(), chat: "#rust".into(), line };
    assert!(world.notices().contains(&&removed));
    assert_eq!((world.chat("#rust").unread, world.chat("#rust").mentions), (1, 0));
    let is_removal = |effect: &Effect| matches!(effect, Effect::Notification(Change::Remove(_)));
    assert!(world.effects.iter().any(is_removal), "the notification has the text too");
    assert_eq!(world.sent(), [""; 0], "the others keep their messages");

    // The server sends the last messages again after a lost connection.
    world.receive("@msgid=a :ben!b@test PRIVMSG #rust :ada: a secret");
    assert_eq!(world.history("#rust"), ["ada ", "ben hello"]);
    world.effects.clear();
    world.request(delete("#rust", line));
    assert_eq!(world.effects, []);
}

#[test]
fn a_message_that_its_sender_deletes_leaves_a_line_without_the_text() {
    let mut world = with_echo();
    world.knows(&["ben"]);
    world.receive("@msgid=a :ben!b@test PRIVMSG #rust :ada: a secret");
    world.receive("@msgid=b :ben!b@test PRIVMSG ada :a private secret");
    let line = world.line("#rust", "ada: a secret");
    world.wait(10);
    world.effects.clear();
    world.receive(":dana!d@test REDACT #rust a :Spam");
    assert_eq!((world.chat("#rust").unread, world.chat("#rust").mentions), (0, 0));
    let is_removal = |effect: &Effect| matches!(effect, Effect::Notification(Change::Remove(_)));
    assert!(world.effects.iter().any(is_removal), "the notification has the text too");
    let changed = world.notices().into_iter().find_map(|notice| match notice {
        Notice::LineChanged { line, .. } => Some(line.clone()),
        _ => None,
    });
    let changed = changed.expect("the window learns of it");
    assert_eq!((changed.id, changed.text.as_str()), (line, ""));
    assert_eq!(changed.kind, Kind::Deleted { by: "dana".to_owned() });
    // In a private chat, the server names the user as the target.
    world.receive(":ben!b@test REDACT ada b");
    assert_eq!(world.history("ben"), ["ben "]);
}

#[test]
fn a_saved_message_keeps_its_note_until_the_user_removes_it() {
    let mut world = with_echo();
    world.receive("@msgid=a :ben!b@test PRIVMSG ben_ :hello");
    world.receive("@msgid=b :ben!b@test PRIVMSG ada :the key is on the desk");
    let line = world.line("ben", "the key is on the desk");
    let (network, chat) = ("Test".to_owned(), "ben".to_owned());
    let save = |note: &str| {
        let (network, chat) = (network.clone(), chat.clone());
        Request::Save { network, chat, line, note: note.to_owned() }
    };
    let saved = |world: &World| {
        let query = Query { wanted: vec![Term::Saved], ..Query::default() };
        let hits = world.hub.store().search(&query, None, 10).unwrap().hits;
        let texts = hits.into_iter().map(|hit| (hit.line.text, hit.line.note.unwrap()));
        texts.collect::<Vec<_>>()
    };
    let text = |text: &str, note: &str| (text.to_owned(), note.to_owned());
    for note in ["", " ask ben about it "] {
        world.effects.clear();
        world.request(save(note));
        let notices = world.notices();
        let [Notice::LineChanged { chat, line, .. }, Notice::Saved { count: 1 }] = &notices[..]
        else {
            panic!("{notices:?}")
        };
        assert_eq!((chat.as_str(), line.note.as_deref()), ("ben", Some(note.trim())));
    }
    // The chat of a saved message can be closed.
    world.request(Request::Close { network: network.clone(), chat: chat.clone() });
    assert_eq!(saved(&world), [text("the key is on the desk", "ask ben about it")]);
    world.request(save("later"));
    world.receive(":ben!b@test PRIVMSG ada :hello");
    world.receive(":ben!b@test REDACT ada b");
    assert_eq!(saved(&world), [text("", "later")]);
    let unsave = Request::Unsave { network: network.clone(), chat: chat.clone(), line };
    world.request(unsave);
    assert_eq!(saved(&world), []);

    // An own deletion takes the note too, also in a closed chat.
    let line = world.line("ben", "hello");
    world.request(Request::Save {
        network: network.clone(),
        chat: chat.clone(),
        line,
        note: "note".to_owned(),
    });
    world.request(Request::Close { network: network.clone(), chat: chat.clone() });
    world.effects.clear();
    world.request(Request::Delete { network, chat, line });
    let notices = world.notices();
    assert!(matches!(&notices[..], [Notice::LineRemoved { .. }, Notice::Saved { count: 0 }]));
    assert_eq!(saved(&world), []);
}

#[test]
fn a_message_that_the_server_does_not_have_yet_cannot_be_deleted() {
    let mut world = with_echo();
    world.say("#rust", "hello");
    let line = world.line("#rust", "hello");
    world.request(delete("#rust", line));
    assert_eq!(world.own_lines("#rust"), ["w hello"]);
    world.receive("@msgid=a :ada!a@test PRIVMSG #rust :hello");
    world.request(delete("#rust", line));
    assert_eq!(world.own_lines("#rust"), [""; 0]);
}

#[test]
fn a_private_chat_opens_before_its_first_message() {
    let mut world = with_echo();
    let talk = |nick: &str| Request::Talk { network: "Test".to_owned(), nick: nick.to_owned() };
    world.request(talk("ben"));
    let open = Notice::Open { network: "Test".into(), chat: "ben".into() };
    assert!(world.chat("ben").is_joined);
    assert_eq!(world.notices().last(), Some(&&open));
    world.effects.clear();
    world.request(talk("BEN"));
    assert_eq!(world.notices(), [&open], "it is the same chat");
    for nick in ["#rust", "NickServ", "ben,carl", ""] {
        world.effects.clear();
        world.request(talk(nick));
        assert_eq!(world.problems().len(), 1, "{nick}");
    }
}
