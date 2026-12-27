//! The list of all channels of a server.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::time::Duration;

use halfop_irc::{Client, Event, ListEnd, Moment, Output, Settings};

/// A client that is online, with a server that the test plays.
struct World {
    client: Client,
    now: Moment,
    sent: Vec<String>,
    events: Vec<Event>,
}

impl World {
    fn online(features: &str) -> Self {
        let client = Client::new(Settings::new("ada"));
        let mut world = Self { client, now: Moment::now(), sent: Vec::new(), events: Vec::new() };
        world.client.open(true, world.now);
        world.receive("001 ada :Welcome");
        world.receive(&format!("005 ada {features} :are supported"));
        world.receive("422 ada :No message");
        world.sent.clear();
        world.events.clear();
        world
    }

    fn take(&mut self) {
        while let Some(output) = self.client.poll() {
            match output {
                Output::Send(bytes) => {
                    self.sent.push(String::from_utf8(bytes).unwrap().trim_end().to_owned());
                }
                Output::Event(event) => self.events.push(event),
                Output::Close => panic!("the client closes the connection"),
            }
        }
    }

    fn receive(&mut self, line: &str) {
        self.client.receive(format!(":irc.test {line}\r\n").as_bytes(), self.now);
        self.take();
    }

    fn ask(&mut self) {
        self.client.list_channels(self.now);
        self.take();
    }

    fn wait(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.now.at += Duration::from_secs(1);
            self.client.tick(self.now);
        }
        self.take();
    }

    /// The names of the channels in each event, and how the list ended.
    fn result(&self) -> (Vec<Vec<&str>>, Option<&ListEnd>) {
        let mut parts = Vec::new();
        let mut last = None;
        for event in &self.events {
            match event {
                Event::Listed { channels } => {
                    assert!(last.is_none(), "nothing comes after the end");
                    parts.push(channels.iter().map(|channel| channel.name.as_str()).collect());
                }
                Event::ListEnd { end } => last = Some(end),
                other => panic!("unexpected {other:?}"),
            }
        }
        (parts, last)
    }
}

#[test]
fn the_list_has_names_topics_and_the_number_of_members() {
    let mut world = World::online("SAFELIST ELIST=CMNTU");
    world.ask();
    assert_eq!(world.sent, ["LIST"]);
    world.receive("321 ada Channel :Users  Name");
    world.receive("322 ada #rust 812 :[+nt] Rust \u{2}programming\u{2}");
    world.receive("322 ada #gtk 95 :");
    world.receive("322 ada * 4 :");
    world.receive("322 ada #odd many");
    assert!(world.events.is_empty(), "a short list comes in one part");
    world.receive("323 ada :End of /LIST");
    let [Event::Listed { channels }, Event::ListEnd { end: ListEnd::Complete }] = &world.events[..]
    else {
        panic!("{:?}", world.events);
    };
    let found: Vec<_> = channels
        .iter()
        .map(|channel| (channel.name.as_str(), channel.members, channel.topic.as_str()))
        .collect();
    let expected =
        [("#rust", 812, "[+nt] Rust \u{2}programming\u{2}"), ("#gtk", 95, ""), ("#odd", 0, "")];
    assert_eq!(found, expected);
}

#[test]
fn a_server_without_a_safe_list_sends_only_larger_channels() {
    for (features, line) in
        [("ELIST=U", "LIST >2"), ("ELIST=CTU", "LIST >2"), ("ELIST=MN", "LIST"), ("A", "LIST")]
    {
        let mut world = World::online(features);
        world.ask();
        assert_eq!(world.sent, [line], "{features}");
    }
}

#[test]
fn a_long_list_comes_in_parts() {
    let mut world = World::online("SAFELIST");
    world.ask();
    for number in 0..2_500 {
        world.receive(&format!("322 ada #{number} 3 :topic"));
    }
    world.receive("323 ada :End");
    let (parts, end) = world.result();
    assert_eq!(parts.iter().map(Vec::len).collect::<Vec<_>>(), [1_000, 1_000, 500]);
    assert_eq!((parts[0][0], parts[2][499]), ("#0", "#2499"));
    assert_eq!(end, Some(&ListEnd::Complete));
}

#[test]
fn a_second_request_waits_for_the_end_of_the_first() {
    let mut world = World::online("SAFELIST");
    world.ask();
    world.ask();
    assert_eq!(world.sent.len(), 1);
    world.receive("323 ada :End");
    world.ask();
    assert_eq!(world.sent.len(), 2);
}

#[test]
fn a_server_can_refuse_the_list() {
    for line in [
        "263 ada LIST :This command could not be completed, please try again",
        "416 ada LIST :Output too large, truncated",
        "421 ada LIST :Unknown command",
    ] {
        let mut world = World::online("SAFELIST");
        world.ask();
        world.receive("322 ada #rust 812 :Rust");
        world.receive(line);
        let text = line.split_once(" :").unwrap().1;
        let refused = ListEnd::Refused(text.to_owned());
        assert_eq!(world.result(), (vec![vec!["#rust"]], Some(&refused)));
    }
}

#[test]
fn a_silent_server_ends_the_wait() {
    let mut world = World::online("SAFELIST");
    world.ask();
    world.wait(50);
    world.receive("322 ada #rust 812 :Rust");
    world.wait(59);
    assert!(world.events.is_empty(), "each channel is a sign of life");
    world.wait(1);
    assert_eq!(world.result(), (vec![vec!["#rust"]], Some(&ListEnd::Silent)));
    world.events.clear();
    world.receive("323 ada :End");
    assert_eq!(world.result().1, None, "the end of a list that nobody waits for");
}

#[test]
fn the_list_ends_with_the_connection() {
    let mut world = World::online("SAFELIST");
    world.ask();
    world.client.closed();
    world.take();
    assert_eq!(world.result(), (Vec::new(), Some(&ListEnd::Silent)));
    world.events.clear();
    world.ask();
    assert!(world.sent.len() == 1 && world.events.is_empty(), "no server is there to ask");
}
