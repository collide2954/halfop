//! What the client learns about other people.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::time::Duration;

use halfop_irc::{Client, Event, Failure, Form, Moment, Output, Person, Settings};

/// A client that is online, with a server that the test plays.
struct World {
    client: Client,
    now: Moment,
    sent: Vec<String>,
    events: Vec<Event>,
}

impl World {
    fn online() -> Self {
        let client = Client::new(Settings::new("ada"));
        let mut world = Self { client, now: Moment::now(), sent: Vec::new(), events: Vec::new() };
        world.client.open(true, world.now);
        world.receive(&["001 ada :Welcome", "005 ada CASEMAPPING=rfc1459 :are", "422 ada :No"]);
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

    fn receive(&mut self, lines: &[&str]) {
        for line in lines {
            self.client.receive(format!(":irc.test {line}\r\n").as_bytes(), self.now);
        }
        self.take();
    }

    fn receive_from(&mut self, source: &str, line: &str) {
        self.client.receive(format!(":{source} {line}\r\n").as_bytes(), self.now);
        self.take();
    }

    fn look_up(&mut self, nick: &str) {
        self.client.look_up(nick, self.now);
        self.take();
    }

    /// The answers since the last look. Nothing else may come of them.
    fn people(&mut self) -> Vec<Person> {
        let person = |event| match event {
            Event::Person(person) => person,
            other => panic!("{other:?}"),
        };
        std::mem::take(&mut self.events).into_iter().map(person).collect()
    }
}

#[test]
fn an_answer_has_all_that_the_card_shows() {
    let mut world = World::online();
    world.look_up("Ben[m]");
    world.look_up("ben{m}");
    assert_eq!(world.sent, ["WHOIS Ben[m]"], "one question is enough");
    world.receive(&[
        "311 ada Ben[m] ~ben example.org * :Ben Ado",
        "319 ada Ben[m] :@#rust #secret",
        "312 ada Ben[m] zinc.test :A server",
        "301 ada Ben[m] :at lunch",
        "313 ada Ben[m] :is an IRC operator",
        "335 ada Ben[m] :is a bot",
        "671 ada Ben[m] :is using a secure connection",
        "317 ada Ben[m] 125 1798370000 :seconds idle, signon time",
        "330 ada Ben[m] ben :is logged in as",
        "338 ada Ben[m] 192.0.2.7 :actually using host",
    ]);
    assert_eq!(world.events, [], "the answer is not complete");
    world.receive(&["318 ada Ben[m] :End of /WHOIS list."]);
    let expected = Person {
        nick: "Ben[m]".to_owned(),
        is_online: true,
        account: Some("ben".to_owned()),
        away: Some("at lunch".to_owned()),
        address: Some("~ben@example.org".to_owned()),
        real_name: Some("Ben Ado".to_owned()),
        server: Some("zinc.test".to_owned()),
        is_encrypted: true,
        is_staff: true,
        is_bot: true,
    };
    assert_eq!(world.people(), [expected]);
}

#[test]
fn a_registered_nick_without_the_name_of_its_account_has_the_same_name() {
    let mut world = World::online();
    world.look_up("ben");
    world.receive(&[
        "311 ada ben b h * :B",
        "307 ada ben :is a registered nick",
        "318 ada ben :End",
    ]);
    assert_eq!(world.people()[0].account.as_deref(), Some("ben"));
}

#[test]
fn nobody_with_this_nick_is_an_answer_too() {
    let mut world = World::online();
    world.look_up("ben");
    world.receive(&["401 ada ben :No such nick/channel", "318 ada ben :End of /WHOIS list."]);
    let expected = Person { nick: "ben".to_owned(), ..Person::default() };
    assert_eq!(world.people(), [expected]);
    world.look_up("ben");
    assert_eq!(world.sent, ["WHOIS ben", "WHOIS ben"], "the next question goes out again");
}

#[test]
fn texts_that_nobody_asked_for_stay_with_the_server() {
    let mut world = World::online();
    world.look_up("ben");
    world.receive(&[
        "301 ada cleo :at lunch",
        "401 ada cleo :No such nick/channel",
        "341 ada ben #rust",
    ]);
    let events = &world.events[..];
    let is_shown = matches!(
        events,
        [Event::Answer { .. }, Event::Presence { .. }, Event::Refused { .. }, Event::Answer { .. }]
    );
    assert!(is_shown, "{events:?}");
}

#[test]
fn a_message_to_someone_who_left_is_refused_during_a_question_too() {
    let mut world = World::online();
    world.client.say(7, "ben", "hi", Form::Message, world.now);
    world.look_up("ben");
    world.events.clear();
    world.receive(&["401 ada ben :No such nick/channel"]);
    let refusal = Failure::Refused("No such nick/channel".to_owned());
    assert_eq!(world.events, [Event::NotSent { ticket: 7, failure: refusal }]);
}

#[test]
fn a_lost_answer_does_not_end_all_questions() {
    let mut world = World::online();
    world.look_up("ben");
    world.now.at += Duration::from_secs(9);
    world.look_up("ben");
    assert_eq!(world.sent.len(), 1);
    world.now.at += Duration::from_secs(1);
    world.look_up("ben");
    assert_eq!(world.sent.len(), 2);
}

#[test]
fn the_name_of_a_program_counts_only_as_an_answer() {
    let mut world = World::online();
    let answer = "\u{1}VERSION Irssi 1.4\u{1}";
    world.receive_from("ben!b@h", &format!("NOTICE ada :{answer}"));
    assert_eq!(world.events, []);
    world.client.ask_program("ben", world.now);
    world.client.ask_program("ben", world.now);
    world.take();
    assert_eq!(world.sent, ["PRIVMSG ben \u{1}VERSION\u{1}"]);
    world.receive_from("Ben!b@h", &format!("NOTICE ada :{answer}"));
    let expected = Event::Program { nick: "Ben".to_owned(), text: "Irssi 1.4".to_owned() };
    assert_eq!(world.events, [expected]);
}

#[test]
fn a_question_ends_with_its_connection() {
    let mut world = World::online();
    world.look_up("ben");
    world.client.closed();
    world.client.look_up("ben", world.now);
    world.take();
    assert_eq!(world.sent, ["WHOIS ben"], "nobody answers without a connection");
}

#[test]
fn a_nick_is_never_a_second_command() {
    let mut world = World::online();
    for nick in ["", "ben cleo", "ben,cleo", "b*", "b?n", "#rust"] {
        world.look_up(nick);
    }
    assert_eq!(world.sent, [""; 0]);
}

#[test]
fn a_new_nick_and_a_farewell_come_once_for_all_channels() {
    let mut world = World::online();
    for channel in ["#gtk", "#rust"] {
        world.receive_from("ada!a@h", &format!("JOIN {channel}"));
        world.receive(&[&format!("353 ada = {channel} :ada ben"), &format!("366 ada {channel} :")]);
    }
    world.events.clear();
    world.receive_from("ben!b@h", "NICK benny");
    world.receive_from("benny!b@h", "QUIT :bye");
    world.receive_from("ada!a@h", "NICK ada_");
    let others = |event: &Event| matches!(event, Event::Renamed { .. } | Event::Gone { .. });
    let events: Vec<_> = world.events.iter().filter(|event| others(event)).collect();
    let renamed = Event::Renamed { from: "ben".to_owned(), to: "benny".to_owned() };
    assert_eq!(events, [&renamed, &Event::Gone { nick: "benny".to_owned() }]);
}

#[test]
fn a_message_tells_where_its_writer_is() {
    let mut world = World::online();
    world.receive_from("ben!~b@example.org", "PRIVMSG ada :hello");
    world.receive_from("cleo", "PRIVMSG ada :hello");
    let addresses: Vec<_> = world
        .events
        .iter()
        .map(|event| match event {
            Event::Line { line, .. } => line.address.as_deref(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(addresses, [Some("~b@example.org"), None]);
}

/// The lines with `MONITOR` that the server got since the last look.
fn watches(world: &mut World) -> Vec<String> {
    world.take();
    std::mem::take(&mut world.sent)
}

#[test]
fn the_server_tells_when_people_come_and_go() {
    let mut world = World::online();
    let nicks = |nicks: &[&str]| nicks.iter().map(|nick| (*nick).to_owned()).collect::<Vec<_>>();
    world.client.watch(nicks(&["ben"]), world.now);
    assert_eq!(watches(&mut world), [""; 0], "this server cannot do it");
    world.receive(&["005 ada MONITOR=3 :are supported"]);
    world.client.watch(nicks(&["ben", "cleo[m]"]), world.now);
    assert_eq!(watches(&mut world), ["MONITOR + ben,cleo[m]"]);
    world.client.watch(nicks(&["Cleo{m}", "dana", "erin", "frida"]), world.now);
    assert_eq!(
        watches(&mut world),
        ["MONITOR - ben", "MONITOR + dana,erin"],
        "the list has a limit"
    );
    world.receive(&["730 ada :Cleo[m]!c@h,dana!d@h", "731 ada :erin", "734 ada 3 frida :Full"]);
    let is = |nick: &str, is_online| Event::Presence { nick: nick.to_owned(), is_online };
    assert_eq!(world.events, [is("Cleo[m]", true), is("dana", true), is("erin", false)]);

    // The next connection has a new list.
    world.client.closed();
    world.client.open(true, world.now);
    world.receive(&["001 ada :Welcome", "005 ada MONITOR :are supported", "422 ada :No"]);
    let sent = watches(&mut world);
    assert_eq!(sent.last().unwrap(), "MONITOR + Cleo{m},dana,erin,frida");
}

#[test]
fn many_people_need_several_lines() {
    let mut world = World::online();
    world.receive(&["005 ada MONITOR=100 :are supported"]);
    let nicks = (0..100).map(|number| format!("a_long_nick_{number}")).collect();
    world.client.watch(nicks, world.now);
    // The client does not send all of them at the same moment.
    let mut sent = watches(&mut world);
    for _ in 0..20 {
        world.now.at += Duration::from_secs(2);
        world.client.tick(world.now);
        sent.extend(watches(&mut world));
    }
    let lines: Vec<_> = sent.iter().filter(|line| line.starts_with("MONITOR + ")).collect();
    assert!(lines.len() > 1 && lines.iter().all(|line| line.len() < 450), "{lines:?}");
    let count: usize = lines.iter().map(|line| line.split(',').count()).sum();
    assert_eq!(count, 100);
}
