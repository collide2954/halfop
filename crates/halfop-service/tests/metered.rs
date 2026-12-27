//! What Halfop does on a metered connection.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Notice, Preferences, Request, State, WhenMetered};
use halfop_service::hub::Effect;
use world::World;

fn choose(world: &mut World, when_metered: WhenMetered) {
    let mut preferences = Preferences::default();
    preferences.connections.when_metered = when_metered;
    world.request(Request::ChangePreferences { preferences });
}

fn meter(world: &mut World, is_metered: bool) {
    world.effects.clear();
    world.act(|hub, _, now| hub.set_metered(is_metered, now));
}

/// Whether the network is offline to save data.
fn saves(world: &World) -> bool {
    let networks = world.notices().into_iter().rev().find_map(|notice| match notice {
        Notice::Network { network } => Some(network.saves_data && network.state == State::Offline),
        _ => None,
    });
    networks.unwrap()
}

fn opens(world: &World) -> usize {
    world.effects.iter().filter(|effect| matches!(effect, Effect::Open { .. })).count()
}

#[test]
fn chat_goes_on_without_another_choice() {
    let mut world = World::online();
    meter(&mut world, true);
    assert_eq!(world.sent(), [""; 0]);
}

#[test]
fn the_network_comes_back_with_another_connection() {
    let mut world = World::online();
    choose(&mut world, WhenMetered::Disconnect);
    meter(&mut world, true);
    assert_eq!(world.sent(), ["QUIT"]);
    assert!(saves(&world));
    // The computer wakes up at the same place.
    world.effects.clear();
    world.act(|hub, _, now| hub.wake(now));
    assert_eq!(opens(&world), 0);
    meter(&mut world, false);
    assert_eq!(opens(&world), 1);
}

#[test]
fn a_network_that_the_user_connects_stays() {
    let mut world = World::online();
    choose(&mut world, WhenMetered::Disconnect);
    meter(&mut world, true);
    world.effects.clear();
    world.request(Request::Connect { network: "Test".to_owned() });
    assert_eq!(opens(&world), 1);
    meter(&mut world, true);
    assert!(world.effects.is_empty(), "the user knows it");
}

#[test]
fn a_network_that_the_user_left_does_not_come_back() {
    let mut world = World::online();
    choose(&mut world, WhenMetered::Disconnect);
    world.request(Request::Disconnect { network: "Test".to_owned(), until: None });
    assert!(!saves(&world), "the connection is not the reason");
    meter(&mut world, true);
    meter(&mut world, false);
    assert_eq!(opens(&world), 0);

    let mut world = World::online();
    choose(&mut world, WhenMetered::Disconnect);
    meter(&mut world, true);
    world.request(Request::GoOffline);
    meter(&mut world, false);
    assert_eq!(opens(&world), 0, "the user left all networks after that");
}

#[test]
fn the_choice_works_at_once_and_after_a_restart() {
    let mut world = World::online();
    meter(&mut world, true);
    choose(&mut world, WhenMetered::Disconnect);
    assert!(saves(&world));
    world.restart();
    assert_eq!(opens(&world), 0);
    meter(&mut world, true);
    assert_eq!(opens(&world), 0);
    choose(&mut world, WhenMetered::LoadLess);
    assert_eq!(opens(&world), 1);
}
