//! People whom the user ignores.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Ignored, Notice, PersonChange, Query, Request, Term};
use halfop_service::hub::Effect;
use halfop_service::notifications::Change;
use halfop_service::store::Store;
use world::{World, network};

/// The server tells the account of each writer, and who writes at the moment.
fn with_tags() -> World {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    for line in [
        ":irc.test CAP * LS :account-tag message-tags",
        ":irc.test CAP * ACK :account-tag message-tags",
        ":irc.test 001 ada :Welcome",
        ":irc.test 422 ada :No message",
        ":ada!a@test JOIN #rust",
        ":irc.test 353 ada = #rust :ada @ben",
        ":irc.test 366 ada #rust :End",
    ] {
        world.receive(line);
    }
    world.effects.clear();
    world
}

fn ignore(world: &mut World, nick: &str, account: Option<&str>, is_ignored: bool) {
    world.request(Request::ChangePerson {
        network: "Test".to_owned(),
        nick: nick.to_owned(),
        account: account.map(str::to_owned),
        change: PersonChange::Ignore(is_ignored),
    });
}

/// The titles of the notifications that appear and disappear within some seconds.
fn notifications(world: &mut World) -> Vec<String> {
    world.wait(10);
    let effects = std::mem::take(&mut world.effects);
    let title = |effect| match effect {
        Effect::Notification(Change::Show(_, notification)) => Some(notification.title),
        Effect::Notification(Change::Remove(subject)) => Some(format!("removed {}", subject.chat)),
        _ => None,
    };
    effects.into_iter().filter_map(title).collect()
}

/// Whether the window learns of a line.
fn is_told(world: &World) -> bool {
    let is_line =
        |notice: &&Notice| matches!(notice, Notice::Line { .. } | Notice::LineChanged { .. });
    world.notices().iter().any(is_line)
}

fn counts(world: &World, chat: &str) -> (u32, u32) {
    let chat = world.chat(chat);
    (chat.unread, chat.mentions)
}

/// The chats in the list.
fn chats(world: &mut World) -> Vec<String> {
    world.restart();
    world.accept();
    world.networks()[0].chats.iter().map(|chat| chat.name.clone()).collect()
}

#[test]
fn all_messages_of_an_ignored_person_go_and_come_back() {
    let mut world = World::online();
    world.receive(":cleo!c@h PRIVMSG #rust :hello all");
    world.receive(":ben!b@h PRIVMSG #rust :ada: buy this");
    assert_eq!(notifications(&mut world), ["ben in #rust"]);
    ignore(&mut world, "BEN", None, true);
    let is_change = |notice: &&Notice| matches!(notice, Notice::LinesChanged { .. });
    assert!(world.notices().iter().any(is_change), "the window has to ask for the lines again");
    assert_eq!(counts(&world, "#rust"), (1, 0));
    assert_eq!(notifications(&mut world), ["removed #rust"], "it shows the text");
    // The first line says that the user joined.
    assert_eq!(world.history("#rust")[1..], ["cleo hello all"]);

    world.effects.clear();
    world.receive(":ben!b@h PRIVMSG #rust :ada: and this");
    world.receive(":ben!b@h NOTICE #rust :and this");
    assert!(!is_told(&world));
    assert_eq!(notifications(&mut world), [""; 0]);
    world.receive(":cleo!c@h PRIVMSG #rust :nice weather");
    assert_eq!(counts(&world, "#rust"), (2, 0));
    world.restart();
    world.accept();
    assert_eq!(world.history("#rust")[1..3], ["cleo hello all", "cleo nice weather"]);

    ignore(&mut world, "ben", None, false);
    assert_eq!(counts(&world, "#rust"), (5, 2));
    assert_eq!(notifications(&mut world), [""; 0], "the news is old");
    let all = ["cleo hello all", "ben ada: buy this", "ben ada: and this", "ben and this"];
    assert_eq!(world.history("#rust")[1..5], all);
}

#[test]
fn the_other_lines_of_an_ignored_person_stay() {
    let mut world = World::online();
    ignore(&mut world, "ben", None, true);
    world.effects.clear();
    world.receive(":ben!b@h TOPIC #rust :Rust 2");
    assert!(is_told(&world), "it is still the topic of the channel");
}

#[test]
fn a_private_message_opens_no_chat_and_is_no_request() {
    let mut world = World::online();
    ignore(&mut world, "cleo", None, true);
    world.effects.clear();
    world.receive(":cleo!c@h PRIVMSG ada :answer me");
    assert!(world.notices().is_empty(), "{:?}", world.notices());
    assert_eq!(notifications(&mut world), [""; 0]);
    assert!(!chats(&mut world).contains(&"cleo".to_owned()));
    ignore(&mut world, "cleo", None, false);
    assert_eq!(world.chat("cleo").request.as_ref().unwrap().text, "answer me");
    assert_eq!(world.history("cleo"), ["cleo answer me"]);

    // The user knew this person before.
    world.knows(&["dana"]);
    ignore(&mut world, "dana", None, true);
    world.receive(":dana!d@h PRIVMSG ada :sorry");
    ignore(&mut world, "dana", None, false);
    assert_eq!((world.chat("dana").request.as_ref(), world.chat("dana").unread), (None, 1));
}

#[test]
fn an_open_private_chat_keeps_the_messages_of_the_user() {
    let mut world = World::online();
    world.request(Request::Talk { network: "Test".to_owned(), nick: "ben".to_owned() });
    world.receive(":ben!b@h PRIVMSG ada :one");
    world.say("ben", "stop");
    ignore(&mut world, "ben", None, true);
    world.receive(":ben!b@h PRIVMSG ada :two");
    assert_eq!(world.history("ben"), ["ada stop"]);
    ignore(&mut world, "ben", None, false);
    assert_eq!(world.history("ben"), ["ben one", "ada stop", "ben two"]);
}

#[test]
fn a_request_ends_and_its_account_stays_ignored_under_each_nick() {
    let mut world = with_tags();
    world.receive("@account=Mallory :mal!m@h PRIVMSG ada :buy this");
    // The bar of the request does not know the account.
    ignore(&mut world, "mal", None, true);
    let is_closed =
        |notice: &&Notice| matches!(notice, Notice::ChatClosed { chat, .. } if chat == "mal");
    assert!(world.notices().iter().any(is_closed));
    world.effects.clear();
    world.receive("@account=mallory :other!m@elsewhere PRIVMSG ada :buy that");
    world.receive("@account=mallory :other!m@elsewhere PRIVMSG #rust :ada: buy that");
    assert!(!is_told(&world));
    // "Undo" does not know the account either.
    ignore(&mut world, "mal", None, false);
    assert_eq!(world.chat("mal").request.as_ref().unwrap().text, "buy this");
    ignore(&mut world, "mal", None, true);
    world.effects.clear();
    // Someone else has the nick now.
    world.receive("@account=max :mal!m@h PRIVMSG #rust :hello");
    assert!(is_told(&world));
}

#[test]
fn the_search_does_not_find_hidden_messages() {
    let mut world = World::online();
    world.receive(":ben!b@h PRIVMSG #rust :a unicorn");
    let query = Query { wanted: vec![Term::Text("unicorn".to_owned())], ..Query::default() };
    let hits = |world: &World| {
        let store = Store::open(&world.folder.path().join("history.db")).unwrap();
        store.search(&query, None, 10).unwrap().hits.len()
    };
    assert_eq!(hits(&world), 1);
    ignore(&mut world, "ben", None, true);
    assert_eq!(hits(&world), 0);
}

#[test]
fn the_card_says_that_the_user_ignores_the_person() {
    let mut world = World::online();
    world.receive(":ben!b@h PRIVMSG #rust :hello");
    let person = |world: &World| {
        let person = |notice: &&Notice| match notice {
            Notice::Person { person, .. } => Some((person.is_ignored, person.last.len())),
            _ => None,
        };
        world.notices().iter().rev().find_map(person).unwrap()
    };
    ignore(&mut world, "ben", None, true);
    assert_eq!(person(&world), (true, 0));
    ignore(&mut world, "ben", None, false);
    assert_eq!(person(&world), (false, 1));
}

#[test]
fn an_ignored_person_does_not_seem_to_write() {
    let mut world = with_tags();
    ignore(&mut world, "ben", None, true);
    world.effects.clear();
    world.receive("@+typing=active :ben!b@h TAGMSG #rust");
    assert!(world.notices().is_empty(), "{:?}", world.notices());
}

/// Everyone in the last list that a window got, with a star after an account.
fn listed(world: &World) -> Vec<String> {
    let list = |notice: &&Notice| match notice {
        Notice::Ignored { people } => Some(people.clone()),
        _ => None,
    };
    let people = world.notices().iter().rev().find_map(list).unwrap();
    let name = |Ignored { network, name, is_account }| {
        format!("{network} {name}{}", if is_account { "*" } else { "" })
    };
    people.into_iter().map(name).collect()
}

#[test]
fn the_settings_list_everyone_whom_the_user_ignores() {
    let mut world = with_tags();
    ignore(&mut world, "Troll", None, true);
    ignore(&mut world, "ben_", Some("Ben"), true);
    assert_eq!(listed(&world), ["Test ben*", "Test troll"]);
    world.restart();
    assert_eq!(listed(&world), ["Test ben*", "Test troll"]);
    world.effects.clear();
    world.request(Request::RemoveNetwork { network: "Test".to_owned(), deletes_history: false });
    assert_eq!(listed(&world), [""; 0]);
}

#[test]
fn a_saved_message_goes_and_comes_back_with_its_writer() {
    let mut world = World::online();
    world.receive(":ben!b@h PRIVMSG #rust :the key is on the desk");
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    let line = world.line("#rust", "the key is on the desk");
    world.request(Request::Save { network, chat, line, note: String::new() });
    let saved = |world: &World| {
        let count = world.notices().iter().rev().find_map(|notice| match notice {
            Notice::Saved { count } => Some(*count),
            _ => None,
        });
        let query = Query { wanted: vec![Term::Saved], ..Query::default() };
        (count, world.hub.store().search(&query, None, 10).unwrap().hits.len())
    };
    assert_eq!(saved(&world), (Some(1), 1));
    ignore(&mut world, "ben", None, true);
    assert_eq!(saved(&world), (Some(0), 0));
    ignore(&mut world, "ben", None, false);
    assert_eq!(saved(&world), (Some(1), 1));
}

#[test]
fn a_mention_does_not_show_an_ignored_person_beside_it() {
    let mut world = World::online();
    world.receive(":ben!b@h PRIVMSG #rust :buy this");
    world.receive(":cleo!c@h PRIVMSG #rust :ada: hello");
    world.receive(":ben!b@h PRIVMSG #rust :and this");
    ignore(&mut world, "ben", None, true);
    let query = Query { wanted: vec![Term::Mention], has_neighbors: true, ..Query::default() };
    let hits = world.hub.store().search(&query, None, 10).unwrap().hits;
    assert_eq!(hits.len(), 1);
    assert_eq!((&hits[0].before, &hits[0].after), (&None, &None));
}
