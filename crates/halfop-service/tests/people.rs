//! What the card of a person shows, and what the user notes there.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Details, Notice, Person, PersonChange, Presence, Request};
use world::World;

fn show(world: &mut World, nick: &str) -> Person {
    world.effects.clear();
    world.request(Request::Person { network: "Test".to_owned(), nick: nick.to_owned() });
    last(world)
}

/// The person in the last notice.
fn last(world: &World) -> Person {
    let person = |notice: &&Notice| match notice {
        Notice::Person { person, .. } => Some(Person::clone(person)),
        _ => None,
    };
    world.notices().iter().rev().find_map(person).unwrap()
}

fn change(world: &mut World, person: &Person, change: PersonChange) -> Person {
    world.effects.clear();
    let (nick, account) = (person.nick.clone(), person.account.clone());
    world.request(Request::ChangePerson { network: "Test".to_owned(), nick, account, change });
    last(world)
}

/// The server answers a question about ben.
fn answer(world: &mut World, account: Option<&str>) -> Person {
    world.receive(":irc.test 311 ada ben ~ben example.org * :Ben Ado");
    world.receive(":irc.test 312 ada ben zinc.test :A server");
    if let Some(account) = account {
        world.receive(&format!(":irc.test 330 ada ben {account} :is logged in as"));
    }
    world.receive(":irc.test 318 ada ben :End");
    last(world)
}

fn note(text: &str) -> PersonChange {
    PersonChange::Note(text.to_owned())
}

#[test]
fn a_card_shows_at_once_what_is_known_and_then_the_rest() {
    let mut world = World::online();
    for number in 1..=4 {
        world.receive(&format!(":ben!b@h PRIVMSG #rust :message {number}"));
    }
    world.receive(":cleo!c@h PRIVMSG #rust :something else");
    world.receive(":ben!b@h PRIVMSG ada :psst");
    let first = show(&mut world, "BEN");
    assert_eq!(world.sent(), ["WHOIS BEN"]);
    let texts: Vec<_> =
        first.last.iter().map(|hit| (hit.chat.as_str(), hit.line.text.as_str())).collect();
    assert_eq!(texts, [("ben", "psst"), ("#rust", "message 4"), ("#rust", "message 3")]);
    assert_eq!((first.nick.as_str(), &first.presence), ("ben", &Presence::Online));
    assert_eq!(first.channels, ["#rust"]);
    assert_eq!(first.details, Details::default());

    world.receive(":irc.test 301 ada ben :at \u{2}lunch");
    let whole = answer(&mut world, Some("benedict"));
    let expected = Person {
        account: Some("benedict".to_owned()),
        presence: Presence::Away { text: "at lunch".to_owned() },
        details: Details {
            real_name: Some("Ben Ado".to_owned()),
            address: Some("~ben@example.org".to_owned()),
            server: Some("zinc.test".to_owned()),
            program: None,
            is_encrypted: false,
        },
        ..first
    };
    assert_eq!(whole, expected);
    assert_eq!(world.problems(), [""; 0]);
    let texts = world.notices().iter().filter(|it| matches!(it, Notice::Line { .. })).count();
    assert_eq!(texts, 0, "the answer is not a text for the user");
}

#[test]
fn a_person_can_be_gone_or_unknown() {
    let mut world = World::online();
    assert_eq!(show(&mut world, "dana").presence, Presence::Unknown);
    world.receive(":irc.test 401 ada dana :No such nick/channel");
    world.receive(":irc.test 318 ada dana :End");
    assert_eq!(last(&world).presence, Presence::Offline);
    world.lose();
    assert_eq!(show(&mut world, "ben").presence, Presence::Unknown, "nobody can say it");
    assert!(show(&mut world, "ada").is_own);
}

#[test]
fn a_note_follows_the_account_to_another_nick() {
    let mut world = World::online();
    show(&mut world, "ben");
    let ben = answer(&mut world, Some("Benedict"));
    let ben = change(&mut world, &ben, note(" met in Prague\n"));
    let ben = change(&mut world, &ben, PersonChange::Star(true));
    assert_eq!((ben.note.as_str(), ben.is_starred), ("met in Prague", true));

    world.receive(":ben!b@h QUIT :bye");
    world.receive(":irc.test 353 ada = #rust :ada benny");
    let stranger = show(&mut world, "ben");
    assert_eq!((stranger.note.as_str(), stranger.is_starred), ("", false));
    show(&mut world, "benny");
    world.receive(":irc.test 311 ada benny b h * :Ben");
    world.receive(":irc.test 330 ada benny benedict :is logged in as");
    world.receive(":irc.test 318 ada benny :End");
    assert_eq!(last(&world).note, "met in Prague");
    world.restart();
    world.accept();
    show(&mut world, "ben");
    assert_eq!(answer(&mut world, Some("benedict")).note, "met in Prague");
}

#[test]
fn a_note_from_before_the_account_moves_to_it() {
    let mut world = World::online();
    show(&mut world, "ben");
    let ben = answer(&mut world, None);
    assert_eq!(ben.account, None);
    change(&mut world, &ben, note("asks about GTK"));
    show(&mut world, "ben");
    let ben = answer(&mut world, Some("ben"));
    assert_eq!(ben.note, "asks about GTK");
    change(&mut world, &ben, PersonChange::Star(true));
    show(&mut world, "ben");
    let stranger = answer(&mut world, None);
    assert_eq!((stranger.note.as_str(), stranger.is_starred), ("", false));
}

#[test]
fn the_last_message_tells_the_account_of_someone_who_is_gone() {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: world::network(), password: None });
    world.connect();
    for line in [
        "CAP * LS :account-tag",
        "CAP * ACK :account-tag",
        "001 ada :Welcome",
        "422 ada :No message",
    ] {
        world.receive(&format!(":irc.test {line}"));
    }
    world.receive(":ada!a@test JOIN #rust");
    world.receive("@account=benedict :ben!b@h PRIVMSG #rust :bye");
    show(&mut world, "ben");
    world.receive(":irc.test 401 ada ben :No such nick");
    world.receive(":irc.test 318 ada ben :End");
    assert_eq!(last(&world).account.as_deref(), Some("benedict"));
}

#[test]
fn a_star_shows_in_the_list_of_members() {
    let mut world = World::online();
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    world.request(Request::Members { network, chat });
    let ben = show(&mut world, "ben");
    change(&mut world, &ben, PersonChange::Star(true));
    world.effects.clear();
    world.wait(1);
    let stars = |notice: &&Notice| match notice {
        Notice::Members { members, .. } => Some(members.clone()),
        _ => None,
    };
    let members = world.notices().iter().find_map(stars).unwrap();
    let starred: Vec<_> = members.iter().filter(|member| member.is_starred).collect();
    assert!(starred.len() == 1 && starred[0].nick == "ben", "{members:?}");
}

#[test]
fn a_program_tells_its_name_after_a_question() {
    let mut world = World::online();
    show(&mut world, "ben");
    answer(&mut world, None);
    world.effects.clear();
    world.request(Request::AskProgram { network: "Test".to_owned(), nick: "ben".to_owned() });
    assert_eq!(world.sent(), ["PRIVMSG ben \u{1}VERSION\u{1}"]);
    let long = "x".repeat(200);
    world.receive(&format!(":ben!b@h NOTICE ada :\u{1}VERSION Irssi\u{2} {long}\u{1}"));
    let program = last(&world).details.program.unwrap();
    assert!(program.starts_with("Irssi xxx") && program.len() == 100, "{program}");
}

#[test]
fn a_private_chat_opens_without_a_message() {
    let mut world = World::online();
    world.request(Request::OpenPerson { network: "Test".to_owned(), nick: "ben".to_owned() });
    let open = Notice::Open { network: "Test".to_owned(), chat: "ben".to_owned() };
    assert!(world.notices().contains(&&open), "{:?}", world.effects);
    assert_eq!(world.sent(), [""; 0]);
    world.effects.clear();
    world.request(Request::OpenPerson { network: "Test".to_owned(), nick: "#rust".to_owned() });
    assert_eq!(world.problems().len(), 1);
}
