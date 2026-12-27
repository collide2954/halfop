//! A list of channels that the user pasted.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Notice, Password, Refusal, Request};
use halfop_service::hub::Effect;
use world::{WINDOW, World};

fn join(world: &mut World, channels: &[&str]) {
    let channels = channels.iter().map(|&channel| channel.to_owned()).collect();
    world.request(Request::JoinAll { network: "Test".to_owned(), channels });
}

/// The end of the list, which only the window of the user hears once.
fn end(world: &World) -> Option<(u32, Vec<(&str, &str)>)> {
    let mut ends = world.effects.iter().filter_map(|effect| match effect {
        Effect::Notice { to, notice: Notice::Joined { network, count, refusals } } => {
            assert_eq!((*to, network.as_str()), (Some(WINDOW), "Test"));
            let mut pairs = Vec::new();
            for Refusal { channel, reason } in refusals {
                pairs.push((channel.as_str(), reason.as_str()));
            }
            Some((*count, pairs))
        }
        _ => None,
    });
    let end = ends.next();
    assert!(ends.next().is_none());
    end
}

#[test]
fn the_window_hears_once_which_channels_refused() {
    let mut world = World::online();
    join(&mut world, &["#rust", "#one", "#ops", "#ONE", "#two words", "#secret"]);
    assert_eq!(
        world.sent(),
        ["JOIN #one,#ops,#secret"],
        "each channel once, without the wrong name"
    );
    world.receive(":irc.test 473 ada #ops :Cannot join channel (+i)");
    world.receive(":ada!a@test JOIN #one");
    world.receive(":irc.test 475 ada #secret :Cannot join channel (+k)");
    assert_eq!(end(&world), None);
    world.act(|hub, connection, now| hub.key(connection, "#secret", Ok(None), now));
    let name = ("#two words", "This is not a name of a channel");
    let (ops, secret) = (("#ops", "Cannot join channel (+i)"), ("#secret", "It needs a password"));
    assert_eq!(end(&world), Some((2, vec![name, ops, secret])));
    assert!(world.problems().is_empty(), "the end of the list says it");
    let asks =
        |notice: &&Notice| matches!(notice, Notice::AskPassword { .. } | Notice::Open { .. });
    assert_eq!(world.notices().into_iter().filter(asks).count(), 0, "no chat opens by itself");
}

#[test]
fn a_known_password_opens_a_channel_of_a_list() {
    let mut world = World::online();
    join(&mut world, &["#one", "#secret"]);
    world.receive(":ada!a@test JOIN #one");
    world.receive(":irc.test 475 ada #secret :Cannot join channel (+k)");
    let answer = Ok(Some(Password("known".to_owned())));
    world.act(|hub, connection, now| hub.key(connection, "#secret", answer, now));
    world.receive(":ada!a@test JOIN #secret");
    assert_eq!(end(&world), Some((2, Vec::new())));
}

#[test]
fn a_command_can_have_a_list_with_passwords() {
    let mut world = World::online();
    world.say("#rust", "/join #one,#secret,#other ,right");
    assert_eq!(world.sent(), ["JOIN #one", "JOIN #secret right", "JOIN #other"]);
}

#[test]
fn a_closed_channel_and_a_forwarded_one_do_not_hold_up_the_end() {
    let mut world = World::online();
    join(&mut world, &["#one", "#old", "#late"]);
    world.receive(":irc.test 470 ada #old #new :Forwarding to another channel");
    world.receive(":ada!a@test JOIN #new");
    world.receive(":irc.test 473 ada #one :Cannot join channel (+i)");
    assert_eq!(end(&world), None);
    world.request(Request::Close { network: "Test".to_owned(), chat: "#late".to_owned() });
    assert_eq!(end(&world), Some((1, vec![("#one", "Cannot join channel (+i)")])));
}
