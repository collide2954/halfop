//! The list of chats as the user arranges it, and the quiet chats.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Chat, Mute, Notice, Request, Section, VERSION};
use world::World;

const HOUR: i64 = 60 * 60;

/// A world with the channels `#rust`, `#gtk` and `#fedora`, and a conversation with ben.
fn world() -> World {
    let mut world = World::online();
    for channel in ["#gtk", "#fedora"] {
        world.request(Request::Join {
            network: "Test".to_owned(),
            channel: channel.to_owned(),
            password: None,
        });
        world.receive(&format!(":ada!a@test JOIN {channel}"));
    }
    world.knows(&["ben"]);
    world.receive(":ben!b@test PRIVMSG ada :hello");
    world.effects.clear();
    world
}

fn mute(world: &mut World, chat: &str, mute: Option<Mute>) {
    world.request(Request::Mute { network: "Test".to_owned(), chat: chat.to_owned(), mute });
}

fn arrange(world: &mut World, chat: &str, section: Section) {
    let (network, chat) = ("Test".to_owned(), chat.to_owned());
    world.request(Request::Arrange { network, chat, section });
}

fn pin(world: &mut World, chat: &str, place: u32) {
    arrange(world, chat, Section::Pinned { place });
}

/// The chats of the network, as a new window gets them.
fn chats(world: &mut World) -> Vec<Chat> {
    world.effects.clear();
    world.request(Request::Hello { version: VERSION });
    world.networks()[0].chats.clone()
}

fn chat(world: &mut World, name: &str) -> Chat {
    chats(world).into_iter().find(|chat| chat.name == name).unwrap()
}

fn names(world: &mut World) -> String {
    let names: Vec<_> = chats(world).into_iter().map(|chat| chat.name).collect();
    names.join(" ")
}

/// The pinned chats in their order.
fn pins(world: &mut World) -> Vec<String> {
    let chats = chats(world).into_iter();
    let mut pins: Vec<_> = chats
        .filter_map(|chat| match chat.section {
            Section::Pinned { place } => Some((place, chat.name)),
            _ => None,
        })
        .collect();
    pins.sort();
    assert!(pins.iter().map(|(place, _)| *place).eq(0..u32::try_from(pins.len()).unwrap()));
    pins.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn a_quiet_channel_counts_only_mentions_until_its_time_is_over() {
    let mut world = world();
    let until = Some(world.now().time.as_second() + HOUR);
    mute(&mut world, "#rust", Some(Mute { until, has_mentions: false }));
    world.receive(":ben!b@test PRIVMSG #rust :one");
    assert!(!world.chat("#rust").is_new());
    world.receive(":ben!b@test PRIVMSG #rust :ada: two");
    assert_eq!((world.chat("#rust").count(), world.chat("#rust").is_new()), (1, true));
    world.effects.clear();
    let minutes = |world: &World| {
        let next = world.hub.next_tick().unwrap().saturating_duration_since(world.now().at);
        next.as_secs() / 60
    };
    assert!(minutes(&world) <= 60, "the hub wakes up for the end");
    world.milliseconds += (59 * 60 + 58) * 1000;
    world.wait(1);
    assert!(chat(&mut world, "#rust").mute.is_some());
    world.effects.clear();
    world.wait(1);
    assert_eq!(world.chat("#rust").mute, None);
    assert_eq!(world.chat("#rust").unread, 2);
}

#[test]
fn a_quiet_chat_without_an_end_waits_for_the_user_and_survives_a_restart() {
    let mut world = world();
    let quiet = Some(Mute { until: None, has_mentions: true });
    for chat in ["#rust", "ben"] {
        mute(&mut world, chat, quiet);
    }
    world.restart();
    world.accept();
    world.milliseconds += 30 * 24 * 60 * 60 * 1000;
    world.wait(1);
    world.receive(":ben!b@test PRIVMSG #rust :ada: are you there?");
    world.receive(":ben!b@test PRIVMSG ada :psst");
    for (name, count) in [("#rust", 1), ("ben", 2)] {
        let quiet_chat = chat(&mut world, name);
        assert_eq!((quiet_chat.mute, quiet_chat.count()), (quiet, 0), "{name}");
        mute(&mut world, name, None);
        assert_eq!(chat(&mut world, name).count(), count, "{name}");
    }
}

#[test]
fn a_detached_channel_comes_back_with_a_mention() {
    let mut world = world();
    arrange(&mut world, "#rust", Section::Detached);
    world.receive(":ben!b@test PRIVMSG #rust :hello all");
    assert_eq!(world.chat("#rust").section, Section::Detached);
    world.effects.clear();
    world.receive(":ben!b@test PRIVMSG #rust :ada: look");
    let rust = world.chat("#rust");
    assert_eq!((rust.section, rust.mentions, rust.unread), (Section::Network, 1, 2));
    let count = |notice: &&&Notice| matches!(notice, Notice::Chat { .. });
    assert_eq!(world.notices().iter().filter(count).count(), 1, "one notice has all news");
    world.restart();
    assert_eq!(chat(&mut world, "#rust").section, Section::Network);
    assert_eq!(names(&mut world), " #rust #gtk #fedora ben", "it has its old place");
}

#[test]
fn a_detached_channel_that_is_silent_for_mentions_stays_away() {
    let mut world = world();
    arrange(&mut world, "#rust", Section::Detached);
    mute(&mut world, "#rust", Some(Mute { until: None, has_mentions: true }));
    world.receive(":ben!b@test PRIVMSG #rust :ada: look");
    assert_eq!(chat(&mut world, "#rust").section, Section::Detached);
}

#[test]
fn only_a_channel_can_be_detached() {
    let mut world = world();
    arrange(&mut world, "ben", Section::Detached);
    assert_eq!(world.problems(), ["Only a channel can be detached"]);
    world.effects.clear();
    pin(&mut world, "", 0);
    assert_eq!(world.problems().len(), 1, "the page of a network has no other place");
}

#[test]
fn pins_have_one_order_for_all_networks() {
    let mut world = world();
    for (chat, place) in [("#rust", 9), ("ben", 9), ("#gtk", 0)] {
        pin(&mut world, chat, place);
    }
    assert_eq!(pins(&mut world), ["#gtk", "#rust", "ben"]);
    pin(&mut world, "ben", 1);
    assert_eq!(pins(&mut world), ["#gtk", "ben", "#rust"]);
    arrange(&mut world, "#gtk", Section::Network);
    assert_eq!(pins(&mut world), ["ben", "#rust"]);
    world.restart();
    assert_eq!(pins(&mut world), ["ben", "#rust"]);
    world.request(Request::Close { network: "Test".to_owned(), chat: "ben".to_owned() });
    world.receive(":ben!b@test PRIVMSG ada :again");
    assert_eq!(chat(&mut world, "ben").section, Section::Network);
}

#[test]
fn the_user_moves_a_chat_in_its_network() {
    let mut world = world();
    let mut put = |chat: &str, before: Option<&str>| {
        let (network, chat) = ("Test".to_owned(), chat.to_owned());
        world.request(Request::MoveChat { network, chat, before: before.map(str::to_owned) });
        names(&mut world)
    };
    assert_eq!(put("ben", Some("#rust")), " ben #rust #gtk #fedora");
    assert_eq!(put("#rust", None), " ben #gtk #fedora #rust");
    assert_eq!(put("#gtk", Some("#rust")), " ben #fedora #gtk #rust");
    assert_eq!(put("#gtk", Some("#gtk")), " ben #fedora #gtk #rust");
    assert_eq!(put("#rust", Some("")), " ben #fedora #gtk #rust", "the page stays the first");
    assert_eq!(put("", None), " ben #fedora #gtk #rust");
    world.restart();
    assert_eq!(names(&mut world), " ben #fedora #gtk #rust");
}

#[test]
fn everything_counts_as_read_until_the_user_wants_it_back() {
    let mut world = world();
    world.receive(":ben!b@test PRIVMSG #rust :ada: look");
    world.receive(":ben!b@test PRIVMSG #gtk :hello");
    let news = |world: &mut World| {
        let news = ["#rust", "#gtk", "ben"].map(|name| {
            let chat = chat(world, name);
            (chat.unread, chat.mentions)
        });
        (news, chat(world, "#rust").seen)
    };
    let before = news(&mut world);
    assert_eq!(before.0, [(1, 1), (1, 0), (1, 0)]);
    world.request(Request::SeeAll { network: Some("Other".to_owned()) });
    assert_eq!(news(&mut world), before);
    world.request(Request::SeeAll { network: None });
    assert_eq!(news(&mut world).0, [(0, 0); 3]);
    world.receive(":ben!b@test PRIVMSG #rust :and again");
    let line = before.1 + 1;
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    world.request(Request::Unsee { network, chat, line });
    assert_eq!(news(&mut world), ([(2, 1), (0, 0), (0, 0)], before.1));
    world.restart();
    assert_eq!(news(&mut world).1, before.1, "it stays unread");
}
