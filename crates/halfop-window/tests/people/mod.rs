//! What the played background part knows about a person.

use halfop_link::{Details, Hit, Kind, Line, Notice, Person, Presence};

use super::{MINUTE, START};

const DAY: i64 = 24 * 60 * MINUTE;

/// The messages are from another year, as in the search, because a card shows a time for those of today.
fn last(texts: &[(&str, &str)], nick: &str) -> Vec<Hit> {
    let hit = |(id, (chat, text)): (i64, &(&str, &str))| Hit {
        network: "Libera.Chat".to_owned(),
        chat: (*chat).to_owned(),
        line: Line {
            id,
            time: START - (369 + id) * DAY,
            nick: nick.to_owned(),
            kind: if *text == "waves" { Kind::Action } else { Kind::Message },
            text: (*text).to_owned(),
            is_own: false,
            is_mention: false,
            delivery: halfop_link::Delivery::Sent,
        },
    };
    (1..).zip(texts).map(hit).collect()
}

/// The answers to a question about a person, one after the other.
pub fn answers(network: &str, nick: &str, program: Option<&str>) -> Vec<Notice> {
    let answer = |mut person: Person| {
        person.details.program = program.map(str::to_owned);
        Notice::Person { network: network.to_owned(), person: Box::new(person) }
    };
    people(nick).into_iter().map(answer).collect()
}

fn people(nick: &str) -> Vec<Person> {
    let person = Person {
        nick: nick.to_owned(),
        presence: Presence::Online,
        channels: vec!["#fedora".to_owned()],
        ..Person::default()
    };
    match nick {
        "adam" => {
            let first = Person {
                account: Some("adam".to_owned()),
                is_starred: true,
                note: "Maintains mesa, met at Flock".to_owned(),
                channels: ["#fedora", "#gtk", "#rust"].map(str::to_owned).to_vec(),
                last: last(
                    &[
                        ("#fedora", "\u{2}mesa\u{2} 26.3.2 is in updates-testing"),
                        (
                            "adam",
                            "I can show you that tomorrow, it is easier than it looks. Bring the laptop with the two screens, and we look at it together",
                        ),
                        ("#gtk", "waves"),
                    ],
                    nick,
                ),
                ..person
            };
            let second = Person {
                presence: Presence::Away { text: "at lunch until two".to_owned() },
                details: Details {
                    real_name: Some("Adam".to_owned()),
                    address: Some("~adam@fedora/adam".to_owned()),
                    server: Some("lead.libera.chat".to_owned()),
                    program: None,
                    is_encrypted: true,
                },
                ..first.clone()
            };
            vec![first, second]
        }
        "ada" => vec![Person { is_own: true, account: Some("ada".to_owned()), ..person }],
        // The server says nothing more about the others.
        _ => vec![person],
    }
}
