//! Tests who writes in a chat, and what others hear of the user.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Notice, Preferences, PrivacySettings, Request, VERSION};
use halfop_service::hub::{Effect, WindowId};
use world::{WINDOW, World, network};

const NOBODY: [&str; 0] = [];

/// The network is online with ada, ben and carl in `#rust`. The server passes on what clients say to each other.
fn online(extensions: &str) -> World {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    world.receive(&format!(":irc.test CAP * LS :{extensions}"));
    if !extensions.is_empty() {
        world.receive(&format!(":irc.test CAP * ACK :{extensions}"));
    }
    for line in ["001 ada :Welcome", "005 ada CASEMAPPING=ascii :are supported", "422 ada :No"] {
        world.receive(&format!(":irc.test {line}"));
    }
    world.receive(":ada!a@test JOIN #rust");
    world.receive(":irc.test 353 ada = #rust :ada @ben carl");
    world.receive(":irc.test 366 ada #rust :End");
    world.wait(20);
    world.effects.clear();
    world
}

/// The nicks of each notice for a chat since the last call.
fn writers(world: &mut World, name: &str) -> Vec<Vec<String>> {
    let effects = std::mem::take(&mut world.effects);
    let notices = effects.into_iter().filter_map(|effect| match effect {
        Effect::Notice { notice: Notice::Typing { chat, nicks, .. }, .. } if chat == name => {
            Some(nicks)
        }
        _ => None,
    });
    notices.collect()
}

fn typing(world: &mut World, nick: &str, chat: &str, typing: &str) {
    world.receive(&format!("@+typing={typing} :{nick}!x@test TAGMSG {chat}"));
}

fn write(world: &mut World, chat: &str, is_active: bool) {
    let (network, chat) = ("Test".to_owned(), chat.to_owned());
    world.request(Request::Typing { network, chat, is_active });
}

fn allow(world: &mut World) {
    let privacy = PrivacySettings { send_typing: true, ..PrivacySettings::default() };
    let preferences = Preferences { privacy, ..Preferences::default() };
    world.request(Request::ChangePreferences { preferences });
    world.effects.clear();
}

/// What the server got since the last call.
fn sent(world: &mut World) -> Vec<String> {
    let effects = std::mem::take(&mut world.effects);
    let lines = effects.into_iter().filter_map(|effect| match effect {
        Effect::Send { bytes, .. } => Some(String::from_utf8(bytes).unwrap().trim_end().to_owned()),
        _ => None,
    });
    lines.filter(|line| line.contains("TAGMSG")).collect()
}

#[test]
fn windows_hear_who_writes_until_the_message_comes() {
    let mut world = online("message-tags");
    typing(&mut world, "ben", "#rust", "active");
    assert_eq!(writers(&mut world, "#rust"), [["ben"]]);
    typing(&mut world, "carl", "#RUST", "active");
    assert_eq!(writers(&mut world, "#rust"), [["ben", "carl"]]);
    typing(&mut world, "ben", "#rust", "active");
    assert_eq!(writers(&mut world, "#rust").len(), 0, "nothing is new");
    world.receive(":BEN!x@test PRIVMSG #rust :hello");
    assert_eq!(writers(&mut world, "#rust"), [["carl"]]);
    typing(&mut world, "carl", "#rust", "done");
    assert_eq!(writers(&mut world, "#rust"), [NOBODY]);
}

#[test]
fn a_notice_ends_by_itself() {
    let mut world = online("message-tags");
    typing(&mut world, "ben", "#rust", "active");
    typing(&mut world, "carl", "#rust", "paused");
    world.effects.clear();
    let next = world.hub.next_tick().unwrap();
    assert!(next <= world.now().at + std::time::Duration::from_secs(6));
    world.wait(5);
    assert_eq!(writers(&mut world, "#rust").len(), 0);
    world.wait(1);
    assert_eq!(writers(&mut world, "#rust"), [["carl"]], "after six seconds without a new one");
    world.wait(23);
    assert_eq!(writers(&mut world, "#rust").len(), 0);
    world.wait(1);
    assert_eq!(writers(&mut world, "#rust"), [NOBODY], "a pause can take thirty seconds");
}

#[test]
fn who_is_gone_no_longer_writes() {
    for line in [
        ":ben!x@test PART #rust",
        ":ben!x@test QUIT :bye",
        ":carl!x@test KICK #rust ben",
        ":ben!x@test NICK benedict",
        ":ada!a@test PART #rust",
    ] {
        let mut world = online("message-tags");
        typing(&mut world, "ben", "#rust", "paused");
        world.effects.clear();
        world.receive(line);
        assert_eq!(writers(&mut world, "#rust"), [NOBODY], "{line}");
    }
    let mut world = online("message-tags");
    typing(&mut world, "ben", "#rust", "paused");
    world.effects.clear();
    world.lose();
    assert_eq!(writers(&mut world, "#rust"), [NOBODY], "the connection ended");
}

#[test]
fn a_notice_opens_no_chat() {
    let mut world = online("message-tags");
    typing(&mut world, "ben", "ada", "active");
    typing(&mut world, "stranger", "#rust", "active");
    assert_eq!(world.effects, []);
    world.receive(":ben!x@test PRIVMSG ada :hello");
    world.effects.clear();
    typing(&mut world, "ben", "ada", "active");
    assert_eq!(writers(&mut world, "ben"), [["ben"]]);
}

#[test]
fn a_new_window_knows_who_writes() {
    let mut world = online("message-tags");
    typing(&mut world, "ben", "#rust", "active");
    world.effects.clear();
    world.act(|hub, _, _| hub.greet(WindowId(2), VERSION));
    assert_eq!(writers(&mut world, "#rust"), [["ben"]]);
}

#[test]
fn others_hear_of_the_user_only_with_permission() {
    let mut world = online("message-tags");
    write(&mut world, "#rust", true);
    assert_eq!(sent(&mut world), NOBODY, "the setting is off at first");
    allow(&mut world);
    write(&mut world, "", true);
    assert_eq!(sent(&mut world), NOBODY, "the page of the network has no people");
    write(&mut world, "#rust", true);
    assert_eq!(sent(&mut world), ["@+typing=active TAGMSG #rust"]);
    write(&mut world, "#rust", false);
    world.wait(3);
    assert_eq!(sent(&mut world), ["@+typing=done TAGMSG #rust"]);
}

#[test]
fn a_server_without_tags_never_hears_of_it() {
    let mut world = online("");
    allow(&mut world);
    write(&mut world, "#rust", true);
    world.wait(10);
    write(&mut world, "#rust", false);
    world.wait(10);
    assert_eq!(sent(&mut world), NOBODY);
    world.hub.window_closed(WINDOW);
}

#[test]
fn a_chat_can_differ_from_the_general_setting() {
    let mut world = online("message-tags");
    let mut preferences = Preferences::default();
    preferences.chat_mut("Test", "#rust").send_typing = Some(true);
    world.request(Request::ChangePreferences { preferences: preferences.clone() });
    world.effects.clear();
    write(&mut world, "#rust", true);
    write(&mut world, "ben", true);
    assert_eq!(sent(&mut world), ["@+typing=active TAGMSG #rust"]);

    preferences.privacy.send_typing = true;
    preferences.chat_mut("Test", "#rust").send_typing = Some(false);
    world.request(Request::ChangePreferences { preferences });
    world.wait(20);
    world.effects.clear();
    write(&mut world, "#rust", true);
    write(&mut world, "ben", true);
    assert_eq!(sent(&mut world), ["@+typing=active TAGMSG ben"]);
}
