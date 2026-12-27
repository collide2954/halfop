#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::time::{Duration, Instant};

use halfop_irc::{Client, Event, Kind, Line, Login, Moment, Output, Settings};

/// A client with a server that the test plays.
struct World {
    client: Client,
    start: Instant,
    seconds: u64,
    sent: Vec<String>,
    events: Vec<Event>,
    is_closed: bool,
}

impl World {
    fn new(settings: Settings) -> Self {
        let mut world = Self {
            client: Client::new(settings),
            start: Instant::now(),
            seconds: 0,
            sent: Vec::new(),
            events: Vec::new(),
            is_closed: false,
        };
        world.client.open(world.now());
        world.take();
        world
    }

    /// A client that is online and in `#rust` with ada, ben and cleo.
    fn in_channel(extensions: &str) -> Self {
        let mut settings = Settings::new("ada");
        settings.channels = vec!["#rust".to_owned()];
        settings.version = Some("Halfop 1".to_owned());
        let mut world = Self::new(settings);
        world.receive(&format!(":irc.test CAP * LS :{extensions}"));
        if !extensions.is_empty() {
            world.receive(&format!(":irc.test CAP * ACK :{extensions}"));
        }
        world.welcome("ada");
        world.receive(":ada!~a@home.test JOIN #rust");
        world.receive(":irc.test 353 ada = #rust :@ada +ben cleo");
        world.receive(":irc.test 366 ada #rust :End");
        world.sent.clear();
        world.events.clear();
        world
    }

    fn welcome(&mut self, nick: &str) {
        self.receive(&format!(":irc.test 001 {nick} :Welcome"));
        self.receive(&format!(":irc.test 005 {nick} NETWORK=Test PREFIX=(ohv)@%+ :are supported"));
        self.receive(&format!(":irc.test 422 {nick} :No message"));
    }

    fn now(&self) -> Moment {
        Moment {
            at: self.start + Duration::from_secs(self.seconds),
            time: jiff::Timestamp::from_second(1_000 + i64::try_from(self.seconds).unwrap())
                .unwrap(),
        }
    }

    fn take(&mut self) {
        while let Some(output) = self.client.poll() {
            match output {
                Output::Send(bytes) => {
                    let text = String::from_utf8(bytes).unwrap();
                    self.sent.push(text.strip_suffix("\r\n").unwrap().to_owned());
                }
                Output::Event(event) => self.events.push(event),
                Output::Close => self.is_closed = true,
            }
        }
    }

    fn receive(&mut self, line: &str) {
        self.client.receive(format!("{line}\r\n").as_bytes(), self.now());
        self.take();
    }

    fn act(&mut self, action: impl FnOnce(&mut Client, Moment)) {
        let now = self.now();
        action(&mut self.client, now);
        self.take();
    }

    fn wait(&mut self, seconds: u64) {
        for _ in 0..seconds {
            self.seconds += 1;
            self.act(Client::tick);
        }
    }

    fn lines(&self) -> Vec<(&str, &Line)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Line { chat, line } => Some((chat.as_str(), line)),
                _ => None,
            })
            .collect()
    }

    fn texts(&self) -> Vec<String> {
        self.lines()
            .iter()
            .map(|(chat, line)| format!("{chat} {} {}", line.nick, line.text))
            .collect()
    }

    fn members(&self) -> Vec<String> {
        let channel = self.client.channel("#rust").unwrap();
        channel
            .members(self.client.support())
            .iter()
            .map(|member| format!("{}{}", member.signs, member.nick))
            .collect()
    }
}

#[test]
fn a_client_introduces_itself_and_joins_its_channels() {
    let mut settings = Settings::new("ada");
    settings.channels = vec!["#rust".to_owned(), "#gtk".to_owned()];
    let mut world = World::new(settings);
    assert_eq!(world.sent, ["CAP LS 302", "NICK ada", "USER ada 0 * ada"]);
    world.sent.clear();
    world.receive(":irc.test CAP * LS * :multi-prefix sasl=PLAIN,EXTERNAL");
    assert!(world.sent.is_empty(), "the list is not complete");
    world.receive(":irc.test CAP * LS :server-time unknown/thing");
    assert_eq!(world.sent, ["CAP REQ :multi-prefix server-time"]);
    world.receive(":irc.test CAP * ACK :multi-prefix server-time");
    world.sent.clear();
    world.welcome("ada");
    assert_eq!(world.sent, ["JOIN #rust", "JOIN #gtk"]);
    assert!(world.events.contains(&Event::Online { nick: "ada".to_owned() }));
    assert!(world.events.contains(&Event::Network { name: "Test".to_owned() }));
}

#[test]
fn a_login_comes_before_the_client_is_visible() {
    let mut settings = Settings::new("ada");
    settings.login = Some(Login { account: "ada".to_owned(), password: "secret".to_owned() });
    let mut world = World::new(settings);
    world.receive(":irc.test CAP * LS :sasl=PLAIN");
    world.receive(":irc.test CAP * ACK :sasl");
    assert_eq!(world.sent.last().unwrap(), "AUTHENTICATE PLAIN");
    world.receive("AUTHENTICATE +");
    assert_eq!(world.sent.last().unwrap(), "AUTHENTICATE YWRhAGFkYQBzZWNyZXQ=");
    assert!(!world.sent.contains(&"CAP END".to_owned()));
    world.receive(":irc.test 903 ada :SASL authentication successful");
    assert_eq!(world.sent.last().unwrap(), "CAP END");
}

#[test]
fn a_long_password_is_sent_in_parts() {
    let mut settings = Settings::new("ada");
    // The answer has exactly 400 letters, so an empty part has to follow.
    settings.login = Some(Login { account: "ada".to_owned(), password: "x".repeat(292) });
    let mut world = World::new(settings);
    world.receive(":irc.test CAP * LS :sasl");
    world.receive(":irc.test CAP * ACK :sasl");
    world.sent.clear();
    world.receive("AUTHENTICATE +");
    assert_eq!(world.sent.len(), 2);
    assert_eq!(world.sent[0].len(), "AUTHENTICATE ".len() + 400);
    assert_eq!(world.sent[1], "AUTHENTICATE +");
}

#[test]
fn a_refused_login_ends_the_connection() {
    let login = Some(Login { account: "ada".to_owned(), password: "wrong".to_owned() });
    let mut world = World::new(Settings { login: login.clone(), ..Settings::new("ada") });
    world.receive(":irc.test CAP * LS :sasl");
    world.receive(":irc.test CAP * ACK :sasl");
    world.receive(":irc.test 904 ada :SASL authentication failed");
    let text = "SASL authentication failed".to_owned();
    assert_eq!(world.events, [Event::LoginRefused { code: Some(904), text }]);
    assert!(world.is_closed);

    let mut world = World::new(Settings { login, ..Settings::new("ada") });
    world.receive(":irc.test CAP * LS :server-time");
    world.receive(":irc.test CAP * ACK :server-time");
    assert!(world.is_closed, "a login must not be skipped in silence");
}

#[test]
fn a_password_stays_out_of_the_debug_text() {
    let login = Login { account: "ada".to_owned(), password: "secret".to_owned() };
    assert!(!format!("{login:?}").contains("secret"));
}

#[test]
fn a_taken_nick_leads_to_the_second_one() {
    let mut settings = Settings::new("ada");
    settings.second_nick = Some("ada2".to_owned());
    let mut world = World::new(settings);
    world.sent.clear();
    for _ in 0..3 {
        world.receive(":irc.test 433 * ada :Nickname is already in use");
    }
    assert_eq!(world.sent, ["NICK ada2", "NICK ada_", "NICK ada__"]);
    world.welcome("ada__");
    assert_eq!(world.client.nick(), "ada__");
}

#[test]
fn members_come_and_go() {
    let mut world = World::in_channel("");
    assert_eq!(world.members(), ["@ada", "+ben", "cleo"]);
    world.receive(":dana!d@test JOIN #RUST");
    world.receive(":irc.test MODE #rust +ho-v cleo dana ben");
    assert_eq!(world.members(), ["@ada", "@dana", "%cleo", "ben"]);
    world.receive(":irc.test MODE #rust +bl-h *!*@bad.test 10 cleo");
    assert_eq!(world.members(), ["@ada", "@dana", "ben", "cleo"]);
    world.receive(":ben!b@test NICK :benny");
    world.receive(":cleo!c@test QUIT :bye");
    world.receive(":ada!~a@home.test KICK #rust dana :spam");
    assert_eq!(world.members(), ["@ada", "benny"]);
    let kinds: Vec<_> = world.lines().iter().map(|(_, line)| line.kind.clone()).collect();
    let kick = Kind::Kick { who: "dana".to_owned() };
    assert_eq!(kinds, [Kind::Join, Kind::Mode, Kind::Mode, Kind::Nick, Kind::Quit, kick]);
}

#[test]
fn a_new_list_of_members_replaces_the_old_one() {
    let mut world = World::in_channel("");
    world.receive(":irc.test 353 ada = #rust :@ada");
    world.receive(":irc.test 353 ada = #rust :@+dana!d@test");
    world.receive(":irc.test 366 ada #rust :End");
    assert_eq!(world.members(), ["@ada", "@+dana"]);
}

#[test]
fn a_message_lands_in_its_chat() {
    let mut world = World::in_channel("");
    world.receive(":ben!b@test PRIVMSG #rust :hello");
    world.receive(":ben!b@test PRIVMSG @#rust :only for operators");
    world.receive(":ben!b@test PRIVMSG ada :a private word");
    world.receive(":ben!b@test PRIVMSG #rust :\u{1}ACTION waves\u{1}");
    world.receive(":NickServ!s@services NOTICE ada :registered");
    world.receive(":irc.test NOTICE ada :a word of the server");
    assert_eq!(
        world.texts(),
        [
            "#rust ben hello",
            "#rust ben only for operators",
            "ben ben a private word",
            "#rust ben waves",
            "NickServ NickServ registered",
        ]
    );
    let text = "a word of the server".to_owned();
    assert_eq!(world.events.last(), Some(&Event::Server { text }));
}

#[test]
fn a_line_of_a_service_is_marked() {
    let mut world = World::in_channel("");
    world.receive(":ChanServ!ChanServ@services.libera.chat NOTICE ada :[#rust] Welcome");
    world.receive(":alis!alis@services.libera.chat NOTICE ada :a list");
    world.receive(":nickserv!s@test NOTICE ada :registered");
    world.receive(":ben!b@services-of-ben.test NOTICE ada :hello");
    world.receive(":Observer!b@test NOTICE ada :hello");
    world.act(|client, now| client.say("ChanServ", "help", now));
    world.act(|client, now| client.say("ben", "help", now));
    let marks = world.events.iter().filter_map(|event| match event {
        Event::Line { line, .. } => Some(line.is_service),
        _ => None,
    });
    assert_eq!(marks.collect::<Vec<_>>(), [true, true, true, false, false, true, false]);
}

#[test]
fn a_forwarded_channel_is_not_a_refused_one() {
    let mut world = World::in_channel("");
    world.act(|client, now| client.join("#c++", now));
    world.events.clear();
    world.receive(":irc.test 470 ada #c++ ##c++ :Forwarding to another channel");
    let (from, to) = ("#c++".to_owned(), "##c++".to_owned());
    assert_eq!(world.events, [Event::Forwarded { from, to }]);
    world.act(|client, _| assert_eq!(client.wanted(), ["#rust"]));
}

#[test]
fn only_a_question_for_the_version_gets_an_answer() {
    let mut world = World::in_channel("");
    world.receive(":ben!b@test PRIVMSG ada :\u{1}VERSION\u{1}");
    world.receive(":ben!b@test PRIVMSG ada :\u{1}TIME\u{1}");
    world.receive(":ben!b@test NOTICE ada :\u{1}VERSION other\u{1}");
    assert_eq!(world.sent, ["NOTICE ben :\u{1}VERSION Halfop 1\u{1}"]);
    assert_eq!(world.events, []);
}

#[test]
fn an_own_message_is_shown_once() {
    let mut world = World::in_channel("");
    world.act(|client, now| client.say("#rust", "hello", now));
    assert_eq!(world.texts(), ["#rust ada hello"]);

    let mut world = World::in_channel("echo-message server-time");
    world.act(|client, now| client.say("#rust", "hello", now));
    assert!(world.texts().is_empty(), "the server returns it");
    world.receive("@time=2026-12-27T00:00:00.000Z :ada!~a@home.test PRIVMSG #rust :hello");
    world.receive(":ada!~a@home.test PRIVMSG ben :a private word");
    assert_eq!(world.texts(), ["#rust ada hello", "ben ada a private word"]);
    let (_, line) = world.lines()[0];
    assert!(line.is_own);
    assert_eq!(line.time, "2026-12-27T00:00:00Z".parse().unwrap());
}

#[test]
fn a_long_text_becomes_messages_that_the_server_does_not_cut() {
    let mut world = World::in_channel("");
    let text = "word and more words ".repeat(60);
    world.act(|client, now| client.say("#rust", &format!("first\n\n{text}"), now));
    world.wait(60);
    assert_eq!(world.sent[0], "PRIVMSG #rust first");
    let sent: Vec<_> = world.sent.iter().filter(|line| line.starts_with("PRIVMSG")).collect();
    assert!(sent.len() > 3);
    for line in &sent {
        assert!(format!(":ada!~a@home.test {line}\r\n").len() <= 512);
    }
    let received: String =
        sent[1..].iter().map(|line| line.strip_prefix("PRIVMSG #rust :").unwrap()).collect();
    assert_eq!(received.replace(' ', ""), text.replace(' ', ""));
}

#[test]
fn messages_from_the_history_are_marked() {
    let mut world = World::in_channel("batch server-time");
    world.receive(":irc.test BATCH +1 chathistory #rust");
    world.receive("@batch=1;time=2026-12-26T00:00:00Z :ben!b@test PRIVMSG #rust :old");
    world.receive(":irc.test BATCH -1");
    world.receive("@batch=1 :ben!b@test PRIVMSG #rust :new");
    let old: Vec<_> = world.lines().iter().map(|(_, line)| line.is_old).collect();
    assert_eq!(old, [true, false]);
}

#[test]
fn a_client_returns_to_its_channels_after_a_lost_connection() {
    let mut world = World::in_channel("");
    world.act(|client, now| client.join("#gtk", now));
    world.receive(":ada!~a@home.test JOIN #gtk");
    world.act(|client, now| client.leave("#rust", now));
    world.receive(":ada!~a@home.test PART #rust");
    world.events.clear();
    world.act(|client, _| client.closed());
    assert_eq!(world.events, [Event::Left { channel: "#gtk".to_owned() }]);
    assert!(!world.client.is_online());
    world.act(Client::open);
    world.sent.clear();
    world.receive(":irc.test CAP * LS :");
    world.welcome("ada");
    assert_eq!(world.sent, ["CAP END", "JOIN #gtk"]);
}

#[test]
fn a_kick_and_a_refused_channel_wait_for_the_user() {
    let mut world = World::in_channel("");
    world.receive(":ben!b@test KICK #rust ada :no");
    assert_eq!(world.client.wanted(), [""; 0]);
    assert!(world.events.contains(&Event::Left { channel: "#rust".to_owned() }));
    world.act(|client, now| client.join("#secret", now));
    world.receive(":irc.test 473 ada #secret :Cannot join channel (+i)");
    assert_eq!(world.client.wanted(), [""; 0]);
    let (chat, text) = ("#secret".to_owned(), "Cannot join channel (+i)".to_owned());
    let refused = Event::Refused { code: 473, chat, text };
    assert_eq!(world.events.last(), Some(&refused));
}

#[test]
fn a_silent_connection_is_closed() {
    let mut world = World::in_channel("");
    world.wait(89);
    assert_eq!(world.sent, [""; 0]);
    world.wait(1);
    assert_eq!(world.sent, ["PING halfop"]);
    world.wait(20);
    world.receive(":irc.test PONG irc.test halfop");
    world.wait(100);
    assert!(!world.is_closed, "an answer starts the time again");
    world.wait(20);
    assert!(world.is_closed);
}

#[test]
fn a_check_finds_a_dead_connection_soon() {
    let mut world = World::in_channel("");
    world.act(Client::check);
    world.act(Client::check);
    assert_eq!(world.sent, ["PING halfop"]);
    world.wait(30);
    assert!(world.is_closed);
}

#[test]
fn the_next_tick_is_never_in_the_past() {
    let mut world = World::in_channel("");
    for text in 0..9 {
        world.act(|client, now| client.say("#rust", &text.to_string(), now));
    }
    for _ in 0..300 {
        let Some(next) = world.client.next_tick() else { break };
        assert!(next > world.now().at);
        world.wait(1);
    }
}

#[test]
fn a_topic_can_be_empty_again() {
    let mut world = World::in_channel("");
    world.receive(":irc.test 332 ada #rust :About Rust");
    assert_eq!(world.client.channel("#Rust").unwrap().topic, "About Rust");
    world.receive(":ben!b@test TOPIC #rust :");
    assert_eq!(world.client.channel("#rust").unwrap().topic, "");
}

#[test]
fn people_are_away_and_have_accounts() {
    let mut world = World::in_channel("away-notify account-notify extended-join");
    world.receive(":dana!d@test JOIN #rust dana_account :Dana");
    world.receive(":dana!d@test AWAY :lunch");
    world.receive(":ben!b@test ACCOUNT benjamin");
    let channel = world.client.channel("#rust").unwrap();
    let members = channel.members(world.client.support());
    let find = |nick| *members.iter().find(|member| member.nick == nick).unwrap();
    assert!(find("dana").is_away && !find("ben").is_away);
    assert_eq!(find("dana").account.as_deref(), Some("dana_account"));
    assert_eq!(find("ben").account.as_deref(), Some("benjamin"));
}

#[test]
fn the_text_of_a_server_is_for_people() {
    let mut world = World::in_channel("");
    world.events.clear();
    for line in [
        "004 ada irc.test version-1 abc def",
        "252 ada 3 :operators online",
        "265 ada 5 10 :Current local users 5, max 10",
        "375 ada :- irc.test Message of the day -",
        "372 ada :- Welcome to the test",
        "372 ada :-",
        "376 ada :End of /MOTD command.",
    ] {
        world.receive(&format!(":irc.test {line}"));
    }
    let texts = world.events.iter().map(|event| match event {
        Event::Server { text } => text.as_str(),
        other => panic!("{other:?}"),
    });
    assert_eq!(
        texts.collect::<Vec<_>>(),
        ["3 operators online", "Current local users 5, max 10", "Welcome to the test", ""]
    );
}
