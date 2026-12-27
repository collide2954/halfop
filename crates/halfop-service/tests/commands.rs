#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Kind, Notice, Request, State};
use world::World;

/// The kinds and texts of the lines of a chat that nobody wrote.
fn answers(world: &mut World, chat: &str) -> Vec<String> {
    world.effects.clear();
    let (network, chat) = ("Test".to_owned(), chat.to_owned());
    world.request(Request::History { network, chat, before: None, limit: 1000 });
    let [Notice::History { lines, .. }] = world.notices()[..] else {
        panic!("{:?}", world.effects)
    };
    let lines = lines.iter().filter(|line| line.kind == Kind::Server);
    lines.map(|line| line.text.clone()).collect()
}

/// What the server gets for a text in a channel.
fn sent(text: &str) -> Vec<String> {
    let mut world = World::online();
    world.wait(20);
    world.effects.clear();
    world.say("#rust", text);
    assert_eq!(world.returned(), [], "{text}");
    world.sent()
}

#[test]
fn each_command_reaches_the_server() {
    for (text, line) in [
        ("/away at lunch", "AWAY :at lunch"),
        ("/away", "AWAY Away"),
        ("/back", "AWAY"),
        ("/whois ben", "WHOIS ben"),
        ("/invite eve", "INVITE eve #rust"),
        ("/invite eve #gtk", "INVITE eve #gtk"),
        ("/kick ben no spam", "KICK #rust ben :no spam"),
        ("/ban ben", "MODE #rust +b ben!*@*"),
        ("/unban *!*@bad.test", "MODE #rust -b *!*@bad.test"),
        ("/op ben", "MODE #rust +o ben"),
        ("/devoice ben", "MODE #rust -v ben"),
        ("/mode +i", "MODE #rust +i"),
        ("/mode", "MODE #rust"),
        ("/mode ada +i", "MODE ada +i"),
        ("/raw LIST >100", "LIST >100"),
        ("/who #rust", "WHO #rust"),
        ("/notice #rust a note", "NOTICE #rust :a note"),
        ("/ns info ben", "PRIVMSG NickServ :info ben"),
    ] {
        assert_eq!(sent(text), [line], "{text}");
    }
    assert_eq!(sent("/op ben eve"), ["MODE #rust +o ben", "MODE #rust +o eve"]);
}

#[test]
fn a_command_that_cannot_work_comes_back() {
    let mut world = World::online();
    for (chat, text, reason) in [
        ("#rust", "/jion #gtk", "/jion is not a command. Did you mean /join?"),
        ("#rust", "/kick #rust ben", "\"#rust\" is not the nick of a person"),
        ("#rust", "/topic one\ntwo", "This command has only one line"),
        ("ben", "/kick eve", "This works only in a channel"),
        ("ben", "/invite eve", "Name the channel after the nick"),
        ("#rust", "/ban ben eve", "This command needs one person or one address"),
    ] {
        world.effects.clear();
        world.say(chat, text);
        assert_eq!(world.returned(), [(text, reason)]);
        assert_eq!(world.sent(), [""; 0]);
    }
    world.lose();
    world.effects.clear();
    world.say("#rust", "/whois ben");
    assert_eq!(
        world.returned(),
        [("/whois ben", "This works only while the network is connected")]
    );
}

#[test]
fn the_answer_of_the_server_belongs_to_the_question() {
    let mut world = World::online();
    world.say("#rust", "/whois ben");
    world.receive(":irc.test 311 ada ben ~b one.test * :Ben");
    world.receive(":irc.test 318 ada ben :End of /WHOIS list.");
    assert_eq!(answers(&mut world, "#rust"), ["ben is ~b@one.test, with the name Ben"]);
    world.effects.clear();
    world.say("#rust", "/whois nobody");
    world.receive(":irc.test 401 ada nobody :No such nick");
    assert!(
        world
            .notices()
            .iter()
            .any(|notice| matches!(notice, Notice::Problem { chat: Some(chat), text, .. }
            if chat == "#rust" && text == "nobody: No such nick")),
        "{:?}",
        world.notices()
    );
    // Much later, a text of the server has nothing to do with it.
    world.wait(61);
    world.receive(":irc.test 372 ada :- A message of the day");
    assert_eq!(answers(&mut world, "#rust").len(), 1);
    assert_eq!(answers(&mut world, "").last().unwrap(), "A message of the day");
}

#[test]
fn an_endless_answer_stops() {
    let mut world = World::online();
    world.say("#rust", "/quote LINKS");
    for number in 0..1000 {
        world.receive(&format!(":irc.test 364 ada s{number}.test irc.test :1 A server"));
    }
    let answers = answers(&mut world, "#rust");
    assert_eq!(answers.len(), 200);
    assert_eq!(answers.last().unwrap(), "The answer goes on, but Halfop shows only its start");
}

#[test]
fn a_goodbye_has_the_text_of_the_user() {
    let mut world = World::online();
    world.say("#rust", "/quit good night");
    assert_eq!(world.sent(), ["QUIT :good night"]);
    assert_eq!(*world.state(), State::Offline);
    world.wait(600);
    assert_eq!(*world.state(), State::Offline, "the network waits for the user");
}

#[test]
fn a_notice_is_in_the_chat_as_one() {
    let mut world = World::online();
    world.say("#rust", "/notice #rust a note");
    let kinds: Vec<_> = world
        .notices()
        .into_iter()
        .filter_map(|notice| match notice {
            Notice::Line { line, .. } => Some((line.kind.clone(), line.text.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(kinds, [(Kind::Notice, "a note".to_owned())]);
}
