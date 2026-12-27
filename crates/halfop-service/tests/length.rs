//! Tests how a text becomes messages that a server does not cut.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Notice, VERSION, length};
use halfop_service::hub::{Effect, WindowId};
use world::World;

/// The number of bytes that the windows heard of last.
fn room(world: &World) -> Option<usize> {
    let mut notices = world.effects.iter().rev();
    notices.find_map(|effect| match effect {
        Effect::Notice { notice: Notice::Room { network, bytes }, .. } if network == "Test" => {
            Some(*bytes)
        }
        _ => None,
    })
}

/// The messages that went to the server.
fn sent(world: &World) -> Vec<String> {
    let lines = world.effects.iter().filter_map(|effect| match effect {
        Effect::Send { bytes, .. } => Some(String::from_utf8(bytes.clone()).unwrap()),
        _ => None,
    });
    lines.filter(|line| line.starts_with("PRIVMSG")).collect()
}

#[test]
fn windows_know_how_long_a_message_can_be() {
    let mut world = World::online();
    world.act(|hub, _, _| hub.greet(WindowId(2), VERSION));
    // Others get ":ada!a@test PRIVMSG #rust :text" with the end of the line in 512 bytes.
    let frame = |nick: &str, address: &str| format!(":{nick}!{address} PRIVMSG  :\r\n").len();
    assert_eq!(room(&world), Some(512 - frame("ada", "a@test")));

    world.effects.clear();
    world.receive(":ada!a@test NICK ada_lovelace");
    assert_eq!(room(&world), Some(512 - frame("ada_lovelace", "a@test")));
    world.effects.clear();
    world.receive(":ada_lovelace!a@test CHGHOST a user/ada/of/a/project");
    assert_eq!(room(&world), Some(512 - frame("ada_lovelace", "a@user/ada/of/a/project")));
    world.effects.clear();
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    assert_eq!(room(&world), None, "nothing is new");
}

#[test]
fn a_long_text_uses_the_whole_space() {
    let mut world = World::online();
    world.act(|hub, _, _| hub.greet(WindowId(2), VERSION));
    let limit = length::limit(room(&world).unwrap(), "#rust", false);
    world.effects.clear();
    world.say("#rust", &format!("a {} rest", "b".repeat(limit - 2)));
    let messages = sent(&world);
    assert_eq!(messages.len(), 2);
    assert_eq!(format!(":ada!a@test {}", messages[0]).len(), 512);
    assert_eq!(messages[1], "PRIVMSG #rust rest\r\n");

    world.effects.clear();
    let text = format!("{} https://example.org/{}", "word ".repeat(80).trim(), "b".repeat(200));
    world.say("#rust", &text);
    let messages = sent(&world);
    assert_eq!(messages.len(), 2);
    assert!(
        messages[1].starts_with("PRIVMSG #rust :https://")
            || messages[1].starts_with("PRIVMSG #rust https://")
    );
}

#[test]
fn a_link_longer_than_a_message_comes_back() {
    let mut world = World::online();
    let text = format!("see https://example.org/{}", "b".repeat(600));
    world.say("#rust", &text);
    assert_eq!(sent(&world), [""; 0]);
    assert_eq!(world.returned(), [(&*text, "This link is too long for one message")]);
}
