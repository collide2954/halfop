//! The list of all channels of a server.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Notice, Request};
use world::World;

const DAY: u64 = 24 * 60 * 60 * 1_000;

/// What a window gets for the list, in short.
#[derive(Debug, PartialEq, Eq)]
enum Heard {
    First(Vec<String>),
    More(Vec<String>),
    /// The list has a time, more is on its way, and the problem.
    State(bool, bool, Option<String>),
    /// The list waits for the word of the user.
    Question,
}

fn open(world: &mut World, is_new: bool) -> Vec<Heard> {
    world.effects.clear();
    world.request(Request::Channels { network: "Test".to_owned(), is_new });
    heard(world)
}

fn heard(world: &mut World) -> Vec<Heard> {
    let notices = world.notices().into_iter().filter_map(|notice| match notice {
        Notice::Channels { is_first, channels, .. } => {
            let names = channels
                .iter()
                .map(|channel| format!("{} {} {}", channel.name, channel.members, channel.topic));
            let names = names.collect();
            Some(if *is_first { Heard::First(names) } else { Heard::More(names) })
        }
        Notice::ListState { is_metered: true, .. } => Some(Heard::Question),
        Notice::ListState { time, is_loading, problem, .. } => {
            Some(Heard::State(time.is_some(), *is_loading, problem.clone()))
        }
        _ => None,
    });
    let heard = notices.collect();
    world.effects.clear();
    heard
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

/// The server sends a list with these channels.
fn serve(world: &mut World, channels: &[&str]) -> Vec<Heard> {
    for channel in channels {
        world.receive(&format!(":irc.test 322 ada {channel} 7 : \u{2}A\u{2} topic"));
    }
    world.receive(":irc.test 323 ada :End");
    heard(world)
}

#[test]
fn the_first_list_comes_from_the_server_and_the_next_one_from_the_disk() {
    let mut world = World::online();
    assert_eq!(open(&mut world, false), [Heard::State(false, true, None)]);
    let rust = || Heard::First(names(&["#rust 7 A topic"]));
    assert_eq!(serve(&mut world, &["#rust"]), [rust(), Heard::State(true, false, None)]);
    assert_eq!(open(&mut world, false), [rust(), Heard::State(true, false, None)]);
    world.lose();
    assert_eq!(open(&mut world, false), [rust(), Heard::State(true, false, None)]);
}

#[test]
fn an_old_list_stays_until_the_new_one_is_complete() {
    let mut world = World::online();
    open(&mut world, false);
    serve(&mut world, &["#rust"]);
    world.milliseconds += DAY + 1_000;
    let old = Heard::First(names(&["#rust 7 A topic"]));
    assert_eq!(open(&mut world, false), [old, Heard::State(true, true, None)]);
    let channels: Vec<_> = (0..1_500).map(|number| format!("#{number}")).collect();
    let channels: Vec<_> = channels.iter().map(String::as_str).collect();
    let heard = serve(&mut world, &channels);
    let [Heard::First(first), Heard::More(more), Heard::State(true, false, None)] = &heard[..]
    else {
        panic!("{heard:?}");
    };
    assert_eq!((first.len(), more.len()), (1_000, 500));
}

#[test]
fn the_user_can_ask_for_a_new_list() {
    let mut world = World::online();
    open(&mut world, false);
    serve(&mut world, &["#rust"]);
    assert_eq!(open(&mut world, true), [Heard::State(true, true, None)]);
    let gtk = Heard::First(names(&["#gtk 7 A topic"]));
    assert_eq!(serve(&mut world, &["#gtk"]), [gtk, Heard::State(true, false, None)]);
}

#[test]
fn a_refused_list_leaves_the_earlier_one() {
    let mut world = World::online();
    open(&mut world, false);
    serve(&mut world, &["#rust"]);
    open(&mut world, true);
    world.receive(":irc.test 263 ada LIST :Please wait a while");
    let text = Some("Please wait a while".to_owned());
    assert_eq!(heard(&mut world), [Heard::State(true, false, text)]);
    let rust = Heard::First(names(&["#rust 7 A topic"]));
    assert_eq!(open(&mut world, false), [rust, Heard::State(true, false, None)]);
}

#[test]
fn a_lost_connection_ends_a_list() {
    let mut world = World::online();
    open(&mut world, false);
    world.receive(":irc.test 322 ada #rust 7 :");
    world.lose();
    let text = Some("The server stopped sending the list".to_owned());
    let part = Heard::First(names(&["#rust 7 "]));
    assert_eq!(heard(&mut world), [part, Heard::State(false, false, text)]);
    let text = Some("You are not connected to this network".to_owned());
    assert_eq!(open(&mut world, false), [Heard::State(false, false, text)]);
}

#[test]
fn a_server_without_channels_has_an_empty_list() {
    let mut world = World::online();
    open(&mut world, false);
    assert_eq!(serve(&mut world, &[]), [Heard::First(Vec::new()), Heard::State(true, false, None)]);
}

#[test]
fn a_window_that_comes_later_gets_the_parts_before() {
    let mut world = World::online();
    open(&mut world, false);
    for number in 0..1_000 {
        world.receive(&format!(":irc.test 322 ada #{number} 7 :"));
    }
    let other = halfop_service::hub::WindowId(2);
    let request = Request::Channels { network: "Test".to_owned(), is_new: false };
    world.effects.clear();
    world.act(|hub, _, now| hub.request(other, request, now));
    let heard = heard(&mut world);
    let [Heard::First(channels), Heard::State(false, true, None)] = &heard[..] else {
        panic!("{heard:?}");
    };
    assert_eq!(channels.len(), 1_000);
}

#[test]
fn a_metered_connection_loads_a_list_only_for_the_word_of_the_user() {
    let mut world = World::online();
    world.act(|hub, _, now| hub.set_metered(true, now));
    assert_eq!(open(&mut world, false), [Heard::Question]);
    assert_eq!(open(&mut world, true), [Heard::State(false, true, None)]);
    let _ = serve(&mut world, &["#one"]);
    // An old list stays as it is.
    world.milliseconds += DAY + 1_000;
    let one = Heard::First(names(&["#one 7 A topic"]));
    assert_eq!(open(&mut world, false), [one, Heard::State(true, false, None)]);
    world.act(|hub, _, now| hub.set_metered(false, now));
    assert_eq!(open(&mut world, false)[1], Heard::State(true, true, None));
}
