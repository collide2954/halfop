//! The first messages of people whom the user does not know yet.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the other tests of the hub use the rest")]
mod world;

use halfop_link::{Chat, Notice, Preferences, PrivacySettings, Request, VERSION};
use halfop_service::hub::{Effect, WindowId};
use halfop_service::notifications::Change;
use world::{World, network};

/// A chat as a new window gets it.
fn chat(world: &mut World, name: &str) -> Chat {
    let window = WindowId(2);
    world.act(|hub, _, now| {
        hub.request(window, Request::Hello { version: VERSION }, now);
        hub.window_closed(window);
    });
    let mut chats = world.networks()[0].chats.iter();
    chats.find(|chat| chat.name == name).cloned().unwrap()
}

/// The text of a request, if there is one in this chat.
fn request(world: &mut World, name: &str) -> Option<String> {
    chat(world, name).request.map(|line| line.text)
}

/// The titles of the notifications that appear within some seconds.
fn notifications(world: &mut World) -> Vec<String> {
    world.wait(10);
    let effects = std::mem::take(&mut world.effects);
    let title = |effect| match effect {
        Effect::Notification(Change::Show(_, notification)) => Some(notification.title),
        _ => None,
    };
    effects.into_iter().filter_map(title).collect()
}

fn accept(world: &mut World, chat: &str) {
    world.request(Request::AcceptPerson { network: "Test".to_owned(), chat: chat.to_owned() });
}

fn delete(world: &mut World, chat: &str) {
    world.request(Request::DeleteRequest { network: "Test".to_owned(), chat: chat.to_owned() });
}

/// The server tells the account of each writer.
fn with_accounts() -> World {
    let mut world = World::empty();
    world.request(Request::AddNetwork { settings: network(), password: None });
    world.connect();
    for line in [
        "CAP * LS :account-tag message-tags",
        "CAP * ACK :account-tag message-tags",
        "001 ada :Welcome",
        "422 ada :No message",
    ] {
        world.receive(&format!(":irc.test {line}"));
    }
    world.effects.clear();
    world
}

#[test]
fn the_first_message_of_someone_new_waits_without_a_notification() {
    let mut world = World::online();
    world.receive(":cleo!c@h PRIVMSG ada :hello, are you there?");
    // The chat never stands in the list of the window.
    let is_request = |notice: &&Notice| match notice {
        Notice::Chat { chat, .. } => chat.request.is_some(),
        _ => true,
    };
    assert!(world.notices().iter().all(is_request), "{:?}", world.notices());
    world.receive(":ben!b@h NOTICE ada :a shared channel changes nothing");
    assert_eq!(notifications(&mut world), [""; 0]);
    assert_eq!(request(&mut world, "cleo").as_deref(), Some("hello, are you there?"));
    assert!(request(&mut world, "ben").is_some());
    let chat = chat(&mut world, "cleo");
    assert_eq!((chat.unread, chat.count(), chat.is_new()), (1, 0, false));

    world.receive(":cleo!c@h PRIVMSG ada :well then");
    assert_eq!(request(&mut world, "cleo").as_deref(), Some("well then"));
    world.restart();
    assert_eq!(
        request(&mut world, "cleo").as_deref(),
        Some("well then"),
        "it waits for the next day"
    );
    assert_eq!(world.history("cleo"), ["cleo hello, are you there?", "cleo well then"]);
}

#[test]
fn an_answer_accepts_the_person() {
    let mut world = World::online();
    world.receive(":cleo!c@h PRIVMSG ada :hello");
    world.say("cleo", "hi");
    assert_eq!(request(&mut world, "cleo"), None);
    world.receive(":cleo!c@h PRIVMSG ada :how are you?");
    assert_eq!(
        notifications(&mut world),
        ["cleo (2)"],
        "the window has not reported the first one as read"
    );
    // The user answers with another program.
    world.receive(":dana!d@h PRIVMSG ada :hello");
    world.receive(":ada!a@test PRIVMSG dana :hi");
    assert_eq!(request(&mut world, "dana"), None);
}

#[test]
fn a_chat_that_the_user_opens_is_no_request() {
    let mut world = World::online();
    world.request(Request::Talk { network: "Test".to_owned(), nick: "cleo".to_owned() });
    world.receive(":cleo!c@h PRIVMSG ada :hello");
    assert_eq!(notifications(&mut world), ["cleo"]);
}

#[test]
fn an_accepted_account_counts_under_each_nick() {
    let mut world = with_accounts();
    world.receive("@account=Cleo :cleo!c@h PRIVMSG ada :hello");
    accept(&mut world, "cleo");
    assert_eq!(request(&mut world, "cleo"), None);
    assert_eq!(chat(&mut world, "cleo").count(), 1, "the message is still unread");
    world.restart();
    world.accept();
    world.effects.clear();
    world.receive("@account=cleo :cleo_away!c@other PRIVMSG ada :me again");
    assert_eq!(request(&mut world, "cleo_away"), None);
    assert_eq!(notifications(&mut world), ["cleo_away"]);
    // Someone else has the nick now.
    world.receive("@account=mallory :cleo!m@h PRIVMSG ada :hello");
    assert_eq!(request(&mut world, "cleo").as_deref(), Some("hello"));
}

#[test]
fn a_person_without_an_account_is_accepted_until_they_disconnect() {
    let mut world = World::online();
    world.receive(":ben!b@h PRIVMSG ada :hello");
    accept(&mut world, "ben");
    world.receive(":ben!b@h NICK benny");
    world.receive(":benny!b@h PRIVMSG ada :a new nick");
    assert_eq!(request(&mut world, "benny"), None);
    world.receive(":benny!b@h QUIT :bye");
    world.receive(":benny!b@h PRIVMSG ada :back again");
    assert_eq!(request(&mut world, "benny").as_deref(), Some("back again"));

    // The address tells that nobody else came while the user was away.
    accept(&mut world, "benny");
    world.lose();
    world.wait_for_connection();
    world.accept();
    world.receive(":benny!b@h PRIVMSG ada :still me");
    assert_eq!(request(&mut world, "benny"), None);
    world.restart();
    world.accept();
    world.receive(":benny!b@h PRIVMSG ada :did you start the computer again?");
    assert_eq!(request(&mut world, "benny"), None);
    world.receive(":benny!m@elsewhere PRIVMSG ada :someone else");
    assert_eq!(request(&mut world, "benny").as_deref(), Some("someone else"));
}

#[test]
fn a_deleted_request_leaves_the_earlier_history() {
    let mut world = World::online();
    world.request(Request::Talk { network: "Test".to_owned(), nick: "cleo".to_owned() });
    world.receive(":cleo!c@h PRIVMSG ada :an old friend");
    world.receive(":cleo!m@elsewhere PRIVMSG ada :buy this");
    world.receive(":cleo!m@elsewhere PRIVMSG ada :now");
    assert!(request(&mut world, "cleo").is_some());
    world.effects.clear();
    delete(&mut world, "cleo");
    let is_closed =
        |notice: &&Notice| matches!(notice, Notice::ChatClosed { chat, .. } if chat == "cleo");
    assert!(world.notices().iter().any(is_closed));
    world.receive(":cleo!m@elsewhere PRIVMSG ada :still here");
    assert_eq!(request(&mut world, "cleo").as_deref(), Some("still here"));
    // Only a request can be deleted in this way.
    accept(&mut world, "cleo");
    delete(&mut world, "cleo");
    assert_eq!(world.history("cleo"), ["cleo an old friend", "cleo still here"]);
}

#[test]
fn a_request_ends_with_its_last_message() {
    let mut world = World::online();
    world.receive(":cleo!c@h PRIVMSG ada :one");
    let one = chat(&mut world, "cleo").request.clone().unwrap().id;
    world.receive(":cleo!c@h PRIVMSG ada :two");
    let two = chat(&mut world, "cleo").request.clone().unwrap().id;
    let (network, chat) = ("Test".to_owned(), "cleo".to_owned());
    world.request(Request::Delete { network: network.clone(), chat: chat.clone(), line: two });
    assert_eq!(request(&mut world, "cleo").as_deref(), Some("one"));
    world.effects.clear();
    world.request(Request::Delete { network: network.clone(), chat: chat.clone(), line: one });
    assert!(world.notices().contains(&&Notice::ChatClosed { network, chat }));
}

#[test]
fn a_question_finds_the_account_where_messages_have_none() {
    let mut world = World::online();
    let answer = |world: &mut World, nick: &str| {
        world.receive(&format!(":irc.test 311 ada {nick} c h * :C"));
        world.receive(&format!(":irc.test 330 ada {nick} cleo :is logged in as"));
        world.receive(&format!(":irc.test 318 ada {nick} :End"));
    };
    world.receive(":cleo!c@h PRIVMSG ada :hello");
    assert_eq!(world.sent(), ["WHOIS cleo"]);
    answer(&mut world, "cleo");
    assert!(request(&mut world, "cleo").is_some(), "the user does not know this account yet");
    world.say("cleo", "hi");
    world.receive(":cleo_!c@elsewhere PRIVMSG ada :me again");
    assert_eq!(notifications(&mut world), [""; 0]);
    answer(&mut world, "cleo_");
    assert_eq!(request(&mut world, "cleo_"), None);
    assert_eq!(notifications(&mut world), ["cleo_"]);

    let mut world = with_accounts();
    world.receive(":cleo!c@h PRIVMSG ada :hello");
    assert_eq!(world.sent(), [""; 0], "the server has told that there is no account");
}

#[test]
fn someone_new_does_not_see_that_the_user_writes() {
    let mut world = with_accounts();
    let privacy = PrivacySettings { send_typing: true, ..PrivacySettings::default() };
    let preferences = Preferences { privacy, ..Preferences::default() };
    world.request(Request::ChangePreferences { preferences });
    world.effects.clear();
    let typing =
        Request::Typing { network: "Test".to_owned(), chat: "cleo".to_owned(), is_active: true };
    world.receive(":cleo!c@h PRIVMSG ada :hello");
    world.request(typing.clone());
    assert_eq!(world.sent(), [""; 0]);
    accept(&mut world, "cleo");
    world.request(typing);
    assert_eq!(world.sent(), ["@+typing=active TAGMSG cleo"]);
}

#[test]
fn a_deleted_request_takes_its_saved_messages_along() {
    let mut world = with_accounts();
    world.receive("@account=cleo :cleo!c@test PRIVMSG ada :hello");
    let line = world.line("cleo", "hello");
    let (network, chat) = ("Test".to_owned(), "cleo".to_owned());
    world.request(Request::Save { network, chat, line, note: String::new() });
    world.effects.clear();
    delete(&mut world, "cleo");
    let is_told = |notice: &&Notice| matches!(notice, Notice::Saved { count: 0 });
    assert!(world.notices().iter().any(is_told), "{:?}", world.notices());
}
