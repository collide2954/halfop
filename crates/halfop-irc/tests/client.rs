#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::time::{Duration, Instant};

use halfop_irc::{
    Client, Event, Failure, Form, Kind, Line, Login, Moment, Output, Settings, Typing,
};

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
        world.client.open(true, world.now());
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

    /// Starts again on a connection without TLS.
    fn open_without_tls(&mut self) {
        self.act(|client, now| client.open(false, now));
        self.sent.clear();
        self.events.clear();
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
    assert_eq!(world.sent, ["JOIN #rust,#gtk"]);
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

/// A client on a network without SASL, where `NickServ` takes the login.
fn without_sasl(nick: &str) -> World {
    let mut settings = Settings::new("ada");
    settings.channels = vec!["#rust".to_owned()];
    settings.login = Some(Login { account: "ada".to_owned(), password: "secret".to_owned() });
    settings.uses_nickserv = true;
    let mut world = World::new(settings);
    world.receive(":irc.test CAP * LS :");
    assert_eq!(world.sent.last().unwrap(), "CAP END");
    world.sent.clear();
    world.welcome(nick);
    world
}

const LOGIN: &str = "PRIVMSG NickServ :IDENTIFY secret";

fn unanswered(world: &World) -> usize {
    world.events.iter().filter(|event| **event == Event::LoginUnanswered).count()
}

#[test]
fn nickserv_confirms_the_login_before_the_client_joins() {
    let mut world = without_sasl("ada");
    assert_eq!(world.sent, [LOGIN]);
    assert!(world.client.is_joining("#rust"));
    world.sent.clear();
    world.receive(":NickServ!services@services.test NOTICE ada :This nickname is registered");
    assert_eq!(world.sent, [""; 0]);
    world.receive(":NickServ MODE ada :+R");
    assert_eq!(world.sent, ["JOIN #rust"]);
    assert_eq!(world.events.last(), Some(&Event::LoggedIn));
    world.wait(40);
    assert_eq!(unanswered(&world), 0);
}

#[test]
fn another_nick_names_its_account_in_the_login() {
    let world = without_sasl("ada_");
    assert_eq!(world.sent, [format!("{LOGIN} ada")]);
}

#[test]
fn a_network_can_log_the_user_in_by_itself() {
    let mut settings = Settings::new("ada");
    settings.channels = vec!["#rust".to_owned()];
    settings.login = Some(Login { account: "ada".to_owned(), password: "secret".to_owned() });
    settings.uses_nickserv = true;
    let mut world = World::new(settings);
    world.receive(":irc.test CAP * LS :");
    world.receive(":irc.test 001 ada :Welcome");
    world.receive(":NickServ MODE ada :+R");
    world.sent.clear();
    world.receive(":irc.test 422 ada :No message");
    assert_eq!(world.sent, ["JOIN #rust"]);
}

#[test]
fn a_network_with_sasl_needs_no_nickserv() {
    let mut settings = Settings::new("ada");
    settings.channels = vec!["#rust".to_owned()];
    settings.login = Some(Login { account: "ada".to_owned(), password: "secret".to_owned() });
    settings.uses_nickserv = true;
    let mut world = World::new(settings);
    world.receive(":irc.test CAP * LS :sasl");
    world.receive(":irc.test CAP * ACK :sasl");
    world.receive("AUTHENTICATE +");
    world.receive(":irc.test 903 ada :SASL authentication successful");
    world.sent.clear();
    world.welcome("ada");
    assert_eq!(world.sent, ["JOIN #rust"]);
}

#[test]
fn a_wrong_password_for_nickserv_ends_the_connection() {
    for answer in [
        "Identify failed as ada.  You may have entered an incorrect password.",
        "Nickname ada is not registered.  The nickname you specify must be a",
    ] {
        let mut world = without_sasl("ada");
        world.receive(&format!(":NickServ!services@services.test NOTICE ada :{answer}"));
        let text = answer.replace("  ", " ");
        assert!(world.events.contains(&Event::LoginRefused { code: None, text }));
        assert!(world.is_closed);
    }
}

#[test]
fn a_silent_nickserv_leaves_the_decision_to_the_user() {
    let mut world = without_sasl("ada");
    world.sent.clear();
    world.wait(29);
    assert_eq!(unanswered(&world), 0);
    world.wait(31);
    assert_eq!(unanswered(&world), 1);
    assert_eq!(world.sent, [""; 0], "an address must not be visible without a decision");
    assert!(!world.is_closed);
    world.act(Client::join_anyway);
    assert_eq!(world.sent, ["JOIN #rust"]);

    let mut world = without_sasl("ada");
    world.wait(30);
    world.sent.clear();
    world.receive(":NickServ MODE ada :+R");
    assert_eq!(world.sent, ["JOIN #rust"], "a late answer counts too");
}

#[test]
fn absent_services_get_the_login_when_they_return() {
    let mut world = without_sasl("ada");
    world.receive(":irc.test 401 ada NickServ :No such nick/channel");
    assert_eq!(unanswered(&world), 1);
    for _ in 0..5 {
        world.receive(":NickServ!services@services.test NOTICE ada :This nickname is registered");
        world.wait(30);
    }
    let attempts = world.sent.iter().filter(|line| *line == LOGIN).count();
    assert_eq!(attempts, 3, "services count wrong logins");
}

#[test]
fn a_login_through_nickserv_never_becomes_a_line() {
    let mut world = without_sasl("ada");
    world.events.clear();
    world.receive(&format!(":ada!~a@home.test {LOGIN}"));
    assert_eq!(world.lines(), []);
}

#[test]
fn a_channel_that_the_user_opened_before_the_login_is_not_joined_again() {
    let mut world = without_sasl("ada");
    world.act(|client, now| client.join("#gtk", now));
    world.receive(":ada!~a@home.test JOIN #gtk");
    world.sent.clear();
    world.receive(":NickServ MODE ada :+R");
    assert_eq!(world.sent, ["JOIN #rust"]);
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
    for nick in ["ada", "ada2", "ada_"] {
        world.receive(&format!(":irc.test 433 * {nick} :Nickname is already in use"));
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
    let marks = world.events.iter().filter_map(|event| match event {
        Event::Line { line, .. } => Some(line.is_service),
        _ => None,
    });
    assert_eq!(marks.collect::<Vec<_>>(), [true, true, true, false, false]);
}

#[test]
fn a_forwarded_channel_is_not_a_refused_one() {
    let mut world = World::in_channel("");
    world.act(|client, now| client.join("#c++", now));
    world.events.clear();
    world.receive(":irc.test 470 ada #c++ ##c++ :Forwarding to another channel");
    let (from, to) = ("#c++".to_owned(), "##c++".to_owned());
    assert_eq!(world.events, [Event::Forwarded { from, to }]);
    world.act(|client, _| assert_eq!(client.wanted(), ["#rust", "##c++"]));
    world.receive(":irc.test 470 ada #other ##trap :Forwarding to another channel");
    assert_eq!(world.client.wanted(), ["#rust", "##c++"], "nobody asked for it");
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
fn an_own_message_is_confirmed_once() {
    let sent = |ticket, id: Option<&str>| Event::Sent { ticket, id: id.map(str::to_owned) };
    let mut world = World::in_channel("");
    world.act(|client, now| client.say(7, "#rust", "hello", Form::Message, now));
    assert_eq!(
        (&*world.sent, &*world.events),
        (&["PRIVMSG #rust hello".to_owned()][..], &[sent(7, None)][..])
    );

    let mut world = World::in_channel("echo-message message-tags");
    world.act(|client, now| {
        client.say(1, "#rust", "one", Form::Message, now);
        client.say(2, "#rust", "two", Form::Message, now);
        client.say(3, "#Rust", "waves", Form::Action, now);
    });
    assert_eq!(world.events, [], "the server has not returned them");
    // The server takes the colors away, and an answer for the second one is still the second one.
    for (id, text) in [("b", "two"), ("a", "one without colors"), ("c", "\u{1}ACTION waves\u{1}")] {
        world.receive(&format!("@msgid={id} :ada!~a@home.test PRIVMSG #rust :{text}"));
    }
    assert_eq!(world.events, [sent(2, Some("b")), sent(1, Some("a")), sent(3, Some("c"))]);
    world.receive(":ada!~a@home.test PRIVMSG ben :from another program");
    assert_eq!(world.texts(), ["ben ada from another program"]);
}

#[test]
fn a_refused_message_has_its_reason() {
    let failure = Failure::Refused("You are muted".to_owned());
    let refused = |ticket| Event::NotSent { ticket, failure: failure.clone() };
    for extensions in ["", "echo-message"] {
        let mut world = World::in_channel(extensions);
        world.act(|client, now| client.say(1, "#rust", "fine", Form::Message, now));
        if !extensions.is_empty() {
            world.receive(":ada!~a@home.test PRIVMSG #rust :fine");
        }
        world.act(|client, now| client.say(2, "#rust", "not fine", Form::Message, now));
        world.events.clear();
        world.receive(":irc.test 404 ada #rust :You are muted");
        assert_eq!(world.events, [refused(2)]);
    }
    let mut world = World::in_channel("echo-message");
    world.act(|client, now| client.say(5, "ben", "psst", Form::Message, now));
    world.receive(":irc.test 401 ada ben :No such nick");
    let failure = Failure::Refused("No such nick".to_owned());
    let ben = Event::Presence { nick: "ben".to_owned(), is_online: false };
    assert_eq!(world.events, [ben, Event::NotSent { ticket: 5, failure }]);
}

#[test]
fn a_lost_connection_names_each_message_that_did_not_arrive() {
    for extensions in ["", "echo-message"] {
        let mut world = World::in_channel(extensions);
        world.act(|client, now| {
            for ticket in 0..12 {
                client.say(ticket, "#rust", &format!("text {ticket}"), Form::Message, now);
            }
        });
        // The channel of the start took one of the five places.
        assert_eq!(world.sent.len(), 4);
        world.act(|client, _| client.closed());
        let has = |ticket: i64, failure: Failure| {
            world.events.contains(&Event::NotSent { ticket, failure })
        };
        assert!((4..12).all(|ticket| has(ticket, Failure::Unsent)), "{:?}", world.events);
        assert!((0..4).all(|ticket| has(ticket, Failure::Unconfirmed) != extensions.is_empty()));
    }
}

#[test]
fn a_message_without_an_answer_does_not_wait_for_ever() {
    let mut world = World::in_channel("echo-message");
    world.act(|client, now| client.say(1, "#rust", "lost", Form::Message, now));
    let next = world.client.next_tick().unwrap();
    assert!(next <= world.start + Duration::from_secs(60));
    world.wait(59);
    assert_eq!(world.events, []);
    world.wait(1);
    let failure = Failure::Unconfirmed;
    assert_eq!(world.events, [Event::NotSent { ticket: 1, failure }]);
}

#[test]
fn a_waiting_message_can_be_taken_back() {
    let mut world = World::in_channel("");
    for ticket in 0..7 {
        world.act(|client, now| {
            client.say(ticket, "#rust", &ticket.to_string(), Form::Message, now);
        });
    }
    world.act(|client, _| assert!(client.take_back(5) && !client.take_back(0)));
    world.wait(30);
    assert!(world.sent.contains(&"PRIVMSG #rust 6".to_owned()));
    assert!(!world.sent.contains(&"PRIVMSG #rust 5".to_owned()));
    world.events.clear();
    world.act(|client, _| client.closed());
    assert_eq!(world.events, [Event::Left { channel: "#rust".to_owned() }]);
}

#[test]
fn a_message_that_uses_the_whole_room_is_not_cut() {
    // Others get the line with the nick and the address of the sender.
    let line = |text: &str| format!(":ada!~a@home.test PRIVMSG #rust :{text}\r\n").len();
    let mut world = World::in_channel("");
    let text = "a ".repeat(256)[.."#rust".len().abs_diff(world.client.room())].to_owned();
    assert_eq!(line(&text), 512);
    world.act(|client, now| client.say(1, "#rust", &text, Form::Message, now));
    assert_eq!(world.sent.last(), Some(&format!("PRIVMSG #rust :{text}")));
}

#[test]
fn a_new_name_or_address_changes_the_room() {
    let mut world = World::in_channel("chghost");
    let before = world.client.room();
    world.receive(":ada!~a@home.test NICK ada_l");
    assert_eq!(world.client.room(), before - 2);
    world.receive(":ada_l!~a@home.test CHGHOST ~a user/ada");
    assert_eq!(world.client.room(), before - 2 + "home.test".len() - "user/ada".len());
}

#[test]
fn a_deletion_belongs_to_the_chat_of_its_message() {
    let mut world = World::in_channel("draft/message-redaction message-tags echo-message");
    for (deletion, chat, by) in [
        (":dana!d@test REDACT #rust a :Spam", "#rust", "dana"),
        (":ben!b@test REDACT ada a", "ben", "ben"),
        // The user deleted it with another client.
        (":ada!~a@home.test REDACT ben a", "ben", "ada"),
    ] {
        world.receive(deletion);
        let [chat, id, by] = [chat, "a", by].map(str::to_owned);
        assert_eq!(world.events.last(), Some(&Event::Deleted { chat, id, by }), "{deletion}");
    }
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
    world.act(|client, now| client.open(true, now));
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
fn a_refused_channel_from_before_stays_wanted() {
    let mut world = World::in_channel("");
    world.act(|client, _| client.closed());
    world.act(|client, now| client.open(true, now));
    world.welcome("ada");
    world.receive(":irc.test 477 ada #rust :You need a registered nick");
    assert_eq!(world.client.wanted(), ["#rust"]);
    assert!(matches!(world.events.last(), Some(Event::Refused { code: 477, .. })));
    // Each network has its own way to say that the login worked.
    for login in [":irc.test 900 ada ada!a@home ada :You are now logged in", ":ada MODE ada :+iR"] {
        world.sent.clear();
        world.receive(login);
        assert_eq!(world.sent, ["JOIN #rust"], "{login}");
        world.receive(":irc.test 477 ada #rust :You need a registered nick");
    }
    world.sent.clear();
    world.receive(":ada MODE ada :-R+i");
    assert_eq!(world.sent, [""; 0]);
}

#[test]
fn a_server_cannot_add_channels_that_nobody_wants() {
    let mut world = World::in_channel("");
    for name in ["#forced", "#a,b", "no-channel"] {
        world.receive(&format!(":ada!~a@home.test JOIN :{name}"));
    }
    assert_eq!(world.client.wanted(), ["#rust"]);
    let joined = |name: &str| Event::Joined { channel: name.to_owned() };
    assert!(world.events.contains(&joined("#forced")));
    assert!(
        !world.events.contains(&joined("#a,b")) && !world.events.contains(&joined("no-channel"))
    );
}

#[test]
fn a_channel_that_the_user_left_does_not_come_back() {
    let mut world = World::in_channel("");
    world.act(|client, now| client.join("#gtk", now));
    world.act(|client, now| client.leave("#gtk", now));
    assert_eq!(world.sent, ["JOIN #gtk", "PART #gtk"]);
    world.receive(":ada!~a@home.test JOIN #gtk");
    world.receive(":ada!~a@home.test PART #gtk");
    assert!(!world.events.iter().any(|event| matches!(event, Event::Joined { .. })));
    world.act(|client, now| client.join("#gtk", now));
    world.receive(":ada!~a@home.test JOIN #gtk");
    assert!(world.events.contains(&Event::Joined { channel: "#gtk".to_owned() }));
}

#[test]
fn a_nick_that_the_server_never_accepts_ends_the_attempt() {
    let mut world = World::new(Settings::new("José"));
    world.sent.clear();
    world.receive(":irc.test 432 * José :Erroneous nickname");
    let (nick, text) = ("José".to_owned(), "Erroneous nickname".to_owned());
    assert_eq!(world.events, [Event::NickRefused { nick, text }]);
    assert!(world.is_closed && world.sent.is_empty());
}

#[test]
fn a_wrong_nick_leads_to_the_second_one_and_its_further_forms() {
    let mut settings = Settings::new("José");
    settings.second_nick = Some("jose".to_owned());
    let mut world = World::new(settings);
    world.sent.clear();
    world.receive(":irc.test 432 * José :Erroneous nickname");
    world.receive(":irc.test 433 * jose :Nickname is already in use");
    assert_eq!(world.sent, ["NICK jose", "NICK jose_"]);
}

#[test]
fn a_taken_nick_at_the_length_limit_of_the_server_gets_a_shorter_start() {
    // One server cuts a long nick, and another one refuses it.
    for (first, second) in [
        ("433 * adalovelace :In use", "433 * adalovelace :In use"),
        ("433 * adalovelace :In use", "432 * adalovelace_ :Too long"),
    ] {
        let mut world = World::new(Settings::new("adalovelace"));
        world.sent.clear();
        world.receive(&format!(":irc.test {first}"));
        world.receive(&format!(":irc.test {second}"));
        assert_eq!(world.sent, ["NICK adalovelace_", "NICK adalovelac_"]);
    }
}

#[test]
fn a_server_that_refuses_each_nick_gets_few_of_them() {
    let mut world = World::new(Settings::new("ada"));
    world.sent.clear();
    for _ in 0..100 {
        if world.is_closed {
            break;
        }
        let nick = world.sent.last().map_or("ada", |line| line.strip_prefix("NICK ").unwrap());
        world.receive(&format!(":irc.test 433 * {nick} :Nickname is already in use"));
    }
    assert!(world.is_closed);
    assert!(world.sent.len() <= 8, "{:?}", world.sent);
    assert_eq!(
        world.sent.iter().collect::<std::collections::BTreeSet<_>>().len(),
        world.sent.len()
    );
}

#[test]
fn a_banned_user_is_told_so() {
    for line in [
        ":irc.test 465 ada :You are banned from this server",
        "ERROR :Closing Link: home.test (K-Lined)",
    ] {
        let mut world = World::in_channel("");
        world.receive(line);
        assert!(matches!(world.events[..], [Event::Banned { .. }]), "{line}");
        assert!(world.is_closed);
    }
    let mut world = World::in_channel("");
    world.receive("ERROR :Closing Link: home.test (Ping timeout: 240 seconds)");
    assert!(matches!(world.events[..], [Event::Server { .. }]));
}

#[test]
fn questions_of_strangers_never_delay_the_user() {
    let mut world = World::in_channel("");
    for _ in 0..200 {
        world.receive(":eve!e@test PRIVMSG ada :\u{1}VERSION\u{1}");
    }
    assert_eq!(world.sent.len(), 3);
    world.act(|client, now| client.say(1, "#rust", "hello", Form::Message, now));
    assert_eq!(world.sent.last().unwrap(), "PRIVMSG #rust hello");
}

#[test]
fn a_message_goes_before_the_channels_of_a_start() {
    let mut settings = Settings::new("ada");
    settings.channels = (0..60).map(|number| format!("#channel-with-a-name-{number}")).collect();
    let mut world = World::new(settings);
    world.receive(":irc.test CAP * LS :");
    world.sent.clear();
    world.welcome("ada");
    assert_eq!(world.sent.iter().filter(|line| line.starts_with("JOIN")).count(), 4);
    let channels: usize = world.sent.iter().map(|line| line.matches('#').count()).sum();
    assert_eq!(channels, 60);
    world.sent.clear();
    world.wait(2);
    world.act(|client, now| client.say(1, "#rust", "hello", Form::Message, now));
    assert_eq!(world.sent, ["PRIVMSG #rust hello"]);
}

#[test]
fn names_follow_the_rule_of_the_server_after_the_connection() {
    let mut world = World::in_channel("");
    world.events.clear();
    world.receive(":irc.test 005 ada CASEMAPPING=ascii :are supported");
    assert_eq!(world.events, [Event::CaseMapping]);
    assert!(world.client.channel("#RUST").is_some());
    world.act(|client, _| client.closed());
    assert!(!world.client.support().is_same("#a[b]", "#a{b}"));
}

#[test]
fn times_follow_the_clock_of_this_computer() {
    // The clock of the computer is 1970-01-01T00:16:40Z, and the server is two minutes ahead.
    for (welcome, shown) in [("00:18:40", "00:16:50"), ("00:16:41", "00:18:50")] {
        let mut world = World::new(Settings::new("ada"));
        world.receive(":irc.test CAP * LS :server-time");
        world.receive(":irc.test CAP * ACK :server-time");
        world.receive(&format!("@time=1970-01-01T{welcome}.000Z :irc.test 001 ada :Welcome"));
        world.receive("@time=1970-01-01T00:18:50.000Z :ben!b@test PRIVMSG ada :hello");
        let (_, line) = world.lines()[0];
        assert_eq!(line.time, format!("1970-01-01T{shown}Z").parse().unwrap());
    }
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
        world.act(|client, now| client.say(text, "#rust", &text.to_string(), Form::Message, now));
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
        Event::Answer { text } => text.as_str(),
        other => panic!("{other:?}"),
    });
    assert_eq!(
        texts.collect::<Vec<_>>(),
        ["3 operators online", "Current local users 5, max 10", "Welcome to the test", ""]
    );
}

#[test]
fn a_server_can_demand_an_encrypted_connection() {
    let mut settings = Settings::new("ada");
    settings.login = Some(Login { account: "ada".to_owned(), password: "secret".to_owned() });
    let mut world = World::new(settings);
    world.open_without_tls();
    let now = world.now();
    let text =
        ":irc.test CAP * LS :sasl sts=duration=99,port=6697\r\n:irc.test 001 ada :Welcome\r\n";
    world.client.receive(text.as_bytes(), now);
    world.take();
    assert_eq!(world.events, [Event::MustEncrypt { port: 6697 }]);
    assert_eq!(world.sent, [""; 0], "nothing more goes over the open connection");
    assert!(world.is_closed);

    // The demand can also come later.
    world.open_without_tls();
    world.is_closed = false;
    world.receive(":irc.test CAP * LS :server-time");
    world.receive(":irc.test CAP * NEW :sts=port=7000");
    assert_eq!(world.events, [Event::MustEncrypt { port: 7000 }]);
    assert!(world.is_closed);
}

#[test]
fn a_demand_for_encryption_needs_a_port() {
    for rule in
        ["sts", "sts=duration=99", "sts=port=0", "sts=port=x", "sts=port=99999", "xsts=port=1"]
    {
        let mut world = World::new(Settings::new("ada"));
        world.open_without_tls();
        world.receive(&format!(":irc.test CAP * LS :{rule}"));
        assert_eq!(world.events, [], "{rule}");
        assert_eq!(world.sent, ["CAP END"], "{rule}");
    }
}

#[test]
fn an_encrypted_server_says_how_long_its_rule_holds() {
    let mut world = World::new(Settings::new("ada"));
    world.receive(":irc.test CAP * LS :sts=preload,duration=2592000,port=1 server-time");
    assert_eq!(world.events, [Event::OnlyEncrypted { seconds: 2_592_000 }]);
    assert_eq!(world.sent.last().unwrap(), "CAP REQ server-time", "nobody asks for the rule");
    world.receive(":irc.test CAP * NEW :sts=duration=0");
    assert_eq!(world.events.last(), Some(&Event::OnlyEncrypted { seconds: 0 }));
    world.events.clear();
    world.receive(":irc.test CAP * NEW :sts=duration=-1");
    world.receive(":irc.test CAP * DEL :sts");
    assert_eq!(world.events, []);
    assert!(!world.is_closed);
}

#[test]
fn an_offered_file_is_a_line_with_its_name() {
    let mut world = World::in_channel("");
    let offers = [
        "DCC SEND notes.pdf 3232235777 5000 1024",
        "DCC send \"my notes.pdf\" 3232235777 0 1024 7",
        "DCC SSEND C:\\files\\a.txt 3232235777 5000",
        "DCC SEND ../../.bashrc 3232235777 5000",
        // None of these offers a file.
        "DCC CHAT chat 3232235777 5000",
        "DCC RESUME notes.pdf 5000 10",
        "DCC SEND",
        "DCC SEND / 1 2",
        "DCC SEND \"notes.pdf 1 2",
    ];
    for offer in offers {
        world.receive(&format!(":ben!b@test PRIVMSG ada :\u{1}{offer}\u{1}"));
    }
    world.receive(":ben!b@test PRIVMSG #rust :\u{1}DCC SEND notes.pdf 1 2 3\u{1}");
    assert!(world.lines().iter().all(|(_, line)| line.kind == Kind::File));
    let names = ["notes.pdf", "my notes.pdf", "a.txt", ".bashrc"];
    assert_eq!(world.texts(), names.map(|name| format!("ben ben {name}")));
    assert_eq!(world.sent, [""; 0], "the client asks for nothing");
}

#[test]
fn the_important_channels_come_first() {
    let mut settings = Settings::new("ada");
    settings.channels = ["#a", "#b", "#c", "#d"].map(str::to_owned).to_vec();
    let mut world = World::new(settings);
    let first = ["#other", "#D", "#b"].map(str::to_owned).to_vec();
    world.act(|client, _| client.join_first(first));
    world.receive(":irc.test CAP * LS :");
    world.sent.clear();
    world.welcome("ada");
    assert_eq!(world.sent, ["JOIN #d,#b,#a,#c"]);
    assert_eq!(world.client.wanted(), ["#a", "#b", "#c", "#d"], "the settings keep their order");
}

fn ban(world: &mut World, who: &str) -> String {
    // The server would end the connection of a faster client.
    world.wait(2);
    world.sent.clear();
    world.act(|client, now| client.set_ban("#rust", who, true, now));
    world.sent.pop().unwrap()
}

#[test]
fn a_ban_fits_a_person_for_the_longest_time() {
    let mut world = World::in_channel("extended-join");
    assert_eq!(ban(&mut world, "ben"), "MODE #rust +b ben!*@*");
    world.receive(":ben!~b@one.test PRIVMSG #rust :hi");
    assert_eq!(ban(&mut world, "Ben"), "MODE #rust +b *!*@one.test");
    world.receive(":ben!~b@one.test CHGHOST ~b two.test");
    assert_eq!(ban(&mut world, "ben"), "MODE #rust +b *!*@two.test");
    world.receive(":dan!d@three.test JOIN #rust daniel :Dan");
    assert_eq!(ban(&mut world, "dan"), "MODE #rust +b *!*@three.test");
    world.receive(":irc.test 005 ada EXTBAN=$,ajrxz :are supported");
    assert_eq!(ban(&mut world, "dan"), "MODE #rust +b $a:daniel");
    assert_eq!(ban(&mut world, "ben"), "MODE #rust +b *!*@two.test", "no account is known");
    for mask in ["*!*@bad.test", "$a:eve", "eve!*@*"] {
        assert_eq!(ban(&mut world, mask), format!("MODE #rust +b {mask}"));
    }
    world.wait(2);
    world.act(|client, now| client.set_ban("#rust", "dan", false, now));
    assert_eq!(world.sent.last().unwrap(), "MODE #rust -b $a:daniel");
}

#[test]
fn the_list_of_members_can_have_addresses() {
    let mut world = World::in_channel("userhost-in-names");
    world.receive(":irc.test 353 ada = #rust :@ada!~a@home.test ben!b@one.test");
    world.receive(":irc.test 366 ada #rust :End");
    assert_eq!(world.members(), ["@ada", "ben"]);
    assert_eq!(ban(&mut world, "ben"), "MODE #rust +b *!*@one.test");
}

#[test]
fn commands_reach_the_server() {
    let mut world = World::in_channel("");
    world.act(|client, now| {
        client.kick("#rust", "ben", Some("no spam"), now);
        client.kick("#rust", "ben", None, now);
        client.invite("eve", "#rust", now);
        client.set_role("#rust", "cleo", 'v', true, now);
        client.send_raw("LIST >100\r\nQUIT", now);
    });
    world.wait(2);
    assert_eq!(
        world.sent,
        [
            "KICK #rust ben :no spam",
            "KICK #rust ben",
            "INVITE eve #rust",
            "MODE #rust +v cleo",
            "LIST >100  QUIT",
        ],
        "a line break never starts a second command"
    );
}

#[test]
fn a_person_is_described_in_sentences() {
    let mut world = World::in_channel("");
    world.act(|client, now| client.who_is("ben", now));
    assert_eq!(world.sent, ["WHOIS ben"]);
    for line in [
        "311 ada ben ~b one.test * :Ben B.",
        "319 ada ben :@#rust #gtk ",
        "312 ada ben irc.test :A server",
        "671 ada ben :is using a secure connection",
        "317 ada ben 7300 1798000000 :seconds idle, signon time",
        "330 ada ben benny :is logged in as",
        "318 ada ben :End of /WHOIS list.",
        "341 ada eve #rust",
    ] {
        world.receive(&format!(":irc.test {line}"));
    }
    let texts = world.events.iter().map(|event| match event {
        Event::Answer { text } => text.as_str(),
        other => panic!("{other:?}"),
    });
    assert_eq!(
        texts.collect::<Vec<_>>(),
        [
            "ben is ~b@one.test, with the name Ben B.",
            "ben is in @#rust #gtk",
            "ben uses the server irc.test (A server)",
            "ben is using a secure connection",
            "ben was quiet for 2 hours",
            "ben is logged in as benny",
            "You invited eve to #rust",
        ]
    );
}

#[test]
fn a_user_who_is_away_stays_away_on_the_next_connection() {
    let mut world = World::in_channel("");
    world.act(|client, now| client.set_away(Some("at lunch"), true, now));
    assert_eq!(world.sent, ["AWAY :at lunch"]);
    world.events.clear();
    let answer = ":irc.test 306 ada :You have been marked as being away";
    world.receive(answer);
    let text = "You have been marked as being away".to_owned();
    assert_eq!(world.events, [Event::Answer { text }]);
    world.act(|client, _| client.closed());
    world.act(|client, now| client.open(true, now));
    world.sent.clear();
    world.welcome("ada");
    assert_eq!(world.sent, ["AWAY :at lunch", "JOIN #rust"]);
    world.events.clear();
    world.receive(answer);
    assert_eq!(world.events, [], "nobody asked");
    world.sent.clear();
    world.act(|client, now| client.set_away(None, false, now));
    assert_eq!(world.sent, ["AWAY"]);
    world.receive(":irc.test 305 ada :You are no longer marked as being away");
    assert_eq!(world.events, [], "nobody asked");
}

#[test]
fn a_notice_is_a_message_that_no_program_answers() {
    let mut world = World::in_channel("echo-message");
    world.act(|client, now| client.say(1, "#rust", "a note", Form::Notice, now));
    assert_eq!(world.sent, ["NOTICE #rust :a note"]);
    world.receive(":ada!~a@home.test NOTICE #rust :a note");
    assert_eq!(world.events, [Event::Sent { ticket: 1, id: None }]);
}

/// A client whose user starts to write.
fn typing(extensions: &str, support: &str) -> World {
    let mut world = World::in_channel(extensions);
    world.receive(&format!(":irc.test 005 ada {support} :are supported"));
    world.wait(20);
    world.sent.clear();
    write(&mut world, "#rust", true);
    world
}

fn write(world: &mut World, chat: &str, is_active: bool) {
    world.act(|client, now| client.set_typing(chat, is_active, now));
}

/// The notices about typing since the last call, such as `active #rust`.
fn told(world: &mut World) -> Vec<String> {
    let sent = std::mem::take(&mut world.sent);
    let notices = sent.iter().filter_map(|line| line.strip_prefix("@+typing="));
    notices.map(|line| line.replace(" TAGMSG", "")).collect()
}

#[test]
fn others_hear_at_most_every_three_seconds_that_the_user_writes() {
    let mut world = typing("message-tags", "NETWORK=Test");
    assert_eq!(world.sent, ["@+typing=active TAGMSG #rust"]);
    told(&mut world);
    for second in 1..=9 {
        world.wait(1);
        write(&mut world, "#rust", true);
        assert_eq!(told(&mut world).len(), usize::from(second % 3 == 0), "{second}");
    }
    write(&mut world, "ben", true);
    assert_eq!(told(&mut world), ["active ben"], "each chat for itself");

    // The end waits for its time too, and then goes out by itself.
    write(&mut world, "ben", false);
    assert_eq!(told(&mut world), [""; 0]);
    assert!(world.client.next_tick().unwrap() <= world.now().at + Duration::from_secs(3));
    world.wait(2);
    assert_eq!(told(&mut world), [""; 0]);
    world.wait(1);
    assert!(told(&mut world).contains(&"done ben".to_owned()));
    write(&mut world, "ben", false);
    world.wait(10);
    assert_eq!(told(&mut world), [""; 0], "nobody has to hear it twice");
}

#[test]
fn others_hear_once_of_a_pause() {
    let mut world = typing("message-tags", "NETWORK=Test");
    world.wait(2);
    write(&mut world, "#rust", true);
    told(&mut world);
    world.wait(2);
    assert_eq!(told(&mut world), [""; 0]);
    assert!(world.client.next_tick().unwrap() <= world.now().at + Duration::from_secs(1));
    // Others believe the first notice for six seconds, so this one comes before its end.
    world.wait(1);
    assert_eq!(told(&mut world), ["paused #rust"]);
    world.wait(60);
    assert_eq!(told(&mut world), [""; 0]);
    write(&mut world, "#rust", true);
    assert_eq!(told(&mut world), ["active #rust"]);
    world.wait(3);
    assert_eq!(told(&mut world), ["paused #rust"]);
    write(&mut world, "#rust", false);
    world.wait(3);
    assert_eq!(told(&mut world), ["done #rust"]);
}

#[test]
fn a_refused_notice_never_reaches_the_user() {
    let refusal = ":irc.test 404 ada #rust :Cannot send to channel";
    let mut world = typing("message-tags", "NETWORK=Test");
    world.events.clear();
    world.receive(refusal);
    assert_eq!(world.events, []);
    told(&mut world);
    for _ in 0..290 {
        world.wait(1);
        write(&mut world, "#rust", true);
    }
    assert_eq!(told(&mut world), [""; 0], "the server does not want it");
    world.wait(10);
    write(&mut world, "#rust", true);
    assert_eq!(told(&mut world), ["active #rust"], "that can change");

    // A message counts more than a notice.
    let mut world = typing("message-tags", "NETWORK=Test");
    world.wait(1);
    world.act(|client, now| client.say(1, "#rust", "hello", Form::Message, now));
    world.events.clear();
    world.receive(refusal);
    assert!(matches!(world.events[..], [Event::NotSent { ticket: 1, .. }]), "{:?}", world.events);
    world.events.clear();
    world.receive(refusal);
    assert_eq!(world.events, []);

    // Much later, a refusal has another cause.
    let mut world = typing("message-tags", "NETWORK=Test");
    world.wait(60);
    world.receive(":irc.test NOTICE ada :hello");
    world.events.clear();
    world.receive(refusal);
    assert_eq!(world.events.len(), 1);
}

#[test]
fn a_service_never_hears_that_the_user_writes() {
    let mut world = typing("message-tags", "NETWORK=Test");
    told(&mut world);
    write(&mut world, "NickServ", true);
    assert_eq!(told(&mut world), [""; 0]);
}

#[test]
fn a_message_is_the_end_of_writing() {
    let mut world = typing("message-tags", "NETWORK=Test");
    world.act(|client, now| client.say(1, "#rust", "hello", Form::Message, now));
    write(&mut world, "#rust", false);
    world.wait(10);
    assert_eq!(world.sent, ["@+typing=active TAGMSG #rust", "PRIVMSG #rust hello"]);
    // The next notice still keeps its distance from the one before.
    let mut world = typing("message-tags", "NETWORK=Test");
    world.act(|client, now| client.say(1, "#rust", "hello", Form::Message, now));
    write(&mut world, "#rust", true);
    assert_eq!(world.sent.len(), 2);
    world.wait(3);
    write(&mut world, "#rust", true);
    assert_eq!(world.sent.pop().unwrap(), "@+typing=active TAGMSG #rust");
}

#[test]
fn a_server_without_typing_never_hears_of_it() {
    for (extensions, support) in [
        ("", "NETWORK=Test"),
        ("message-tags", "CLIENTTAGDENY=*"),
        ("message-tags", "CLIENTTAGDENY=*,-draft/react"),
        ("message-tags", "CLIENTTAGDENY=draft/react,typing"),
    ] {
        let mut world = typing(extensions, support);
        write(&mut world, "#rust", false);
        world.wait(10);
        assert_eq!(world.sent, [""; 0], "{extensions} {support}");
    }
    for support in ["CLIENTTAGDENY=*,-typing", "CLIENTTAGDENY=draft/react", "CLIENTTAGDENY="] {
        assert_eq!(typing("message-tags", support).sent.len(), 1, "{support}");
    }
}

#[test]
fn a_notice_about_writing_never_delays_a_message() {
    let mut world = typing("message-tags", "NETWORK=Test");
    world.sent.clear();
    world.act(|client, now| {
        for ticket in 1..=6 {
            client.say(ticket, "#rust", "text", Form::Message, now);
        }
    });
    world.wait(2);
    write(&mut world, "ben", true);
    assert!(world.sent.iter().all(|line| line.starts_with("PRIVMSG")), "{:?}", world.sent);
}

#[test]
fn the_client_hears_who_writes() {
    let mut world = World::in_channel("message-tags echo-message");
    let mut heard = |line: &str| {
        world.events.clear();
        world.receive(line);
        world.events.pop().map(|event| match event {
            Event::Typing { chat, nick, typing } => (chat, nick, typing),
            other => panic!("{other:?}"),
        })
    };
    let is = |chat: &str, typing| Some((chat.to_owned(), "ben".to_owned(), typing));
    assert_eq!(heard("@+typing=active :ben!b@x TAGMSG #rust"), is("#rust", Typing::Active));
    assert_eq!(heard("@+typing=paused :ben!b@x TAGMSG @#rust"), is("#rust", Typing::Paused));
    assert_eq!(heard("@msgid=a;+typing=done :ben!b@x TAGMSG ada"), is("ben", Typing::Done));
    for line in [
        "@+typing=active :ada!~a@home.test TAGMSG #rust",
        "@+typing=other :ben!b@x TAGMSG #rust",
        "@+draft/react=x :ben!b@x TAGMSG #rust",
        "@batch=1;+typing=active :ben!b@x TAGMSG #rust",
        "TAGMSG",
    ] {
        assert_eq!(heard(line), None, "{line}");
    }
}
