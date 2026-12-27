//! Channels that let nobody in without a password.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Notice, Outside, Password, Request};
use halfop_service::hub::Effect;
use world::{WINDOW, World};

const REFUSAL: &str = ":irc.test 475 ada #secret :Cannot join channel (+k)";

fn join(world: &mut World, password: Option<&str>) {
    let password = password.map(|password| Password(password.to_owned()));
    let (network, channel) = ("Test".to_owned(), "#secret".to_owned());
    world.request(Request::Join { network, channel, password });
}

/// The keyring answers the only question for the password of the channel.
fn answer(world: &mut World, password: Option<&str>) {
    let is_question = |effect: &Effect| {
        matches!(effect, Effect::LoadKey { network, channel, .. }
            if network == "Test" && channel == "#secret")
    };
    assert_eq!(world.effects.iter().filter(|effect| is_question(effect)).count(), 1);
    world.effects.clear();
    let password = password.map(|password| Password(password.to_owned()));
    world.act(|hub, connection, now| hub.key(connection, "#secret", Ok(password), now));
}

/// Whether the window asks its user for a password, and whether the last one was wrong.
fn question(world: &World) -> Option<bool> {
    let mut asked = world.effects.iter().filter_map(|effect| match effect {
        Effect::Notice { to, notice: Notice::AskPassword { channel, is_wrong, .. } } => {
            assert_eq!((*to, channel.as_str()), (Some(WINDOW), "#secret"));
            Some(*is_wrong)
        }
        _ => None,
    });
    let question = asked.next();
    assert_eq!(asked.next(), None);
    question
}

fn stored<'a>(world: &'a World) -> Vec<&'a Password> {
    let password = |effect: &'a Effect| match effect {
        Effect::StoreKey { password, .. } => Some(password),
        _ => None,
    };
    world.effects.iter().filter_map(password).collect()
}

#[test]
fn a_typed_password_goes_to_the_keyring_when_the_channel_takes_it() {
    let mut world = World::online();
    join(&mut world, None);
    world.receive(REFUSAL);
    assert_eq!(question(&world), None, "the keyring can have it");
    answer(&mut world, None);
    assert_eq!(question(&world), Some(false));

    world.effects.clear();
    join(&mut world, Some("wrong"));
    assert_eq!(world.sent(), ["JOIN #secret wrong"]);
    world.receive(REFUSAL);
    assert_eq!((question(&world), stored(&world).len()), (Some(true), 0));

    world.effects.clear();
    join(&mut world, Some("right"));
    assert_eq!(world.sent(), ["JOIN #secret right"]);
    world.receive(":ada!a@test JOIN #secret");
    assert_eq!(stored(&world), [&Password("right".to_owned())]);
    assert_eq!(question(&world), None);
    let is_open =
        |notice: &&Notice| matches!(notice, Notice::Open { chat, .. } if chat == "#secret");
    assert_eq!(world.notices().into_iter().filter(is_open).count(), 1);
}

#[test]
fn a_known_password_needs_no_question() {
    let mut world = World::online();
    join(&mut world, None);
    world.receive(REFUSAL);
    answer(&mut world, Some("known"));
    assert_eq!(world.sent(), ["JOIN #secret known"]);
    world.receive(":ada!a@test JOIN #secret");
    assert_eq!((question(&world), stored(&world).len()), (None, 0), "it is there already");

    // The next connection uses it at once.
    world.lose();
    world.effects.clear();
    world.wait_for_connection();
    world.accept();
    let sent = world.sent();
    assert!(sent.contains(&"JOIN #secret known".to_owned()), "{sent:?}");
}

#[test]
fn a_changed_password_waits_in_the_chat_until_the_user_is_there() {
    let mut world = World::online();
    join(&mut world, Some("old"));
    world.receive(":ada!a@test JOIN #secret");
    world.lose();
    world.wait_for_connection();
    world.accept();
    world.effects.clear();
    world.receive(REFUSAL);
    assert_eq!(question(&world), None, "nobody asked for the channel now");
    assert_eq!(world.chat("#secret").outside, Some(Outside::Password));

    join(&mut world, Some("new"));
    assert_eq!(world.chat("#secret").outside, None, "Halfop is on the way in");
    world.receive(":ada!a@test JOIN #secret");
    assert_eq!(world.chat("#secret").outside, None);
    assert_eq!(stored(&world), [&Password("new".to_owned())]);
}

#[test]
fn a_command_can_have_the_password() {
    let mut world = World::online();
    world.say("#rust", "/join #secret right");
    assert_eq!(world.sent(), ["JOIN #secret right"]);
    world.effects.clear();
    join(&mut world, Some("two words"));
    assert_eq!(world.sent(), Vec::<String>::new());
    assert_eq!(world.problems(), ["The password of a channel cannot contain a space or a comma"]);
}

#[test]
fn a_chat_says_why_the_user_is_not_in_its_channel() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    assert_eq!(world.chat("#rust").outside, None);
    world.receive(":ben!b@test KICK #rust ada :no");
    assert_eq!(world.chat("#rust").outside, Some(Outside::Left));
    let rejoin =
        Request::Join { network: "Test".to_owned(), channel: "#rust".to_owned(), password: None };
    world.request(rejoin.clone());
    assert_eq!(world.chat("#rust").outside, None);
    world.receive(":irc.test 473 ada #rust :Cannot join channel (+i)");
    let reason = "Cannot join channel (+i)".to_owned();
    assert_eq!(world.chat("#rust").outside, Some(Outside::Refused { reason }));

    world.restart();
    world.request(Request::Hello { version: halfop_link::VERSION });
    let chats = &world.networks()[0].chats;
    let rust = chats.iter().find(|chat| chat.name == "#rust").unwrap();
    assert_eq!(rust.outside, Some(Outside::Left), "Halfop no longer tries it");
}

#[test]
fn a_lost_connection_is_no_reason_to_ask() {
    let mut world = World::online();
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    world.lose();
    assert_eq!(world.chat("#rust").outside, None);
}
