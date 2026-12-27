//! A test of the journal has a program of its own. `tracing` remembers for the whole program that nobody reads an
//! event, so another test at the same time could hide it.
#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the tests of the hub use the rest")]
mod world;

use std::io;
use std::sync::{Arc, Mutex};

use tracing_subscriber::layer::SubscriberExt as _;
use world::World;

/// Collects what the background part writes to the journal.
#[derive(Clone, Default)]
struct Journal(Arc<Mutex<Vec<u8>>>);

impl io::Write for Journal {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_journal_has_events_without_nicks_and_texts() {
    let journal = Journal::default();
    let writer = journal.clone();
    let log = tracing_subscriber::fmt::layer()
        .with_writer(move || writer.clone())
        .without_time()
        .with_target(false)
        .with_ansi(false);
    let _guard = tracing::subscriber::set_default(tracing_subscriber::registry().with(log));

    let mut world = World::online();
    world.say("#rust", "a private word");
    world.receive(":ben!b@test PRIVMSG ada :another private word");
    world.receive(":irc.test 404 ada #rust :ada cannot write here");
    world.lose();
    world.act(|hub, _, now| hub.wake(now));
    world.connect();
    world.receive(":irc.test 904 ada :The password of ada is wrong");
    let journal = String::from_utf8(journal.0.lock().unwrap().clone()).unwrap();
    assert_eq!(
        journal.lines().map(str::trim).collect::<Vec<_>>(),
        [
            "INFO Test: connecting to irc.test on port 6697 with TLS",
            "INFO Test: online",
            "INFO Test: the server refused an action with 404",
            "WARN Test: lost. The next attempt is in 2 s",
            "INFO The computer or its network is back",
            "INFO Test: connecting to irc.test on port 6697 with TLS",
            "WARN Test: the server refused the login with 904",
            "INFO Test: disconnected",
            "WARN Test: waiting for the user",
        ]
    );
}
