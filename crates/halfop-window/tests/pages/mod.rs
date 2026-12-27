//! Scenes of the pages with messages of all chats.

use super::*;

/// A click on the first row of the list, and on the second one.
const OPEN_MENTIONS: &[&str] = &["mousemove", "100", "75", "click", "1"];
const OPEN_SAVED: &[&str] = &["mousemove", "100", "113", "click", "1"];

fn line(id: i64, minutes: i64, nick: &str, text: &str) -> Line {
    Line {
        id,
        // The messages are from another year, as in the search.
        time: START - 370 * 24 * 60 * MINUTE + minutes * MINUTE,
        nick: nick.to_owned(),
        kind: Kind::Message,
        text: text.to_owned(),
        is_own: nick == "ada",
        is_mention: text.contains("ada"),
        delivery: Delivery::Sent,
        note: None,
    }
}

fn hit(chat: &str, line: Line) -> Hit {
    let (network, chat) = ("Libera.Chat".to_owned(), chat.to_owned());
    Hit { network, chat, line, before: None, after: None }
}

/// Two unread messages, and three that the user has read.
fn mentions() -> Vec<Hit> {
    let around = |before: Option<Line>, hit: Hit, after: Option<Line>| Hit { before, after, ..hit };
    vec![
        around(
            Some(line(210, 50, "kevin", "the macro takes only one of them")),
            hit(
                "#rust",
                line(
                    211,
                    51,
                    "dana",
                    "ada: can you look at my \u{2}error\u{2}? https://example.org/paste/4711",
                ),
            ),
            None,
        ),
        around(
            Some(line(140, 12, "kevin", "who knows how the borrow checker sees a loop?")),
            hit(
                "#rust",
                line(
                    141,
                    14,
                    "a_very_long_nick_name",
                    "ada wrote about that last week, and the text was good. It had an example with a list that grows",
                ),
            ),
            Some(line(142, 14, "kevin", "thanks, I look for it")),
        ),
        around(
            Some(line(7, -400, "adam", "does the new kernel work for someone?")),
            hit("#fedora", line(8, -399, "beth", "ada: did you try it on Silverblue?")),
            Some(line(9, -390, "ada", "yes, it works here")),
        ),
        around(
            Some(line(5, -3_000, "adam", "the meeting is at two")),
            hit("#fedora", line(6, -2_990, "adam", "ada, can you come?")),
            Some(line(7, -2_980, "ada", "sure")),
        ),
        around(None, hit("#gtk", line(2, -9_000, "dana", "ada: welcome")), None),
    ]
}

fn saved() -> Vec<Hit> {
    let with = |mut hit: Hit, note: &str| {
        hit.line.note = Some(note.to_owned());
        hit
    };
    let command = "\u{11}rpm-ostree upgrade\u{11} and then a reboot, the old version stays in the menu of the start";
    let mut deleted = hit("beth", line(4, -4_000, "beth", ""));
    deleted.line.kind = Kind::Deleted { by: "beth".to_owned() };
    vec![
        with(hit("#fedora", line(9, 40, "adam", command)), "for the laptop of my sister"),
        with(
            hit(
                "#fedora",
                line(8, 38, "kevin", "https://docs.fedoraproject.org/en-US/fedora-silverblue/"),
            ),
            "",
        ),
        with(
            hit(
                "#gtk",
                line(6, -300, "dana", "a list view needs a factory, and it uses each row again"),
            ),
            "Read this again before the next talk. The part about the rows explains why the pictures came back in the wrong place",
        ),
        with(deleted, "ask beth for the address again"),
    ]
}

pub fn scenes(full: &Scene) -> Vec<Scene> {
    let mentions = Scene { hits: mentions(), ..full.clone() };
    let saved = Scene { hits: saved(), ..full.clone() };
    let save = Request::Save {
        network: "Libera.Chat".to_owned(),
        chat: "#fedora".to_owned(),
        line: 17,
        note: String::new(),
    };
    vec![
        Scene {
            name: "mentions-unread",
            looks: ONE,
            steps: &[OPEN_MENTIONS, &["mousemove", "300", "75", "click", "1"], &AWAY],
            ..mentions.clone()
        },
        Scene {
            name: "mentions-empty",
            looks: BOTH,
            steps: &[OPEN_MENTIONS, &AWAY],
            ..full.clone()
        },
        // The search on a page starts with its filter.
        Scene {
            name: "mentions-search",
            looks: ONE,
            steps: &[OPEN_MENTIONS, &AWAY, OPEN_SEARCH, &["type", "error"]],
            ..mentions.clone()
        },
        Scene { name: "mentions", looks: &LOOKS, steps: &[OPEN_MENTIONS, &AWAY], ..mentions },
        Scene {
            name: "saved-menu",
            looks: BOTH,
            steps: &[OPEN_SAVED, &["key", "shift+F10"], &AWAY],
            ..saved.clone()
        },
        Scene {
            name: "saved-note",
            looks: LOOKS.first_chunk::<4>().unwrap(),
            steps: &[OPEN_SAVED, &["key", "ctrl+s"], &AWAY],
            ..saved.clone()
        },
        Scene {
            name: "saved-note-narrow",
            looks: NARROW,
            steps: &[OPEN_SAVED, &AWAY, &["key", "ctrl+s"]],
            ..saved.clone()
        },
        Scene { name: "saved", looks: &LOOKS, steps: &[OPEN_SAVED, &AWAY], ..saved },
        // A notice offers the note, so nobody has to write one.
        Scene {
            name: "message-save",
            looks: BOTH,
            steps: &[&["key", "ctrl+Up"], &["key", "ctrl+s"]],
            asks: vec![save],
            ..full.clone()
        },
    ]
}

/// What a search finds, with only the unread hits or without them if it wants that.
pub fn found(scene: &Scene, query: &halfop_link::Query) -> Vec<Hit> {
    let is_unread = |hit: &Hit| {
        let mut networks = scene.networks.iter().filter(|network| network.name == hit.network);
        let is_it = |chat: &&Chat| chat.name == hit.chat;
        let chat = networks.find_map(|network| network.chats.iter().find(is_it));
        chat.is_some_and(|chat| hit.line.id > chat.seen)
    };
    let mut hits = scene.hits.clone();
    if query.wanted.contains(&Term::Unread) {
        hits.retain(is_unread);
    } else if query.excluded.contains(&Term::Unread) {
        hits.retain(|hit| !is_unread(hit));
    }
    hits
}
