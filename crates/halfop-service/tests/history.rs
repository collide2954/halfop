//! Counting, exporting and deleting parts of the history.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Extent, Notice, Query, Request, Term, VERSION};
use halfop_service::hub::{Effect, WindowId};
use halfop_service::store::{Count, Store};
use rusqlite::Connection;
use world::{WINDOW, World};

/// The first message comes at this time, and the next ones an hour later each.
const START: i64 = 1_800_000_000_000;
const HOUR: i64 = 60 * 60 * 1000;

/// A world with three messages in `#rust` and two from ben alone.
fn world() -> World {
    let mut world = World::online();
    world.knows(&["ben"]);
    for (chat, text) in [
        ("#rust", "first"),
        ("ada", "private"),
        ("#rust", "second"),
        ("ada", "secret"),
        ("#rust", "third"),
    ] {
        world.receive(&format!(":ben!b@test PRIVMSG {chat} :{text}"));
        world.milliseconds += u64::try_from(HOUR).unwrap();
    }
    world.effects.clear();
    world
}

fn rust() -> Extent {
    Extent { network: Some("Test".to_owned()), chat: Some("#rust".to_owned()), ..Extent::default() }
}

/// Deletes a part, until the hub has nothing left to do for it.
fn erase(world: &mut World, extent: Extent) -> Vec<(WindowId, Option<u64>)> {
    world.effects.clear();
    world.request(Request::Erase { extent });
    finish(world)
}

/// Does a number of steps of the deletions, or returns early if there are none left.
fn steps(world: &mut World, most: u32) -> bool {
    let now = world.now().at;
    for _ in 0..most {
        if world.hub.next_tick().is_none_or(|next| next > now) {
            return false;
        }
        world.act(|hub, _, now| hub.tick(now));
    }
    true
}

/// Ends all deletions, and returns what the windows hear about them.
fn finish(world: &mut World) -> Vec<(WindowId, Option<u64>)> {
    assert!(!steps(world, 1_000), "the deletion does not end");
    let notices = world.effects.iter().filter_map(|effect| match effect {
        Effect::Notice { to, notice: Notice::Erased { messages, .. } } => {
            Some((to.unwrap(), *messages))
        }
        _ => None,
    });
    notices.collect()
}

fn count(world: &World, extent: &Extent) -> (u64, u64) {
    let Count { messages, saved } = world.hub.store().count(extent).unwrap();
    (messages, saved)
}

fn save(world: &mut World, chat: &str, text: &str) {
    let line = world.line(chat, text);
    let (network, chat) = ("Test".to_owned(), chat.to_owned());
    world.request(Request::Save { network, chat, line, note: String::new() });
}

#[test]
fn a_part_of_the_history_has_limits() {
    let mut world = world();
    save(&mut world, "#rust", "second");
    assert_eq!(count(&world, &Extent::default()), (5, 1));
    assert_eq!(count(&world, &rust()), (3, 1));
    let second = Extent { start: Some(START + HOUR), end: Some(START + 4 * HOUR), ..rust() };
    assert_eq!(count(&world, &second), (1, 1), "the end does not belong to it");
    let other = Extent { network: Some("Other".to_owned()), ..Extent::default() };
    assert_eq!(count(&world, &other), (0, 0));
}

#[test]
fn a_deletion_takes_what_the_user_chose() {
    let mut world = world();
    let second = WindowId(2);
    world.act(|hub, _, _| hub.greet(second, VERSION));
    let extent = Extent { end: Some(START + 3 * HOUR), ..rust() };
    let told = erase(&mut world, extent);
    assert_eq!(told, [(WINDOW, Some(2)), (second, None)], "each window removes the messages");
    world.act(|hub, _, _| hub.window_closed(second));
    assert_eq!(world.history("#rust").last().unwrap(), "ben third");
    assert_eq!(count(&world, &rust()), (1, 0));
    assert_eq!(world.history("ben"), ["ben private", "ben secret"]);

    assert_eq!(erase(&mut world, Extent::default()), [(WINDOW, Some(3))]);
    assert!(world.history("#rust").is_empty() && world.history("ben").is_empty());
    world.receive(":ben!b@test PRIVMSG #rust :fourth");
    assert_eq!(world.history("#rust"), ["ben fourth"], "new messages come as before");
}

#[test]
fn saved_messages_stay_with_their_notes() {
    let mut world = world();
    save(&mut world, "#rust", "second");
    assert_eq!(erase(&mut world, Extent::default()), [(WINDOW, Some(4))]);
    assert_eq!(world.history("#rust"), ["ben second"]);
    assert_eq!(count(&world, &Extent::default()), (1, 1));
}

#[test]
fn the_unread_messages_are_counted_again() {
    let mut world = world();
    world.request(Request::Hello { version: VERSION });
    assert_eq!(world.networks()[0].chats.iter().map(|chat| chat.unread).sum::<u32>(), 5);
    erase(&mut world, rust());
    assert_eq!((world.chat("#rust").unread, world.chat("#rust").mentions), (0, 0));
}

#[test]
fn a_message_on_its_way_stays() {
    let mut world = world();
    world.say("#rust", "on its way");
    world.lose();
    world.say("#rust", "waits for the connection");
    erase(&mut world, Extent::default());
    assert!(world.history("#rust").contains(&"ada waits for the connection".to_owned()));
}

#[test]
fn a_server_does_not_bring_deleted_messages_back() {
    let mut world = world();
    let end = Some(START + 3 * HOUR);
    erase(&mut world, Extent { end, ..Extent::default() });
    let old = |time: &str, text: &str| format!("@time={time} :ben!b@test PRIVMSG #rust :{text}");
    // A server sends old messages after a new connection. 2027-01-15T08:00:00Z is the start.
    world.lose();
    world.wait_for_connection();
    world.accept();
    world.receive(&old("2027-01-15T10:59:59.999Z", "deleted"));
    world.receive(&old("2027-01-15T11:30:00.000Z", "not deleted"));
    assert_eq!(world.history("#rust")[..2], ["ben not deleted", "ben third"]);
    world.restart();
    world.accept();
    world.receive(&old("2027-01-15T08:00:00.000Z", "deleted too"));
    assert!(!world.history("#rust").contains(&"ben deleted too".to_owned()));
}

#[test]
fn nothing_of_a_deleted_text_stays_on_the_disk() {
    let mut world = world();
    for number in 0..3_000 {
        world.receive(&format!(":ben!b@test PRIVMSG #rust :Zaphod{number} Beeblebrox"));
    }
    let folder = world.folder.path().to_owned();
    let backup = folder.join("history.backup-1.db");
    std::fs::write(&backup, "Beeblebrox").unwrap();
    let database = Connection::open(folder.join("history.db")).unwrap();
    database.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    drop(database);
    let content = |word: &str| {
        let files = std::fs::read_dir(&folder).unwrap().flatten();
        let mut all = files.map(|file| std::fs::read(file.path()).unwrap_or_default());
        all.any(|file| file.windows(word.len()).any(|part| part == word.as_bytes()))
    };
    let size = || std::fs::metadata(folder.join("history.db")).unwrap().len();
    let before = size();
    assert!(content("Beeblebrox"));

    assert_eq!(erase(&mut world, Extent::default()), [(WINDOW, Some(3_005))]);
    assert!(!content("Beeblebrox"), "also not in a journal or a backup");
    assert!(!content("aph") || !content("eeb"), "also not in the index of the search");
    assert!(size() < before / 2, "{} of {before}", size());
}

#[test]
fn names_without_messages_are_forgotten() {
    let mut world = world();
    let network = "Test".to_owned();
    world.request(Request::Close { network, chat: "ben".to_owned() });
    let chats = |world: &World| world.hub.store().chats_with_messages().unwrap();
    let names = |all: &[(String, String)]| all.iter().map(|(_, chat)| chat.clone()).collect();
    let known: Vec<String> = names(&chats(&world));
    assert_eq!(known, ["#rust", "ben"], "also a closed chat");
    erase(&mut world, Extent::default());
    assert_eq!(chats(&world), []);
    let database = Connection::open(world.folder.path().join("history.db")).unwrap();
    let count: i64 = database
        .query_row("SELECT count(*) FROM chat WHERE name = 'ben'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn a_request_without_messages_ends() {
    let mut world = World::online();
    world.receive(":eve!e@test PRIVMSG ada :hello");
    assert!(world.chat("eve").request.is_some());
    erase(&mut world, Extent::default());
    let closed =
        |notice: &&Notice| matches!(notice, Notice::ChatClosed { chat, .. } if chat == "eve");
    assert!(world.notices().iter().any(closed));
}

#[test]
fn an_old_file_can_get_smaller_too() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("history.db");
    let mode = || {
        let database = Connection::open(&path).unwrap();
        database.pragma_query_value(None, "auto_vacuum", |row| row.get::<_, i64>(0)).unwrap()
    };
    drop(Store::open(&path).unwrap());
    let database = Connection::open(&path).unwrap();
    database.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA auto_vacuum = 0; VACUUM").unwrap();
    drop(database);
    assert_eq!(mode(), 0);
    drop(Store::open(&path).unwrap());
    assert_eq!(mode(), 2);
}

/// The texts that the search finds for a word.
fn found(world: &World, text: &str) -> Vec<String> {
    let query = Query { wanted: vec![Term::Text(text.to_owned())], ..Query::default() };
    let found = world.hub.store().search(&query, None, 100).unwrap();
    found.hits.into_iter().map(|hit| hit.line.text).collect()
}

#[test]
fn the_search_finds_what_a_large_deletion_leaves() {
    let mut world = world();
    for number in 0..2_000 {
        world.receive(&format!(":ben!b@test PRIVMSG #rust :early {number}"));
        if number == 7 {
            save(&mut world, "#rust", "early 7");
        }
    }
    world.milliseconds += u64::try_from(HOUR).unwrap();
    let end = Some(world.now().time.as_millisecond());
    for text in ["late one", "late two"] {
        world.receive(&format!("@msgid={} :ben!b@test PRIVMSG #rust :{text}", &text[5..]));
    }
    world.request(Request::Erase { extent: Extent { end, ..Extent::default() } });
    assert!(steps(&mut world, 3), "there is more to do");
    // The index of the search is not ready yet.
    world.receive(":ben!b@test PRIVMSG #rust :late three");
    assert_eq!(finish(&mut world), [(WINDOW, Some(2_004))]);
    assert_eq!(found(&world, "late"), ["late three", "late two", "late one"]);
    assert_eq!(found(&world, "early"), ["early 7"]);

    let database = Connection::open(world.folder.path().join("history.db")).unwrap();
    let count = |table: &str| {
        let query = format!("SELECT count(*) FROM {table}");
        database.query_row(&query, [], |row| row.get::<_, i64>(0)).unwrap()
    };
    assert_eq!(
        count("search"),
        count("line WHERE kind IN (0, 1, 2, 9, 11)"),
        "each line is there once"
    );
    assert_eq!(count("deletion"), 0);
}

#[test]
fn a_deletion_goes_on_after_a_restart() {
    // The first steps delete the lines, and the later ones clean the file.
    for before in [1, 3, 6] {
        let mut world = world();
        for number in 0..2_000 {
            world.receive(&format!(":ben!b@test PRIVMSG #rust :early {number}"));
        }
        world.request(Request::Erase { extent: rust() });
        assert!(steps(&mut world, before), "{before} steps are not all");
        world.restart();
        world.effects.clear();
        assert_eq!(finish(&mut world), [(WINDOW, None)], "nobody waits for the number");
        assert_eq!(count(&world, &rust()), (0, 0));
        assert_eq!(count(&world, &Extent::default()), (2, 0));
        assert_eq!(found(&world, "early"), [""; 0]);
        assert_eq!(found(&world, "secret"), ["secret"]);
        world.restart();
        assert_eq!(finish(&mut world), [], "the record is gone");
    }
}
