//! Whether the person of a private chat is online.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Chat, Notice, Request, VERSION};
use halfop_service::hub::WindowId;
use world::World;

/// Whether a new window shows that this person is offline.
fn is_offline(world: &mut World, name: &str) -> bool {
    let window = WindowId(2);
    world.act(|hub, _, now| {
        hub.request(window, Request::Hello { version: VERSION }, now);
        hub.window_closed(window);
    });
    let mut chats = world.networks()[0].chats.iter();
    chats.find(|chat| chat.name == name).unwrap().is_offline
}

fn talk(world: &mut World, nick: &str) {
    world.request(Request::Talk { network: "Test".to_owned(), nick: nick.to_owned() });
}

/// What the open window learned about this chat since the last look.
fn changes(world: &mut World, name: &str) -> Vec<bool> {
    let chat = |notice: &&Notice| match notice {
        Notice::Chat { chat, .. } if chat.name == name => Some(Chat::clone(chat).is_offline),
        _ => None,
    };
    let changes = world.notices().iter().filter_map(chat).collect();
    world.effects.clear();
    changes
}

#[test]
fn the_server_tells_who_of_the_private_chats_is_there() {
    let mut world = World::online();
    world.receive(":irc.test 005 ada MONITOR=100 :are supported by this server");
    world.effects.clear();
    talk(&mut world, "ben");
    assert_eq!(world.sent(), ["MONITOR + ben"]);
    assert!(!is_offline(&mut world, "ben"), "nobody knows it yet");
    world.effects.clear();
    world.receive(":irc.test 731 ada :ben");
    assert_eq!(changes(&mut world, "ben"), [true]);
    world.receive(":irc.test 731 ada :ben");
    assert!(changes(&mut world, "ben").is_empty(), "nothing new");
    world.receive(":irc.test 730 ada :Ben!b@h");
    assert_eq!(changes(&mut world, "ben"), [false]);

    // Without a connection, the banner says why nothing arrives.
    world.receive(":irc.test 731 ada :ben");
    world.lose();
    assert!(!is_offline(&mut world, "ben"));
}

#[test]
fn a_closed_chat_needs_no_watching() {
    let mut world = World::online();
    world.receive(":irc.test 005 ada MONITOR=100 :are supported by this server");
    talk(&mut world, "ben");
    talk(&mut world, "cleo");
    world.effects.clear();
    world.request(Request::Close { network: "Test".to_owned(), chat: "ben".to_owned() });
    assert_eq!(world.sent(), ["MONITOR - ben"]);
}

#[test]
fn a_server_that_does_not_watch_still_shows_who_goes_and_comes() {
    let mut world = World::online();
    world.knows(&["ben"]);
    world.receive(":ben!b@h JOIN #rust");
    talk(&mut world, "ben");
    world.receive(":ben!b@h QUIT :bye");
    assert!(is_offline(&mut world, "ben"));
    world.receive(":ben!b@h JOIN #rust");
    assert!(!is_offline(&mut world, "ben"));

    // The refusal of a message says it too, and the message stays with a button to send it again.
    world.say("ben", "are you there?");
    world.receive(":irc.test 401 ada ben :No such nick/channel");
    assert!(is_offline(&mut world, "ben"));
    world.receive(":ben!b@h PRIVMSG ada :now I am");
    assert!(!is_offline(&mut world, "ben"));
}
