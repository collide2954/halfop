//! Draws each screen in each state, and compares it with its approved picture in `tests/look`.
//!
//! The test needs Xvfb, `ImageMagick`, `xdotool` and the fonts of Fedora, so it runs in the container of CI:
//! `cargo test -p halfop-window --test look -- --ignored`. With `HALFOP_LOOK=approve`, it writes the pictures.
//! `HALFOP_SCENES="jump add"` draws only the scenes whose name starts with `jump` or `add`. `HALFOP_PART=0/3` draws
//! every third picture from the first one, so that three programs can share the work.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

mod pages;
mod people;
mod systemd;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::systemd::Systemd;
use halfop_link::{
    Cause, Chat, Delivery, Hit, Ignored, Keyword, Kind, Line, ListedChannel, Member, Mistake, Mute,
    Network, NetworkSettings, Notice, Outside, Password, Preferences, Refusal, Request, Section,
    State, Term, VERSION, decode, encode,
};

/// The approved picture and the new one come from the same programs and fonts, so they are nearly equal.
const TOLERANCE: f64 = 0.1;
const LIMIT: Duration = Duration::from_secs(30);

/// 28 December 2026, 20:14 in UTC.
const START: i64 = 1_798_488_840_000;
const MINUTE: i64 = 60_000;

#[derive(Clone, Copy)]
struct Look {
    name: &'static str,
    size: (u32, u32),
    is_dark: bool,
    has_high_contrast: bool,
}

const LIGHT: Look =
    Look { name: "light", size: (1000, 680), is_dark: false, has_high_contrast: false };
const DARK: Look = Look { name: "dark", is_dark: true, ..LIGHT };
const PHONE: Look = Look { name: "phone", size: (360, 680), ..DARK };
const LOOKS: [Look; 6] = [
    LIGHT,
    DARK,
    Look { name: "light-contrast", has_high_contrast: true, ..LIGHT },
    Look { name: "dark-contrast", has_high_contrast: true, ..DARK },
    Look { name: "tiled", size: (700, 680), ..LIGHT },
    PHONE,
];

fn chat(name: &str, topic: &str, unread: u32, mentions: u32) -> Chat {
    Chat {
        name: name.to_owned(),
        is_channel: name.starts_with('#'),
        is_joined: true,
        topic: topic.to_owned(),
        unread,
        mentions,
        seen: 9,
        ..Chat::default()
    }
}

fn networks(state: State) -> Vec<Network> {
    let topic = "Fedora 45 is out | Read https://docs.fedoraproject.org before you ask | Be kind";
    vec![
        Network {
            name: "Libera.Chat".to_owned(),
            nick: "ada".to_owned(),
            account: Some("ada".to_owned()),
            state,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.libera.chat".to_owned(),
            chats: vec![
                chat("", "", 0, 0),
                chat("#fedora", topic, 0, 0),
                chat("#gtk", "", 0, 0),
                chat("#rust", "", 128, 2),
                chat("beth", "", 1, 1),
            ],
        },
        Network {
            name: "OFTC".to_owned(),
            nick: "ada".to_owned(),
            account: Some("ada".to_owned()),
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.oftc.net".to_owned(),
            chats: vec![chat("", "", 0, 0), chat("#debian", "", 3, 0)],
        },
    ]
}

/// The settings of the first network.
fn settings() -> NetworkSettings {
    NetworkSettings {
        name: "Libera.Chat".to_owned(),
        host: "irc.libera.chat".to_owned(),
        port: 6697,
        tls: true,
        nick: "ada".to_owned(),
        second_nick: None,
        real_name: None,
        account: Some("ada".to_owned()),
        channels: ["#fedora", "#gtk", "#rust"].map(str::to_owned).to_vec(),
        connect: true,
    }
}

fn lines() -> Vec<Line> {
    let texts: [(i64, &str, Kind, &str); 17] = [
        (0, "adam", Kind::Message, "F45 updates are up, mesa is in there too"),
        (0, "adam", Kind::Message, "you need a reboot after it"),
        (0, "kevin", Kind::Message, "thanks"),
        (1, "beth", Kind::Message, "does it fix the crash with two screens?"),
        (
            1,
            "adam",
            Kind::Message,
            "yes, since 26.3.2. The notes are at https://bodhi.fedoraproject.org/updates/",
        ),
        (3, "erin", Kind::Join, ""),
        (3, "carl", Kind::Quit, "bye"),
        (3, "frida", Kind::Join, ""),
        (
            4,
            "ada",
            Kind::Message,
            "It works here, on a laptop with one more screen over USB-C. The first start after the update took a minute, because it built the shader cache again.",
        ),
        (
            5,
            "frida",
            Kind::Message,
            "hi all, \u{2}first time\u{2} here. Is \u{11}rpm-ostree upgrade\u{11} enough?",
        ),
        (
            6,
            "adam",
            Kind::Topic,
            "Fedora 45 is out | Read https://docs.fedoraproject.org before you ask | Be kind",
        ),
        (6, "kevin", Kind::Action, "waves"),
        (7, "a_very_long_nick_name", Kind::Message, "yes, and then a reboot"),
        (8, "beth", Kind::Message, "ada: did you try it on Silverblue?"),
        (8, "dana", Kind::Kick { who: "spammer".to_owned() }, "advertising"),
        (9, "ChanServ", Kind::Service, "Welcome to #fedora. The rules are on the wiki."),
        (9, "beth", Kind::Message, "no hurry"),
    ];
    let lines = (1..).zip(texts).map(|(id, (minute, nick, kind, text))| Line {
        id,
        time: START + minute * MINUTE,
        nick: nick.to_owned(),
        is_mention: text.starts_with("ada:"),
        delivery: Delivery::Sent,
        kind,
        text: text.to_owned(),
        is_own: nick == "ada",
        note: None,
    });
    lines.collect()
}

/// A chat with more new messages than the window has space for.
fn long_talk(last: i64, mention: Option<i64>) -> Vec<Line> {
    let texts = ["it works here too", "which kernel is that?", "7.3.11, from the stable updates"];
    let mut lines = lines();
    for id in 18..=last {
        let index = usize::try_from(id).unwrap();
        let is_mention = mention == Some(id);
        lines.push(Line {
            id,
            time: START + (id - 8) * MINUTE,
            nick: ["adam", "beth", "kevin"][index % 3].to_owned(),
            kind: Kind::Message,
            text: if is_mention { "ada: and yours?" } else { texts[index % 3] }.to_owned(),
            is_own: false,
            is_mention,
            delivery: Delivery::Sent,
            note: None,
        });
    }
    lines
}

/// The other busy channel, whose messages after the ninth are unread.
fn rust_talk() -> Vec<Line> {
    let texts = [
        ("mara", "does anyone use the new trait solver already?"),
        ("jonas", "yes, for a month now. Two crates needed a small change"),
        ("mara", "which ones?"),
        ("jonas", "one of my own, and an old version of a parser"),
        ("kevin", "the build is faster here too"),
        ("sofia", "I still wait for the next stable version"),
        ("jonas", "that is in three weeks"),
    ];
    let line = |id: i64| {
        let index = usize::try_from(id - 1).unwrap() % texts.len();
        let is_mention = matches!(id, 12 | 90);
        Line {
            id,
            time: START + (id - 120) * MINUTE,
            nick: texts[index].0.to_owned(),
            kind: Kind::Message,
            text: if is_mention { "ada: and you?" } else { texts[index].1 }.to_owned(),
            is_own: false,
            is_mention,
            delivery: Delivery::Sent,
            note: None,
        }
    };
    (1..=9 + 128).map(line).collect()
}

/// Own messages: one is on its way, some wait for it, and others did not arrive.
fn unsent() -> Vec<Line> {
    let failed = |reason: &str| Delivery::Failed { reason: reason.to_owned() };
    let texts = [
        ("is it safe to update now?", failed("You are not allowed to speak here")),
        ("I have a backup", Delivery::Unconfirmed),
        ("and a second computer", Delivery::Unconfirmed),
        ("then I will try it", Delivery::Sent),
        ("  sudo rpm-ostree upgrade", Delivery::Waiting),
        ("  systemctl reboot", Delivery::Waiting),
        ("  rpm-ostree status", Delivery::Waiting),
        ("  podman system prune", Delivery::Waiting),
    ];
    let mut lines = lines();
    lines.extend((18..).zip(texts).map(|(id, (text, delivery))| Line {
        id,
        time: START + 10 * MINUTE,
        nick: "ada".to_owned(),
        kind: Kind::Message,
        text: text.to_owned(),
        is_own: true,
        is_mention: false,
        delivery,
        note: None,
    }));
    lines
}

fn ignored(name: &str) -> Ignored {
    Ignored { network: "Libera.Chat".to_owned(), name: name.to_owned(), is_account: false }
}

/// So few lines that the new ones surely fit below a banner on a phone. With all lines, some pixels decide it.
fn few_lines() -> Vec<Line> {
    let mut lines = lines();
    lines.truncate(lines.len() - 2);
    lines
}

/// What a server knows about a person.
fn whois() -> Vec<Line> {
    let texts = [
        "beth is ~beth@user/beth, with the name Beth",
        "beth is in #fedora @#gtk",
        "beth uses the server lead.libera.chat (Prague, CZ, EU)",
        "beth is using a secure connection",
        "beth was quiet for 2 minutes",
        "beth is logged in as beth",
    ];
    let mut lines = lines();
    lines.extend((18..).zip(texts).map(|(id, text)| Line {
        id,
        time: START + 10 * MINUTE,
        nick: String::new(),
        kind: Kind::Server,
        text: text.to_owned(),
        is_own: false,
        is_mention: false,
        delivery: Delivery::Sent,
        note: None,
    }));
    lines
}

/// Messages with colors and styles, and others that try to look like something else.
fn styled() -> Vec<Line> {
    let colors: Vec<_> = (0..16).map(|code| format!("\u{3}{code:02}{code:02}\u{3}")).collect();
    let texts = [
        ("infobot", format!("text in color: {}", colors.join(" "))),
        ("infobot", "on a color: \u{3}00,04 failed \u{3} \u{3}01,09 passed \u{3} \u{3}08,02 waits \u{3} \u{3}04,04 same \u{3}".to_owned()),
        ("infobot", "\u{16} reversed \u{16} and \u{3}04,08\u{16} both \u{f} and \u{4}ff8800orange\u{4}".to_owned()),
        ("beth", "\u{2}bold\u{2} \u{1d}italic\u{1d} \u{1f}underline\u{1f} \u{1e}strike\u{1e} \u{11}monospace\u{11}".to_owned()),
        ("kevin", format!("H{0}e{0}l{0}p stays in its line", "\u{30d}\u{321}\u{340}\u{316}".repeat(9))),
        ("kevin", "HTTPS://Example.org/Path and https://example.org are links".to_owned()),
        ("kevin", "https://ex\u{430}mple.org/login".to_owned()),
    ];
    let mut lines = lines();
    lines.extend((18..).zip(texts).map(|(id, (nick, text))| Line {
        id,
        time: START + 10 * MINUTE,
        nick: nick.to_owned(),
        kind: Kind::Message,
        text,
        is_own: false,
        is_mention: false,
        delivery: Delivery::Sent,
        note: None,
    }));
    lines
}

/// Messages with the text "mesa" in three chats, the newest first. They are from 2025, because the page shows a time
/// for the messages of today, and no year for those of this year.
fn hits() -> Vec<Hit> {
    let day = 24 * 60 * MINUTE;
    let texts = [
        ("beth", 0, "beth", "can you help me with mesa tomorrow?"),
        (
            "#gtk",
            3 * MINUTE,
            "dana",
            "it works with \u{2}Mesa\u{2} 26.3, and the new renderer needs it: https://example.org/mesa/26.3/notes",
        ),
        ("#fedora", 9 * MINUTE, "adam", "mesa 26.3.2 is in updates-testing"),
        ("#gtk", 2 * day, "kevin", "MESA or the kernel, one of them is slow"),
        (
            "#fedora",
            5 * day,
            "a_very_long_nickname",
            "does someone else see broken shadows since the last mesa update? They are gone when I start the program again, and they come back after some minutes",
        ),
        ("#fedora", 400 * day, "adam", "mesa 25.3 is stable now"),
    ];
    // The newest message has the highest number.
    (1..=6)
        .rev()
        .zip(texts)
        .map(|(id, (chat, age, nick, text))| Hit {
            network: "Libera.Chat".to_owned(),
            chat: chat.to_owned(),
            line: Line {
                id,
                time: START - 370 * day - age,
                nick: nick.to_owned(),
                kind: Kind::Message,
                text: text.to_owned(),
                is_own: false,
                is_mention: false,
                delivery: Delivery::Sent,
                note: None,
            },
            before: None,
            after: None,
        })
        .collect()
}

fn members() -> Vec<Member> {
    let people = [
        ("@", "adam", false),
        ("@", "dana", false),
        ("+", "beth", false),
        ("", "a_very_long_nick_name", false),
        ("", "ada", false),
        ("", "erin", true),
        ("", "frida", false),
        ("", "infobot", false),
        ("", "kevin", true),
    ];
    let members = people.into_iter().map(|(sign, nick, is_away)| Member {
        nick: nick.to_owned(),
        sign: sign.to_owned(),
        is_away,
        is_starred: false,
    });
    members.collect()
}

/// What the background part answers in a scene.
#[expect(clippy::struct_excessive_bools, reason = "a scene names only what is special about it")]
#[derive(Clone)]
struct Scene {
    name: &'static str,
    networks: Vec<Network>,
    lines: Vec<Line>,
    members: Vec<Member>,
    looks: &'static [Look],
    /// The version of the background part.
    version: u32,
    /// An update replaced the background part.
    is_replaced: bool,
    crashes_often: bool,
    has_24_hours: bool,
    /// The window chooses its size.
    has_own_size: bool,
    has_animations: bool,
    preferences: Preferences,
    /// What is wrong in the settings file.
    mistake: Option<Mistake>,
    /// The networks that the repaired file adds.
    repaired: Vec<Network>,
    /// The title and the text of something that happened without a window.
    report: Option<(&'static str, &'static str)>,
    /// What another program asks for at the start.
    arguments: &'static [&'static str],
    /// What the user does, as arguments for `xdotool`.
    steps: &'static [&'static [&'static str]],
    /// What the window asks for because of these steps.
    asks: Vec<Request>,
    /// The background part refuses the networks of a form with this text.
    problem: Option<&'static str>,
    /// What each search finds.
    hits: Vec<Hit>,
    /// How the server answers the question for its channels.
    listing: Listing,
    /// What never comes, so that the window shows its gray shapes.
    missing: Option<Missing>,
    /// The people who write in the open chat.
    writers: &'static [&'static str],
    ignored: Vec<Ignored>,
    /// The window changes by itself for so long after the last step.
    rest: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Missing {
    /// The background part has not answered since the last time.
    Everything,
    Messages,
    Hits,
}

impl Scene {
    fn leaves_out(&self, request: &Request) -> bool {
        match self.missing {
            None => false,
            Some(Missing::Everything) => true,
            Some(Missing::Messages) => matches!(request, Request::History { .. }),
            Some(Missing::Hits) => matches!(request, Request::Search { .. }),
        }
    }

    fn is_unread(&self, name: &str) -> bool {
        let mut chats = self.networks.iter().flat_map(|network| &network.chats);
        chats.any(|chat| chat.name == name && chat.unread > 0)
    }

    fn lines_of(&self, chat: &str) -> Vec<Line> {
        let request = people::requests(chat);
        match chat {
            "#rust" => rust_talk(),
            _ if !request.is_empty() => request,
            _ => self.lines.clone(),
        }
    }

    /// The message of the user, as the server sends it back.
    fn own_line(&self, chat: &str, text: String) -> Line {
        Line {
            id: self.lines_of(chat).last().map_or(1, |line| line.id + 1),
            time: START + 18 * MINUTE,
            nick: "ada".to_owned(),
            kind: Kind::Message,
            text,
            is_own: true,
            is_mention: false,
            delivery: Delivery::Sent,
            note: None,
        }
    }
}

/// The form suggests the name of the user, which is different on each computer. The keys go from the network to the
/// nick, and then to the channel.
const TYPE_NICK: [&[&str]; 3] = [&["key", "Tab", "ctrl+a"], &["type", "ada"], &["key", "Tab"]];
const SEND_FORM: [&[&str]; 11] = [
    &["key", "space"],
    &["key", "End"],
    &["key", "Return"],
    &["key", "Tab"],
    &["type", "irc.example.org"],
    &["key", "Tab", "ctrl+a"],
    &["type", "ada"],
    &["key", "Tab", "Tab", "space"],
    &["key", "Tab", "Tab"],
    &["type", "secret"],
    &["key", "Return"],
];
const FILL_FORM: &[&[&str]] = SEND_FORM.first_chunk::<10>().unwrap();
/// A click on the button above the list.
const ADD_NETWORK: [&[&str]; 2] = [&["mousemove", "20", "23", "click", "1"], &AWAY];

/// A click on the first channel in a narrow window.
const OPEN_CHAT: [&[&str]; 1] =
    [&["mousemove", "100", "169", "click", "1", "mousemove", "1200", "800"]];

/// A text of more than one message.
const TWO_MESSAGES: &str = "I have the same laptop, and the second screen works since the last update of mesa. \
    Before that, it was black after each start, and I had to pull the cable and put it in again. \
    What helped me for some weeks was the older kernel, because you can select it in the menu at the start. \
    Now I use the new one again, and I have seen no problem for three days. \
    If yours is still black, look at the journal of the last start, and send the part with the graphics card to the \
    people in the other channel";
/// A link that does not fit into one message.
const LONG_LINK: &str = "https://example.org/map?points=\
    52.5200,13.4050;48.1371,11.5754;50.1109,8.6821;53.5511,9.9937;50.9375,6.9603;48.7758,9.1829;\
    51.2277,6.7735;51.3397,12.3731;51.0504,13.7373;52.3759,9.7320;49.4521,11.0767;53.0793,8.8017;\
    51.5136,7.4653;51.4556,7.0116;49.4875,8.4660;49.0069,8.4037;50.3569,7.5890;54.3233,10.1228;\
    51.9607,7.6261;47.9990,7.8421;50.8278,12.9214;50.9848,11.0299;49.8728,8.6512;54.0924,12.0991";
/// A text whose styles come from the keys.
const STYLES: &[&[&str]] = &[
    OPEN_CHAT[0],
    &["key", "ctrl+b"],
    &["type", "Careful:"],
    &["key", "ctrl+b"],
    &["type", " the "],
    &["key", "ctrl+i"],
    &["type", "first"],
    &["key", "ctrl+i"],
    &["type", " start after "],
    &["key", "ctrl+e"],
    &["type", "rpm-ostree upgrade"],
    &["key", "ctrl+e"],
    &["type", " takes a minute"],
    &["key", "ctrl+shift+Left", "ctrl+b"],
];
const SLASH: [&[&str]; 2] = [OPEN_CHAT[0], &["type", "/"]];
const TAB: [&[&str]; 3] = [OPEN_CHAT[0], &["type", "thanks a"], &["key", "Tab"]];

/// A click with `Alt` on the channel with many new messages.
const PEEK: &[&[&str]] = &[&[
    "keydown",
    "alt",
    "mousemove",
    "60",
    "224",
    "click",
    "1",
    "keyup",
    "alt",
    "mousemove",
    "1200",
    "800",
]];
/// A right click on the same channel.
const OPEN_CHAT_MENU: [&[&str]; 2] = [
    &["mousemove", "60", "224", "click", "3"],
    // The menu has to notice that the pointer leaves it.
    &["mousemove", "500", "400", "mousemove", "1200", "800"],
];

/// Drags the private chat to a place above the first channel of its network.
const DRAG: &[&str] = &[
    "mousemove",
    "80",
    "309",
    "mousedown",
    "1",
    "sleep",
    "0.4",
    "mousemove",
    "84",
    "298",
    "sleep",
    "0.4",
    "mousemove",
    "100",
    "248",
    "sleep",
    "0.4",
    "mousemove",
    "100",
    "222",
];

/// The button for the menu of the open chat.
const HEADER_MENU: &[&str] = &["mousemove", "932", "28", "click", "1"];

/// A right click on a message.
const OPEN_MESSAGE_MENU: [&[&str]; 2] = [
    &["mousemove", "500", "216", "click", "3"],
    &["mousemove", "300", "600", "mousemove", "1200", "800"],
];

/// Turns the wheel of the mouse until the last message is visible.
const TO_END: [&str; 7] = ["mousemove", "350", "400", "click", "--repeat", "20", "5"];

/// Four lines in the message field, the third of which looks like a command, and then Enter.
const LONG_TEXT: [&[&str]; 8] = [
    &["type", "One thing at a time:"],
    &["key", "shift+Return"],
    &["type", "first the update,"],
    &["key", "shift+Return"],
    &["type", "/then a reboot,"],
    &["key", "shift+Return"],
    &["type", "and then a look at the journal."],
    &["key", "Return"],
];

/// A right click on the first network.
const OPEN_MENU: &[&[&str]] =
    &[&["mousemove", "60", "119", "click", "3", "mousemove", "1200", "800"]];
const OPEN_EDIT: &[&[&str]] = &[OPEN_MENU[0], &["key", "e"]];
const OPEN_REMOVE: &[&[&str]] = &[OPEN_MENU[0], &["key", "r"]];
/// The same with the mouse. After a key, a slow computer shows where the focus is, and a fast one does not.
const CLICK_REMOVE: &[&[&str]] =
    &[OPEN_MENU[0], &["mousemove", "110", "310", "click", "1", "mousemove", "1200", "800"]];
/// From the field to the first network, and through its menu to the last pause.
const PAUSE_WITH_KEYS: [&[&str]; 7] = [
    &["key", "Tab", "Tab", "Tab"],
    &["key", "Up"],
    &["key", "Menu"],
    &["key", "Down", "Down", "Down"],
    &["key", "Return"],
    &["key", "Down", "Down", "Down"],
    &["key", "Return"],
];

/// The user repairs the settings file. This step does not use `xdotool`.
const REPAIR: [&str; 1] = ["repair"];
/// The background part crashes for the last time. This step does not use `xdotool` either.
const CRASH: [&str; 1] = ["crash"];

const REPORT: (&str, &str) = (
    "The History Was Damaged",
    "Halfop copied 5120 lines into a new file. About 3 lines are lost. The damaged file is still there: /home/ada/.local/share/halfop/history.db.damaged",
);

const OPEN_SEARCH: &[&str] = &["key", "ctrl+f"];

/// The time after a key until the frame around the focus goes away by itself.
const FOCUS_TIME: Duration = Duration::from_secs(4);

/// The time until a message that the user wanted to see looks like the others again.
const ATTENTION: Duration = Duration::from_secs(4);

/// The mouse pointer far away from everything that it could change.
const AWAY: [&str; 3] = ["mousemove", "1200", "800"];
const NARROW: &[Look] = &[PHONE];
const BOTH: &[Look] = LOOKS.first_chunk::<2>().unwrap();
const ONE: &[Look] = LOOKS.first_chunk::<1>().unwrap();

fn scenes() -> Vec<Scene> {
    let full = Scene {
        name: "chat",
        networks: networks(State::Online),
        lines: lines(),
        members: members(),
        looks: &LOOKS,
        version: VERSION,
        is_replaced: false,
        crashes_often: false,
        has_24_hours: true,
        has_own_size: false,
        has_animations: false,
        preferences: Preferences::default(),
        mistake: None,
        repaired: Vec::new(),
        report: None,
        arguments: &[],
        steps: &[],
        asks: Vec::new(),
        problem: None,
        hits: Vec::new(),
        listing: Listing::Complete,
        missing: None,
        writers: &[],
        ignored: Vec::new(),
        rest: Duration::from_millis(500),
    };
    let mut scenes = chat_scenes(&full);
    scenes.extend(writing_scenes(&full));
    scenes.extend(message_scenes(&full));
    scenes.extend(peek_scenes(&full));
    scenes.extend(people_scenes(&full));
    scenes.extend(request_scenes(&full));
    scenes.extend(pages::scenes(&full));
    scenes.extend(about_scenes(&full));
    scenes.extend(list_scenes(&full));
    scenes.push(chat_settings_scene(&full));
    scenes.extend(settings_scenes(&full));
    scenes.extend(shortcut_scenes(&full));
    scenes.extend(crash_scenes(&full));
    scenes.extend(closing_scenes(&full));
    scenes.extend(search_scenes(&full));
    scenes.extend(form_scenes(&full));
    scenes.extend(network_scenes(&full));
    scenes.extend(edit_scenes(&full));
    scenes.extend(problem_scenes(&full));
    scenes.extend(connection_scenes(&full));
    scenes.extend(stopped_scenes(&full));
    scenes.extend(mistake_scenes(&full));
    scenes.extend(open_scenes(&full));
    scenes.extend(link_scenes(&full));
    scenes.extend(channel_scenes(&full));
    scenes.extend(outside_scenes(&full));
    scenes.extend(arrival_scenes(&full));
    scenes.push(full);
    scenes
}

/// The way to the reports of the last crashes. The other pages of this dialog have versions, which change too often for a
/// picture.
fn about_scenes(full: &Scene) -> Vec<Scene> {
    const HELP: [&str; 5] = ["mousemove", "500", "487", "click", "1"];
    const HELP_NARROW: [&str; 5] = ["mousemove", "180", "558", "click", "1"];
    vec![
        Scene {
            name: "about-help",
            looks: BOTH,
            steps: &[&["key", "F10"], &["key", "a"], &HELP, &AWAY],
            ..full.clone()
        },
        Scene {
            name: "about-help-narrow",
            looks: NARROW,
            steps: &[&["key", "F10"], &["key", "a"], &HELP_NARROW, &AWAY],
            ..full.clone()
        },
    ]
}

/// The cards of people. A click on a nick in the list of members opens them.
fn people_scenes(full: &Scene) -> Vec<Scene> {
    const PEOPLE: &[&str] = &["mousemove", "882", "28", "click", "1"];
    const ADAM: &[&str] = &["mousemove", "860", "113", "click", "1"];
    const ERIN: &[&str] = &["mousemove", "860", "378", "click", "1"];
    const KEVIN: &[&str] = &["mousemove", "860", "493", "click", "1"];
    const TO_LAST: &[&str] = &["mousemove", "500", "400", "click", "--repeat", "20", "5"];
    const DETAILS: &[&str] = &["mousemove", "500", "604", "click", "1"];
    let mut members = full.members.clone();
    members[0].is_starred = true;
    let full = &Scene { members, ..full.clone() };
    vec![
        Scene { name: "person", looks: BOTH, steps: &[PEOPLE, ADAM, &AWAY], ..full.clone() },
        Scene {
            name: "person-narrow",
            looks: NARROW,
            steps: &[
                OPEN_CHAT[0],
                &["mousemove", "240", "28", "click", "1"],
                &["mousemove", "250", "113", "click", "1"],
                &AWAY,
            ],
            ..full.clone()
        },
        Scene {
            name: "person-details",
            looks: BOTH,
            // The details take their place before the list can go on to them.
            steps: &[PEOPLE, ADAM, TO_LAST, DETAILS, &["sleep", "1"], TO_LAST, &AWAY],
            asks: vec![Request::AskProgram {
                network: "Libera.Chat".to_owned(),
                nick: "adam".to_owned(),
            }],
            ..full.clone()
        },
        // Little is known about this person.
        Scene { name: "person-new", looks: ONE, steps: &[PEOPLE, KEVIN, &AWAY], ..full.clone() },
        Scene {
            name: "person-offline",
            looks: BOTH,
            networks: offline_beth(),
            arguments: &["--open", "Libera.Chat", "beth"],
            ..full.clone()
        },
        Scene { name: "person-ignored", looks: ONE, steps: &[PEOPLE, ERIN, &AWAY], ..full.clone() },
    ]
}

/// The person of an open private chat is not on the network.
fn offline_beth() -> Vec<Network> {
    let mut networks = networks(State::Online);
    for chat in networks[0].chats.iter_mut().filter(|chat| chat.name == "beth") {
        (chat.is_offline, chat.unread) = (true, 0);
    }
    networks
}

/// The first messages of people whom the user does not know.
fn request_scenes(full: &Scene) -> Vec<Scene> {
    const REQUESTS: &[&str] = &["mousemove", "110", "75", "click", "1"];
    const CLEO: &[&str] = &["mousemove", "600", "150", "click", "1"];
    let mut networks = full.networks.clone();
    for (network, nick) in networks.iter_mut().zip(["cleo", "win_a_phone"]) {
        let request = people::requests(nick).pop();
        network.chats.push(Chat { request, ..chat(nick, "", 0, 0) });
    }
    let full = &Scene { networks, ..full.clone() };
    vec![
        Scene { name: "requests", looks: BOTH, steps: &[REQUESTS, &AWAY], ..full.clone() },
        Scene { name: "requests-narrow", looks: NARROW, steps: &[REQUESTS, &AWAY], ..full.clone() },
        Scene {
            name: "requests-read",
            looks: BOTH,
            steps: &[REQUESTS, CLEO, &AWAY],
            ..full.clone()
        },
        Scene {
            name: "requests-read-narrow",
            looks: NARROW,
            steps: &[REQUESTS, &["mousemove", "180", "140", "click", "1"], &AWAY],
            ..full.clone()
        },
        Scene {
            name: "requests-delete",
            looks: ONE,
            steps: &[REQUESTS, CLEO, &["mousemove", "764", "589", "click", "1"], &AWAY],
            ..full.clone()
        },
    ]
}

/// The window after several crashes in a row.
fn crash_scenes(full: &Scene) -> Vec<Scene> {
    let crashed = Scene { name: "no-chat", crashes_often: true, looks: &LOOKS, ..full.clone() };
    vec![
        // A click on a chat ends it.
        Scene {
            name: "no-chat-left",
            looks: ONE,
            steps: &[&["mousemove", "110", "157", "click", "1"], &AWAY],
            ..crashed.clone()
        },
        crashed,
    ]
}

const OPEN_SETTINGS: &[&str] = &["key", "ctrl+comma"];
/// The display of the test has no compositor, so the window has its border inside. The settings need all of 360 pixels.
const WIDER: [Look; 6] = {
    let mut looks = LOOKS;
    looks[5].size.0 += 10;
    looks
};

/// The shortcuts, and the size of the text that some of them change.
fn shortcut_scenes(full: &Scene) -> Vec<Scene> {
    let mut large = Preferences::default();
    large.messages.text_size = 150;
    let shortcuts = BTreeMap::from([("search".to_owned(), "Ctrl+J".to_owned())]);
    let changed = Preferences { shortcuts, ..Preferences::default() };
    vec![
        Scene {
            name: "settings-shortcuts",
            looks: &WIDER,
            steps: &[OPEN_SETTINGS, &["key", "alt+s"], &AWAY],
            preferences: changed.clone(),
            rest: FOCUS_TIME,
            ..full.clone()
        },
        Scene {
            name: "shortcut",
            looks: BOTH,
            // The first row is the jump to a chat, and the search has these keys.
            steps: &[
                OPEN_SETTINGS,
                &["key", "alt+s"],
                &["key", "Tab", "Return"],
                &["key", "ctrl+j"],
                &AWAY,
            ],
            rest: FOCUS_TIME,
            preferences: changed,
            ..full.clone()
        },
        Scene {
            name: "shortcuts",
            looks: BOTH,
            steps: &[&["key", "ctrl+question"], &AWAY],
            ..full.clone()
        },
        Scene { name: "large-text", looks: BOTH, preferences: large, ..full.clone() },
    ]
}

/// The settings that one chat has for itself.
fn chat_settings_scene(full: &Scene) -> Scene {
    let mut preferences = Preferences::default();
    preferences.chat_mut("Libera.Chat", "#rust").monospace = Some(true);
    Scene {
        name: "chat-settings",
        looks: &WIDER,
        steps: &[OPEN_CHAT_MENU[0], OPEN_CHAT_MENU[1], &["key", "s"]],
        preferences,
        rest: FOCUS_TIME,
        ..full.clone()
    }
}

/// The forms that export and delete a part of the history. `settings` has the settings window.
fn history_scenes(settings: &Scene) -> Vec<Scene> {
    let delete: &[_] = &[OPEN_SETTINGS, &["key", "alt+p"], &["key", "alt+h"], &AWAY];
    vec![
        Scene {
            name: "history-export",
            looks: &WIDER,
            steps: &[OPEN_SETTINGS, &["key", "alt+p"], &["key", "alt+x"], &AWAY],
            ..settings.clone()
        },
        Scene { name: "history-delete", looks: BOTH, steps: delete, ..settings.clone() },
        Scene {
            name: "history-question",
            looks: BOTH,
            steps: const {
                &[OPEN_SETTINGS, &["key", "alt+p"], &["key", "alt+h"], &["key", "alt+d"], &AWAY]
            },
            ..settings.clone()
        },
        Scene {
            name: "history-deleted",
            looks: ONE,
            steps: const {
                &[
                    OPEN_SETTINGS,
                    &["key", "alt+p"],
                    &["key", "alt+h"],
                    &["key", "alt+d"],
                    &["key", "alt+d"],
                    &AWAY,
                ]
            },
            ..settings.clone()
        },
    ]
}

/// The pages of the settings, and what the settings change in a chat.
fn settings_scenes(full: &Scene) -> Vec<Scene> {
    let mut preferences = Preferences::default();
    let keyword = |text: &str| Keyword { text: text.to_owned(), ..Keyword::default() };
    let libera = Some("Libera.Chat".to_owned());
    preferences.notifications.keywords = vec![
        keyword("silverblue"),
        Keyword { is_pattern: true, network: libera.clone(), ..keyword("bz#[0-9]+") },
        Keyword { network: libera, channel: Some("#fedora".to_owned()), ..keyword("mesa") },
    ];
    // The keys leave a frame around the name of the page for a moment.
    let settings = Scene { preferences, rest: FOCUS_TIME, ..full.clone() };
    let mut other = Preferences::default();
    other.messages.monospace = true;
    other.messages.few_colors = true;
    let mut scenes = history_scenes(&settings);
    scenes.extend([
        Scene {
            name: "settings",
            looks: &WIDER,
            steps: &[OPEN_SETTINGS, &AWAY],
            ..settings.clone()
        },
        Scene {
            name: "settings-advanced",
            looks: BOTH,
            steps: &[OPEN_SETTINGS, &["key", "alt+a"], &AWAY],
            ..settings.clone()
        },
        Scene {
            name: "settings-notifications",
            looks: &WIDER,
            steps: &[OPEN_SETTINGS, &["key", "alt+o"], &AWAY],
            ..settings.clone()
        },
        Scene {
            name: "settings-privacy",
            looks: BOTH,
            steps: &[OPEN_SETTINGS, &["key", "alt+p"], &AWAY],
            ..settings.clone()
        },
        Scene {
            name: "settings-ignored",
            looks: BOTH,
            steps: &[OPEN_SETTINGS, &["key", "alt+p"], &AWAY],
            ignored: ["spammer", "win_a_phone"].map(ignored).to_vec(),
            ..settings.clone()
        },
        Scene {
            name: "delete",
            looks: BOTH,
            steps: &[
                OPEN_SETTINGS,
                &["key", "alt+p"],
                &["key", "alt+d"],
                &["type", "Delete"],
                &AWAY,
            ],
            ..settings.clone()
        },
        Scene {
            name: "deleting",
            looks: ONE,
            steps: &[
                OPEN_SETTINGS,
                &["key", "alt+p"],
                &["key", "alt+d"],
                // The button works only with the word.
                &["key", "alt+d"],
                &["type", "delete"],
                &["key", "alt+d"],
            ],
            asks: vec![Request::DeleteEverything],
            ..settings.clone()
        },
        Scene {
            name: "settings-networks",
            looks: &WIDER,
            steps: &[OPEN_SETTINGS, &["key", "alt+w"], &AWAY],
            ..settings.clone()
        },
        Scene {
            name: "settings-search",
            looks: BOTH,
            steps: &[OPEN_SETTINGS, &["type", "when"], &AWAY],
            rest: Duration::from_secs(1),
            ..settings.clone()
        },
        Scene {
            name: "keyword",
            looks: BOTH,
            steps: &[
                OPEN_SETTINGS,
                &["key", "alt+o"],
                &["key", "alt+d"],
                &["type", "[0-9"],
                &["key", "Tab", "space"],
                &AWAY,
            ],
            ..settings.clone()
        },
        Scene { name: "code-font", looks: &LOOKS, preferences: other, ..full.clone() },
    ]);
    scenes
}

/// What the user can open, hide and choose while all is well.
fn chat_scenes(full: &Scene) -> Vec<Scene> {
    // The chat is already selected, and a click still opens its page.
    let narrow = Scene { name: "narrow-chat", looks: NARROW, steps: &OPEN_CHAT, ..full.clone() };
    vec![
        // A click opens the names of the people who came and left.
        Scene {
            name: "names",
            looks: ONE,
            steps: &[&["mousemove", "420", "268", "click", "1"], &AWAY],
            ..full.clone()
        },
        Scene {
            name: "topic",
            looks: BOTH,
            steps: &[&["mousemove", "500", "28", "click", "1"], &AWAY],
            ..full.clone()
        },
        Scene {
            name: "narrow-members",
            looks: NARROW,
            steps: const { &[OPEN_CHAT[0], &["key", "F9"]] },
            ..full.clone()
        },
        Scene { name: "members", looks: BOTH, steps: &[&["key", "F9"], &AWAY], ..full.clone() },
        // The arrow beside a network and the heading of a role hide what is below them.
        Scene {
            name: "folded",
            looks: BOTH,
            steps: &[
                &["key", "F9"],
                &["mousemove", "195", "119", "click", "1"],
                &["mousemove", "880", "75", "click", "1"],
                &AWAY,
            ],
            ..full.clone()
        },
        Scene { name: "notes", looks: BOTH, lines: notes(), ..full.clone() },
        Scene { name: "menu", looks: BOTH, steps: &[&["key", "F10"]], ..full.clone() },
        Scene { name: "jump", looks: BOTH, steps: &[&["key", "ctrl+k"]], ..full.clone() },
        Scene {
            name: "jump-found",
            looks: ONE,
            steps: &[&["key", "ctrl+k"], &["type", "de"]],
            ..full.clone()
        },
        Scene {
            name: "jump-narrow",
            looks: NARROW,
            steps: &[&["key", "ctrl+k"], &["type", "python"]],
            ..full.clone()
        },
        // The text stays with its channel, which gets a sign, and the next channel has an empty field.
        Scene {
            name: "draft",
            looks: BOTH,
            steps: &[&["type", "a private word"], &["key", "alt+Down"], &AWAY],
            ..full.clone()
        },
        Scene {
            name: "draft-back",
            looks: ONE,
            steps: &[&["type", "a private word"], &["key", "alt+Down"], &["key", "alt+Up"], &AWAY],
            ..full.clone()
        },
        // The rest of a long chat waits below, and the button says how much there is.
        Scene { name: "news", lines: long_talk(60, None), looks: BOTH, ..full.clone() },
        Scene { name: "news-mention", lines: long_talk(60, Some(50)), looks: ONE, ..full.clone() },
        Scene {
            name: "news-end",
            lines: long_talk(60, Some(50)),
            looks: ONE,
            steps: &[&["key", "End"]],
            ..full.clone()
        },
        Scene { name: "twelve-hours", has_24_hours: false, looks: ONE, ..full.clone() },
        Scene { name: "twelve-hours-narrow", has_24_hours: false, ..narrow.clone() },
        narrow,
    ]
}

/// Two pinned chats, two quiet ones, and three detached channels.
fn arranged() -> Vec<Network> {
    let mut networks = networks(State::Online);
    let quiet = Some(Mute { until: None, has_mentions: false });
    let detached = |name: &str| Chat { section: Section::Detached, ..chat(name, "", 0, 0) };
    for chat in networks.iter_mut().flat_map(|network| &mut network.chats) {
        match chat.name.as_str() {
            "#fedora" => chat.section = Section::Pinned { place: 0 },
            "#debian" => chat.section = Section::Pinned { place: 1 },
            "#gtk" => (chat.mute, chat.unread) = (quiet, 40),
            "#rust" => chat.mute = quiet,
            _ => {}
        }
    }
    networks[0].chats.extend(["#fedora-devel", "#python"].map(detached));
    networks[1].chats.extend([chat("#qemu", "", 2, 0), detached("#tor")]);
    networks
}

/// The list as the user has arranged it.
fn list_scenes(full: &Scene) -> Vec<Scene> {
    let full = Scene { networks: arranged(), ..full.clone() };
    let arrange = |chat: &str, section| {
        let (network, chat) = ("Libera.Chat".to_owned(), chat.to_owned());
        Request::Arrange { network, chat, section }
    };
    vec![
        Scene { name: "arranged", looks: BOTH, ..full.clone() },
        Scene {
            name: "detached",
            looks: BOTH,
            steps: &[&["mousemove", "100", "347", "click", "1"], &AWAY],
            ..full.clone()
        },
        // The menu in the header is the same as the one of the row.
        Scene { name: "header-menu", looks: BOTH, steps: &[HEADER_MENU], ..full.clone() },
        Scene {
            name: "header-menu-mute",
            looks: BOTH,
            steps: &[HEADER_MENU, &["key", "u"]],
            ..full.clone()
        },
        // A line shows where the chat lands, and the drop moves it there.
        Scene { name: "drag", looks: BOTH, steps: const { &[DRAG] }, ..full.clone() },
        Scene {
            name: "drag-pinned",
            looks: ONE,
            steps: const { &[DRAG, &["mousemove", "120", "98", "sleep", "1", "mouseup", "1"], &AWAY] },
            asks: vec![arrange("beth", Section::Pinned { place: 0 })],
            ..full.clone()
        },
        // The edge of the list follows the mouse.
        Scene {
            name: "wide",
            looks: ONE,
            steps: const {
                &[
                    &["mousemove", "222", "400", "mousedown", "1", "sleep", "0.3"],
                    &["mousemove", "260", "400", "sleep", "0.3", "mousemove", "304", "400"],
                    &["mouseup", "1"],
                    &AWAY,
                ]
            },
            ..full.clone()
        },
        Scene {
            name: "detach",
            looks: ONE,
            steps: &[&["mousemove", "100", "233", "click", "3"], &["key", "d"], &AWAY],
            asks: vec![arrange("#gtk", Section::Detached)],
            ..full
        },
    ]
}

/// The message field, and the list that completes a word in it.
fn writing_scenes(full: &Scene) -> Vec<Scene> {
    let mut with_role = members();
    with_role
        .iter_mut()
        .filter(|member| member.nick == "ada")
        .for_each(|ada| "@".clone_into(&mut ada.sign));
    let mut adam_away = members();
    adam_away[0].is_away = true;
    vec![
        // `Tab` shows everyone in the channel. The first name is marked, and people who are away are gray. The names that appear without it look the
        // same, but they depend on the clock of the computer.
        Scene { name: "complete", looks: &LOOKS, steps: &TAB, members: adam_away, ..full.clone() },
        // The list is above the word, also at the end of a line, and has the channels of the network.
        Scene {
            name: "complete-channel",
            looks: ONE,
            steps: &[
                &["type", "I think that is a better question for the people in #"],
                &["key", "Tab", "Down"],
            ],
            ..full.clone()
        },
        // A person with a role sees all commands, and the rest of the list follows below.
        Scene {
            name: "commands",
            looks: &LOOKS,
            steps: &SLASH,
            members: with_role,
            ..full.clone()
        },
        // A likely mistake gets the right command.
        Scene {
            name: "commands-mistake",
            looks: ONE,
            steps: &[&["type", "/jion"]],
            ..full.clone()
        },
        Scene {
            name: "typing",
            looks: &LOOKS,
            steps: &OPEN_CHAT,
            writers: &["adam", "beth"],
            ..full.clone()
        },
        // More names would not fit.
        Scene {
            name: "typing-several",
            looks: ONE,
            writers: &["adam", "beth", "carl", "dana"],
            ..full.clone()
        },
        // The number is at the end of the line that always has its space.
        Scene {
            name: "length",
            looks: &LOOKS,
            steps: &[
                OPEN_CHAT[0],
                &["type", "--delay", "2", TWO_MESSAGES],
                // On a busy computer, the last letters can take longer than a still picture.
                &["key", "End"],
            ],
            writers: &["adam", "beth"],
            ..full.clone()
        },
        Scene {
            name: "long-link",
            looks: &[LIGHT, DARK, PHONE],
            steps: &[OPEN_CHAT[0], &["type", "--delay", "2", LONG_LINK], &["key", "Return"]],
            rest: FOCUS_TIME,
            ..full.clone()
        },
        // The last word is still selected after the key for its style.
        Scene { name: "styles", looks: &LOOKS, steps: STYLES, ..full.clone() },
        // The names are those of GTK. The best one is marked.
        Scene {
            name: "emoji",
            looks: &LOOKS,
            steps: &[OPEN_CHAT[0], &["type", "that was quick :smile"]],
            ..full.clone()
        },
        // The answer to `/whois` is in the chat of the question.
        Scene { name: "whois", looks: BOTH, lines: whois(), ..full.clone() },
    ]
}

/// What the user does with messages.
fn message_scenes(full: &Scene) -> Vec<Scene> {
    let menu =
        Scene { name: "message-menu", looks: BOTH, steps: &OPEN_MESSAGE_MENU, ..full.clone() };
    vec![
        // The pointer is on the link.
        Scene {
            name: "message-link",
            looks: ONE,
            steps: const { &[&["mousemove", "760", "244", "click", "3"], OPEN_MESSAGE_MENU[1]] },
            ..full.clone()
        },
        Scene {
            name: "message-delete",
            looks: BOTH,
            steps: const { &[OPEN_MESSAGE_MENU[0], OPEN_MESSAGE_MENU[1], &["key", "d"]] },
            ..full.clone()
        },
        // The pointer goes from one message to another one, and the row of people between them is not selected.
        Scene {
            name: "message-selection",
            looks: LOOKS.first_chunk::<4>().unwrap(),
            steps: &[
                &["mousemove", "500", "216", "mousedown", "1"],
                &["mousemove", "560", "225"],
                &["mousemove", "450", "376"],
                &["mouseup", "1"],
                &AWAY,
            ],
            ..full.clone()
        },
        Scene {
            name: "message-menu-narrow",
            looks: NARROW,
            steps: const {
                &[
                    OPEN_CHAT[0],
                    &["mousemove", "150", "385", "click", "3"],
                    &["mousemove", "20", "640"],
                    &AWAY,
                ]
            },
            ..full.clone()
        },
        // One of the messages is for the user.
        Scene {
            name: "message-keys",
            looks: BOTH,
            steps: &[&["key", "ctrl+Up"], &["key", "Up"], &["key", "--repeat", "2", "shift+Up"]],
            ..full.clone()
        },
        Scene {
            name: "message-keys-narrow",
            looks: NARROW,
            steps: const { &[OPEN_CHAT[0], &["key", "ctrl+Up"], &["key", "Up"]] },
            ..full.clone()
        },
        Scene {
            name: "message-keys-menu",
            looks: ONE,
            steps: &[&["key", "ctrl+Up"], &["key", "Up"], &["key", "shift+F10"]],
            ..full.clone()
        },
        // The first Escape ends the selection, and the card stays open.
        Scene {
            name: "message-keys-peek",
            looks: ONE,
            steps: const { &[PEEK[0], &["key", "ctrl+Up"], &["key", "Escape"], &["type", "ok"]] },
            ..full.clone()
        },
        menu,
    ]
}

/// The card with a chat that stays unread. Only what the user writes or marks counts as read.
fn peek_scenes(full: &Scene) -> Vec<Scene> {
    let seen = |chat: &str, line| {
        let (network, chat) = ("Libera.Chat".to_owned(), chat.to_owned());
        Request::Seen { network, chat, line }
    };
    let peek = Scene { name: "peek", steps: PEEK, ..full.clone() };
    vec![
        Scene { name: "chat-menu", looks: BOTH, steps: &OPEN_CHAT_MENU, ..full.clone() },
        // The keyboard alone opens the card, moves it to the next unread chat, and marks that as read.
        Scene {
            name: "peek-moved",
            looks: ONE,
            steps: &[
                &["key", "ctrl+k"],
                &["type", "rust"],
                &["key", "alt+Return"],
                &["key", "alt+Down"],
                &AWAY,
            ],
            ..full.clone()
        },
        Scene {
            name: "peek-read",
            looks: ONE,
            steps: const { &[OPEN_CHAT_MENU[0], OPEN_CHAT_MENU[1], &["key", "p"], &["key", "alt+m"]] },
            asks: vec![seen("#rust", 137)],
            ..full.clone()
        },
        Scene {
            name: "peek-sent",
            looks: BOTH,
            steps: const { &[PEEK[0], &["type", "not yet, but soon"], &["key", "Return"], &AWAY] },
            asks: vec![
                Request::Say {
                    network: "Libera.Chat".to_owned(),
                    chat: "#rust".to_owned(),
                    text: "not yet, but soon".to_owned(),
                    is_plain: false,
                },
                seen("#rust", 138),
            ],
            ..full.clone()
        },
        Scene {
            name: "peek-closed",
            looks: ONE,
            steps: const { &[PEEK[0], &["type", "a word"], &["key", "Escape"], &AWAY] },
            ..full.clone()
        },
        Scene {
            name: "peek-outside",
            looks: ONE,
            steps: const { &[PEEK[0], &["mousemove", "900", "400", "click", "1"], &AWAY] },
            ..full.clone()
        },
        peek,
    ]
}

/// The search in one chat and in all chats.
fn search_scenes(full: &Scene) -> Vec<Scene> {
    let found = Scene { hits: hits(), ..full.clone() };
    let talk = long_talk(700, None);
    let hit = Hit {
        network: "Libera.Chat".to_owned(),
        chat: "#gtk".to_owned(),
        line: talk[300].clone(),
        before: None,
        after: None,
    };
    vec![
        Scene { name: "search", looks: &LOOKS, steps: &[OPEN_SEARCH], ..full.clone() },
        Scene {
            name: "search-names",
            looks: BOTH,
            steps: &[OPEN_SEARCH, &["type", "from:"]],
            ..full.clone()
        },
        Scene {
            name: "search-found",
            looks: &LOOKS,
            steps: &[
                OPEN_SEARCH,
                &["type", "mesa"],
                &["key", "Tab", "Right", "space"],
                &["key", "shift+Tab"],
            ],
            ..found.clone()
        },
        Scene {
            name: "search-focus",
            looks: BOTH,
            steps: &[OPEN_SEARCH, &["type", "mesa"], &["key", "Down"]],
            ..found
        },
        // What stands in the place of a content that is on its way.
        Scene {
            name: "loading",
            looks: &LOOKS,
            missing: Some(Missing::Everything),
            ..full.clone()
        },
        Scene {
            name: "loading-messages",
            looks: BOTH,
            missing: Some(Missing::Messages),
            ..full.clone()
        },
        Scene {
            name: "loading-search",
            looks: BOTH,
            missing: Some(Missing::Hits),
            steps: &[OPEN_SEARCH, &["type", "mesa"]],
            ..full.clone()
        },
        Scene {
            name: "loading-mentions",
            looks: ONE,
            missing: Some(Missing::Hits),
            steps: &[&["mousemove", "110", "75", "click", "1"], &AWAY],
            ..full.clone()
        },
        Scene {
            name: "search-nothing",
            looks: BOTH,
            steps: &[OPEN_SEARCH, &["type", "mesa"]],
            ..full.clone()
        },
        Scene {
            name: "search-date",
            looks: ONE,
            steps: &[OPEN_SEARCH, &["type", "before:24.12.2026 mesa"]],
            ..full.clone()
        },
        // A hit opens its chat at this message, and the button leads back to the newest ones.
        Scene {
            name: "search-opened",
            looks: BOTH,
            lines: talk,
            hits: vec![hit],
            steps: &[OPEN_SEARCH, &["type", "kernel"], &["key", "Down"], &["key", "Return"]],
            rest: ATTENTION,
            ..full.clone()
        },
        // Escape leaves the search, and the text of the message is still there.
        Scene {
            name: "search-closed",
            looks: ONE,
            steps: &[&["type", "a word"], OPEN_SEARCH, &["type", "mesa"], &["key", "Escape"]],
            ..full.clone()
        },
    ]
}

/// The forms for the networks.
fn form_scenes(full: &Scene) -> Vec<Scene> {
    let form = Scene {
        name: "form",
        networks: Vec::new(),
        looks: BOTH,
        has_own_size: true,
        steps: &TYPE_NICK,
        ..full.clone()
    };
    let name = "irc.example.org".to_owned();
    let example = NetworkSettings { host: name.clone(), name, channels: Vec::new(), ..settings() };
    let password = Some(Password("secret".to_owned()));
    vec![
        Scene { name: "form-narrow", looks: NARROW, has_own_size: false, ..form.clone() },
        Scene { name: "form-full", steps: FILL_FORM, ..form.clone() },
        Scene {
            name: "form-refused",
            steps: &SEND_FORM,
            asks: vec![Request::AddNetwork { settings: example, password }],
            problem: Some("The settings were not saved: No space left on device"),
            looks: ONE,
            ..form.clone()
        },
        // Enter does nothing while something is wrong.
        Scene {
            name: "form-wrong",
            steps: &[&["key", "Tab"], &["type", "Jos"], &["key", "eacute"], &["key", "Return"]],
            ..form.clone()
        },
        form,
        // Both networks of the list are there already, so the form asks for another server.
        Scene { name: "add", looks: BOTH, steps: &ADD_NETWORK, ..full.clone() },
        Scene {
            name: "add-twice",
            looks: BOTH,
            steps: &[ADD_NETWORK[0], &["key", "space"], &["key", "Home"], &["key", "Return"]],
            ..full.clone()
        },
    ]
}

/// The menu of a network, and the question before a removal.
fn network_scenes(full: &Scene) -> Vec<Scene> {
    let network = || "Libera.Chat".to_owned();
    let asks_settings = || Request::Settings { network: network() };
    let menu = Scene { name: "network-menu", looks: BOTH, steps: OPEN_MENU, ..full.clone() };
    let remove =
        Scene { name: "remove", steps: CLICK_REMOVE, asks: vec![asks_settings()], ..menu.clone() };
    let removal = Request::RemoveNetwork { network: network(), deletes_history: true };
    // The next chat opens, and its new messages are visible.
    let opened = Request::Seen { network: "OFTC".to_owned(), chat: "#debian".to_owned(), line: 17 };
    vec![
        // The page of a network has the same menu, and the keyboard alone reaches both.
        Scene { name: "network-page", steps: &PAUSE_WITH_KEYS[..2], ..menu.clone() },
        Scene { name: "network-pause", looks: ONE, steps: &PAUSE_WITH_KEYS[..6], ..menu.clone() },
        Scene {
            name: "network-paused",
            looks: ONE,
            steps: &PAUSE_WITH_KEYS,
            asks: vec![Request::Disconnect { network: network(), until: None }],
            ..menu.clone()
        },
        Scene { name: "remove-narrow", looks: NARROW, ..remove.clone() },
        // The window becomes small when the question has faded out, and not before.
        Scene {
            name: "removed-last",
            networks: networks(State::Online)[..1].to_vec(),
            looks: ONE,
            has_own_size: true,
            has_animations: true,
            steps: const {
                &[
                    OPEN_REMOVE[0],
                    OPEN_REMOVE[1],
                    &["key", "alt+r"],
                    // The form starts at the nick.
                    &["key", "ctrl+a"],
                    TYPE_NICK[1],
                    TYPE_NICK[2],
                ]
            },
            asks: vec![
                asks_settings(),
                Request::RemoveNetwork { network: network(), deletes_history: false },
            ],
            ..remove.clone()
        },
        Scene {
            name: "removed",
            looks: ONE,
            steps: const {
                &[OPEN_REMOVE[0], OPEN_REMOVE[1], &["key", "alt+d"], &["key", "alt+r"], &AWAY]
            },
            asks: vec![asks_settings(), removal, opened],
            ..remove.clone()
        },
        remove,
        menu,
    ]
}

/// The form with the settings of a network.
fn edit_scenes(full: &Scene) -> Vec<Scene> {
    let network = || "Libera.Chat".to_owned();
    let asks = |settings: Option<NetworkSettings>| {
        let change = |settings| {
            let network = network();
            Request::ChangeNetwork { network, settings, password: None }
        };
        let first = Request::Settings { network: network() };
        [first].into_iter().chain(settings.map(change)).collect()
    };
    let edit =
        Scene { name: "edit", looks: BOTH, steps: OPEN_EDIT, asks: asks(None), ..full.clone() };
    vec![
        Scene { name: "edit-narrow", looks: NARROW, ..edit.clone() },
        Scene {
            name: "edit-wrong",
            steps: const {
                &[
                    OPEN_EDIT[0],
                    OPEN_EDIT[1],
                    &["key", "ctrl+a"],
                    &["type", "OFTC"],
                    &["key", "Tab", "Tab", "Tab", "ctrl+a"],
                    &["type", "9ada"],
                    &["key", "Return"],
                ]
            },
            ..edit.clone()
        },
        // The network is online, so another server waits for a new connection.
        Scene {
            name: "edit-server",
            steps: const {
                &[
                    OPEN_EDIT[0],
                    OPEN_EDIT[1],
                    &["key", "Tab", "ctrl+a"],
                    &["type", "irc.eu.libera.chat"],
                    &["key", "Return"],
                    &AWAY,
                ]
            },
            asks: asks(Some(NetworkSettings {
                host: "irc.eu.libera.chat".to_owned(),
                ..settings()
            })),
            ..edit.clone()
        },
        // The open chat stays when its network gets another name.
        Scene {
            name: "edit-name",
            looks: ONE,
            steps: const {
                &[
                    OPEN_EDIT[0],
                    OPEN_EDIT[1],
                    &["key", "ctrl+a"],
                    &["type", "Work"],
                    &["key", "Return"],
                    &AWAY,
                ]
            },
            asks: asks(Some(NetworkSettings { name: "Work".to_owned(), ..settings() })),
            ..edit.clone()
        },
        Scene {
            name: "edit-refused",
            looks: ONE,
            steps: const { &[OPEN_EDIT[0], OPEN_EDIT[1], &["key", "Return"]] },
            asks: asks(Some(settings())),
            problem: Some("The settings were not saved: No space left on device"),
            ..edit.clone()
        },
        edit,
    ]
}

/// systemd gave up after several crashes, and only the button starts the background part again.
fn stopped_scenes(full: &Scene) -> Vec<Scene> {
    vec![
        Scene { name: "stopped", steps: &[&CRASH], looks: BOTH, ..full.clone() },
        Scene {
            name: "stopped-narrow",
            steps: &[OPEN_CHAT[0], &CRASH],
            looks: NARROW,
            ..full.clone()
        },
        Scene {
            name: "stopped-restart",
            steps: &[&CRASH, &["mousemove", "935", "71", "click", "1"], &AWAY],
            looks: ONE,
            ..full.clone()
        },
    ]
}

/// What the window says when something is missing or wrong.
fn problem_scenes(full: &Scene) -> Vec<Scene> {
    vec![
        Scene {
            name: "outdated",
            version: VERSION + 1,
            looks: BOTH,
            has_own_size: true,
            ..full.clone()
        },
        Scene { name: "replaced", is_replaced: true, looks: ONE, ..full.clone() },
        Scene { name: "report", report: Some(REPORT), looks: BOTH, ..full.clone() },
        Scene { name: "report-narrow", report: Some(REPORT), looks: NARROW, ..full.clone() },
        Scene {
            name: "empty",
            lines: Vec::new(),
            members: members()[4..5].to_vec(),
            looks: BOTH,
            ..full.clone()
        },
        Scene { name: "unsent", lines: unsent(), looks: BOTH, steps: &[&TO_END], ..full.clone() },
        Scene {
            name: "narrow-unsent",
            lines: unsent(),
            looks: NARROW,
            steps: &[OPEN_CHAT[0], &TO_END],
            ..full.clone()
        },
        Scene {
            name: "colors",
            lines: styled(),
            looks: LOOKS.first_chunk::<4>().unwrap(),
            steps: &[&TO_END, &AWAY],
            ..full.clone()
        },
        Scene {
            name: "disguised-link",
            lines: styled(),
            looks: BOTH,
            steps: &[&TO_END, &["mousemove", "470", "607", "click", "1"], &AWAY],
            ..full.clone()
        },
        Scene {
            name: "question",
            steps: &LONG_TEXT,
            looks: BOTH,
            rest: FOCUS_TIME,
            ..full.clone()
        },
    ]
}

/// The ways out: the question at the first closing, and the menu for all networks at once.
fn closing_scenes(full: &Scene) -> Vec<Scene> {
    let mut offline = networks(State::Offline);
    offline[1].state = State::Offline;
    let question = Scene {
        name: "closing",
        looks: BOTH,
        steps: &[&["key", "ctrl+w"]],
        rest: FOCUS_TIME,
        ..full.clone()
    };
    vec![
        // The same shortcut above the question does not open another one.
        Scene {
            name: "closing-narrow",
            looks: NARROW,
            steps: &[&["key", "ctrl+w"], &["key", "ctrl+w"]],
            ..question.clone()
        },
        question,
        Scene {
            name: "offline-menu",
            looks: ONE,
            networks: offline.clone(),
            steps: &[&["key", "F10"]],
            ..full.clone()
        },
        // The entry has another letter in each state, and the letters after it go to the message field.
        Scene {
            name: "offline-ask",
            looks: ONE,
            steps: &[&["key", "F10"], &["key", "o"], &["type", "hi"]],
            asks: vec![Request::GoOffline],
            ..full.clone()
        },
        Scene {
            name: "online-ask",
            looks: ONE,
            networks: offline,
            steps: &[&["key", "F10"], &["key", "o"], &["type", "hi"]],
            asks: vec![Request::GoOnline],
            ..full.clone()
        },
    ]
}

/// Lines that Halfop writes itself: a time without the user, and a file that somebody offers.
fn notes() -> Vec<Line> {
    let mut lines = lines();
    let since = START + 10 * MINUTE;
    let kinds = [
        (since, "kevin", Kind::File, "minutes of the meeting.pdf"),
        (since + 95 * MINUTE, "ada", Kind::Absence { since, is_one: true }, ""),
        (since + 96 * MINUTE, "beth", Kind::Message, "welcome back"),
        (
            since + 300 * MINUTE,
            "ada",
            Kind::Absence { since: since + 97 * MINUTE, is_one: false },
            "",
        ),
    ];
    lines.extend((18..).zip(kinds).map(|(id, (time, nick, kind, text))| Line {
        id,
        time,
        nick: nick.to_owned(),
        kind,
        text: text.to_owned(),
        is_own: nick == "ada",
        is_mention: false,
        delivery: Delivery::Sent,
        note: None,
    }));
    lines
}

/// What the window says about a network that is not online, or not in its channels.
fn connection_scenes(full: &Scene) -> Vec<Scene> {
    let waiting =
        State::Waiting { until: START / 1000, reason: "The server does not answer".to_owned() };
    let refused = State::Refused { reason: "Invalid password".to_owned(), cause: Cause::Login };
    let reason = "You cannot have the nick ada: Nickname is already in use".to_owned();
    let nick = State::Refused { reason, cause: Cause::Nick };
    let ban = State::Refused { reason: "You are banned".to_owned(), cause: Cause::Ban };
    let mut paused = networks(State::Offline);
    paused[0].offline_until = Some(START / 1000 + 60 * 60);
    let offline = Scene { members: Vec::new(), looks: BOTH, ..full.clone() };
    let mut unconfirmed = networks(State::Online);
    unconfirmed[0].misses_login = true;
    vec![
        // The line at the top has its button at the right end.
        Scene {
            name: "login",
            networks: networks(refused.clone()),
            steps: &[&["mousemove", "935", "71", "click", "1"], &AWAY],
            ..offline.clone()
        },
        Scene { name: "refused", networks: networks(refused), looks: ONE, ..offline.clone() },
        Scene {
            name: "unconfirmed",
            networks: unconfirmed.clone(),
            steps: &[&["mousemove", "935", "71", "click", "1"], &AWAY],
            asks: vec![Request::JoinAnyway { network: "Libera.Chat".to_owned() }],
            ..offline.clone()
        },
        Scene {
            name: "narrow-unconfirmed",
            networks: unconfirmed,
            looks: NARROW,
            lines: few_lines(),
            steps: &OPEN_CHAT,
            ..offline.clone()
        },
        // The button leads to the nick in the form of the network.
        Scene {
            name: "refused-nick",
            networks: networks(nick),
            steps: &[&["mousemove", "935", "71", "click", "1"], &AWAY],
            asks: vec![Request::Settings { network: "Libera.Chat".to_owned() }],
            ..offline.clone()
        },
        Scene {
            name: "banned",
            networks: networks(ban.clone()),
            looks: ONE,
            steps: &[&["mousemove", "935", "71", "click", "1"], &AWAY],
            asks: vec![Request::Connect { network: "Libera.Chat".to_owned() }],
            ..offline.clone()
        },
        Scene {
            name: "banned-narrow",
            networks: networks(ban),
            looks: NARROW,
            lines: few_lines(),
            steps: &OPEN_CHAT,
            ..offline.clone()
        },
        Scene { name: "paused", networks: paused, looks: ONE, ..offline.clone() },
        Scene { name: "waiting", networks: networks(waiting), ..offline },
    ]
}

/// What the window says about a wrong settings file, until the user repairs it.
fn mistake_scenes(full: &Scene) -> Vec<Scene> {
    let mistake = Mistake {
        path: "/home/ada/.config/halfop/settings.toml".to_owned(),
        line: Some(12),
        text: "invalid boolean, expected `true` or `false`".to_owned(),
    };
    let wrong = Scene { name: "mistake", mistake: Some(mistake), looks: BOTH, ..full.clone() };
    // Without networks, the page has only one button.
    let first =
        Scene { name: "mistake-first", networks: Vec::new(), has_own_size: true, ..wrong.clone() };
    let show = const { &[&["mousemove", "935", "71", "click", "1"] as &[&str], &AWAY, &REPAIR] };
    vec![
        Scene { name: "mistake-narrow", looks: NARROW, steps: &OPEN_CHAT, ..wrong.clone() },
        Scene { name: "mistake-shown", steps: &show[..2], ..wrong.clone() },
        Scene { name: "mistake-repaired", looks: ONE, steps: show, ..wrong.clone() },
        Scene {
            name: "mistake-first-shown",
            looks: NARROW,
            has_own_size: false,
            steps: &[&["key", "Tab"], &["key", "Return"]],
            ..first.clone()
        },
        Scene {
            name: "mistake-first-repaired",
            looks: ONE,
            steps: const { &[&REPAIR, TYPE_NICK[0], TYPE_NICK[1], TYPE_NICK[2]] },
            ..first.clone()
        },
        // The window becomes large when the dialog has faded out, and not before.
        Scene {
            name: "mistake-first-networks",
            looks: ONE,
            has_animations: true,
            steps: const { &[&["key", "Tab"], &["key", "Return"], &REPAIR, &AWAY] },
            repaired: networks(State::Online),
            ..first.clone()
        },
        // The repair changes the page, but the user has not read the report yet.
        Scene {
            name: "mistake-first-report",
            looks: ONE,
            has_animations: true,
            report: Some(REPORT),
            steps: const { &[&REPAIR] },
            repaired: networks(State::Online),
            ..first.clone()
        },
        first,
        wrong,
    ]
}

/// What a click on a notification opens.
fn open_scenes(full: &Scene) -> Vec<Scene> {
    let open = Scene {
        name: "open",
        lines: long_talk(60, None),
        arguments: &["--open", "Libera.Chat", "#gtk", "25"],
        looks: ONE,
        rest: ATTENTION,
        ..full.clone()
    };
    vec![
        // The narrow window shows the chat, and not the list.
        Scene { name: "open-narrow", looks: NARROW, ..open.clone() },
        // The window loads only the part of the chat with the message.
        Scene {
            name: "open-old",
            lines: long_talk(700, None),
            arguments: &["--open", "Libera.Chat", "#gtk", "25"],
            ..open.clone()
        },
        Scene {
            name: "open-unknown",
            arguments: &["--open", "OFTC", "#gtk", "25"],
            looks: ONE,
            ..full.clone()
        },
        // The second program only passes its arguments on, first for a message and then for the page of a network.
        Scene {
            name: "open-running",
            arguments: &[],
            steps: &[&["--open", "Libera.Chat", "#gtk", "25"]],
            ..open.clone()
        },
        Scene {
            name: "open-page",
            arguments: &[],
            steps: &[&["--open", "Libera.Chat", "#gtk", "25"], &["--open", "OFTC", ""]],
            ..open.clone()
        },
        open,
    ]
}

/// How a list of channels stands.
#[derive(Clone, Copy, Debug)]
enum Listing {
    Complete,
    /// The server gives no list, and there is no earlier one.
    Refused,
    /// The server gives no list, and an earlier one is visible.
    Kept,
    /// The list waits for the user, because the connection is metered.
    Metered,
    /// The server has sent a part of its first list.
    Loading,
}

fn list(network: &str, listing: Listing) -> Vec<Notice> {
    let channel = |(name, members, topic): (&str, u32, &str)| ListedChannel {
        name: name.to_owned(),
        members,
        topic: topic.to_owned(),
    };
    let channels = [
        (
            "#libera",
            1_702,
            "Welcome to Libera Chat! | Network help and services | Be kind to each other",
        ),
        (
            "#linux",
            2_412,
            "Linux help and talk, for all distributions. Say what you tried, and wait for an answer. \
          Long texts belong on a paste site | Rules: https://linux.chat/conduct | This channel has a public log",
        ),
        ("#python", 1_201, "Ask about Python | No homework | https://docs.python.org"),
        (
            "#fedora",
            412,
            "Fedora 45 is out | Read https://docs.fedoraproject.org before you ask | Be kind",
        ),
        ("#fedora-devel", 215, "The development of Fedora"),
        ("#gtk", 180, "The GTK toolkit | https://gtk.org"),
        ("#a-channel-with-a-very-long-name-that-does-not-fit-beside-its-number", 96, "A long name"),
        ("#silent", 40, ""),
    ];
    let state = |time, is_loading, problem: Option<&str>| Notice::ListState {
        network: network.to_owned(),
        time,
        is_loading,
        is_metered: matches!(listing, Listing::Metered),
        problem: problem.map(str::to_owned),
    };
    let part = Notice::Channels {
        network: network.to_owned(),
        is_first: true,
        channels: channels.map(channel).to_vec(),
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = i64::try_from(now.as_secs()).unwrap();
    let earlier = Some(now - 2 * 60 * 60 - 60);
    let text = "This command could not be completed because it has been used recently";
    match listing {
        Listing::Complete => vec![part, state(earlier, false, None)],
        Listing::Refused => vec![state(None, false, Some(text))],
        Listing::Kept => vec![part, state(earlier, false, Some(text))],
        Listing::Metered => vec![state(None, false, None)],
        Listing::Loading => vec![state(None, true, None)],
    }
}

/// The list with all channels of a network.
fn channel_scenes(full: &Scene) -> Vec<Scene> {
    const OPEN: &[&str] = &["type", "/list "];
    const ENTER: &[&str] = &["key", "Return"];
    // A space ends the suggestions, so Enter sends the command.
    let network = "Libera.Chat".to_owned();
    let command = Request::Say {
        network: network.clone(),
        chat: "#fedora".to_owned(),
        text: "/list ".to_owned(),
        is_plain: false,
    };
    let list = Scene {
        name: "channels",
        looks: LOOKS.first_chunk::<5>().unwrap(),
        steps: const { &[OPEN, ENTER, &AWAY] },
        asks: vec![command, Request::Channels { network, is_new: false }],
        rest: FOCUS_TIME,
        ..full.clone()
    };
    vec![
        Scene {
            name: "channels-search",
            looks: BOTH,
            steps: const { &[OPEN, ENTER, &["type", "fedora >300"], &AWAY] },
            ..list.clone()
        },
        Scene {
            name: "channels-unknown",
            looks: ONE,
            steps: const { &[OPEN, ENTER, &["type", "halfop"], &AWAY] },
            ..list.clone()
        },
        Scene { name: "channels-refused", looks: BOTH, listing: Listing::Refused, ..list.clone() },
        Scene { name: "channels-kept", looks: BOTH, listing: Listing::Kept, ..list.clone() },
        Scene { name: "channels-metered", looks: BOTH, listing: Listing::Metered, ..list.clone() },
        Scene { name: "loading-channels", looks: BOTH, listing: Listing::Loading, ..list.clone() },
        Scene {
            name: "channels-narrow",
            looks: NARROW,
            steps: const { &[OPEN_CHAT[0], OPEN, ENTER, &AWAY] },
            ..list.clone()
        },
        list,
    ]
}

/// A list of channels in the field that goes to a chat, and what the window says at its end.
fn arrival_scenes(full: &Scene) -> Vec<Scene> {
    const JUMP: &[&str] = &["key", "ctrl+k"];
    const LIST: &[&str] = &["type", "#python #qt #secret #fedora-ops"];
    let channels = ["#python", "#qt", "#secret", "#fedora-ops"].map(str::to_owned).to_vec();
    let arrival = Scene {
        name: "arrival",
        looks: BOTH,
        steps: const { &[JUMP, LIST, &["key", "Return"], &AWAY] },
        asks: vec![Request::JoinAll { network: "Libera.Chat".to_owned(), channels }],
        rest: FOCUS_TIME,
        ..full.clone()
    };
    vec![
        Scene { name: "jump-list", looks: ONE, steps: const { &[JUMP, LIST] }, ..full.clone() },
        Scene { name: "arrival-narrow", looks: NARROW, ..arrival.clone() },
        arrival,
    ]
}

/// Two channels of a list refuse the user.
fn arrive(network: String) -> Notice {
    let refusals = [
        ("#secret", "It needs a password"),
        ("#fedora-ops", "Cannot join channel (+i) - you must be invited"),
    ];
    let refusals = refusals.map(|(channel, reason)| Refusal {
        channel: channel.to_owned(),
        reason: reason.to_owned(),
    });
    Notice::Joined { network, count: 2, refusals: refusals.to_vec() }
}

/// What a channel shows while the user is not in it.
fn outside_scenes(full: &Scene) -> Vec<Scene> {
    const ENTER: &[&str] = &["mousemove", "935", "71", "click", "1"];
    let networks = |outside| {
        let mut networks = networks(State::Online);
        let chat = &mut networks[0].chats[1];
        (chat.is_joined, chat.outside) = (false, Some(outside));
        networks
    };
    let reason = "Cannot join channel (+i) - you must be invited".to_owned();
    let refused = networks(Outside::Refused { reason });
    let full = &Scene { members: Vec::new(), ..full.clone() };
    let mut lines = full.lines.clone();
    if let Some(line) = lines.last_mut() {
        *line = Line {
            nick: "dana".to_owned(),
            kind: Kind::Kick { who: "ada".to_owned() },
            text: "please take this to #fedora-social".to_owned(),
            ..line.clone()
        };
    }
    let left = networks(Outside::Left);
    vec![
        Scene { name: "outside", networks: left, looks: BOTH, lines, ..full.clone() },
        Scene { name: "outside-refused", networks: refused.clone(), looks: ONE, ..full.clone() },
        Scene {
            name: "outside-narrow",
            networks: refused,
            looks: NARROW,
            lines: few_lines(),
            steps: &OPEN_CHAT,
            ..full.clone()
        },
        Scene {
            name: "password",
            networks: networks(Outside::Password),
            looks: BOTH,
            steps: const { &[ENTER, &["type", "secret"], &AWAY] },
            rest: FOCUS_TIME,
            ..full.clone()
        },
    ]
}

/// What a click on a link in another program does.
fn link_scenes(full: &Scene) -> Vec<Scene> {
    let network = || "Libera.Chat".to_owned();
    let link = Scene {
        name: "link",
        looks: BOTH,
        arguments: &["ircs://irc.libera.chat/silverblue"],
        rest: FOCUS_TIME,
        ..full.clone()
    };
    let mut offline = networks(State::Online);
    offline[0].state = State::Offline;
    vec![
        Scene { name: "link-narrow", looks: NARROW, ..link.clone() },
        Scene {
            name: "link-offline",
            looks: ONE,
            networks: offline,
            steps: &[&["key", "alt+j"]],
            asks: vec![
                Request::Connect { network: network() },
                Request::Join {
                    network: network(),
                    channel: "#silverblue".to_owned(),
                    password: None,
                },
            ],
            ..link.clone()
        },
        // The user is already there.
        Scene {
            name: "link-joined",
            looks: ONE,
            arguments: &["irc://libera.chat/%23gtk"],
            ..link.clone()
        },
        // The form still asks for the nick.
        Scene {
            name: "link-new",
            looks: ONE,
            arguments: &["irc://irc.hackint.org/halfop"],
            ..link.clone()
        },
        Scene {
            name: "link-first",
            networks: Vec::new(),
            looks: ONE,
            has_own_size: true,
            arguments: &["ircs://irc.example.org:7000/halfop"],
            ..link.clone()
        },
        Scene {
            name: "link-wrong",
            looks: ONE,
            arguments: &["irc://irc.libera.chat/%0D%0AQUIT"],
            rest: Duration::ZERO,
            ..link.clone()
        },
        link,
    ]
}

/// What the played background part shares with the test.
#[derive(Default)]
struct Talk {
    /// What the window has asked for.
    asks: Mutex<Vec<Request>>,
    /// The way to the window.
    window: Mutex<Option<UnixStream>>,
}

impl Talk {
    /// Without a window, the result is false.
    fn tell(&self, notice: &Notice) -> bool {
        let mut window = self.window.lock().unwrap();
        let text = encode(notice).unwrap();
        window.as_mut().is_some_and(|window| window.write_all(text.as_bytes()).is_ok())
    }
}

/// The first notices. A window of another version gets only the first of them.
fn greet(scene: &Scene) -> Vec<Notice> {
    let hello = Notice::Hello {
        version: scene.version,
        program: "Halfop".to_owned(),
        is_replaced: scene.is_replaced,
        crashes_often: scene.crashes_often,
    };
    if scene.version != VERSION {
        return vec![hello];
    }
    let report = scene
        .report
        .map(|(title, text)| Notice::Report { title: title.to_owned(), text: text.to_owned() });
    let mistake = Notice::SettingsFile { mistake: scene.mistake.clone() };
    let networks = Notice::Networks { networks: scene.networks.clone() };
    let preferences = Notice::Preferences { preferences: scene.preferences.clone() };
    let saved = scene.hits.iter().filter(|hit| hit.line.note.is_some()).count();
    let saved = Notice::Saved { count: u32::try_from(saved).unwrap() };
    let ignored = Notice::Ignored { people: scene.ignored.clone() };
    let first = [hello, mistake, preferences, networks, saved, ignored];
    first.into_iter().chain(report).collect()
}

/// Plays the background part in a thread, and again when the window starts it after a crash.
fn play_background(socket: PathBuf, scene: Scene, talk: &Arc<Talk>, systemd: Option<Arc<Systemd>>) {
    let talk = Arc::clone(talk);
    let listener = UnixListener::bind(&socket).unwrap();
    thread::spawn(move || {
        play(&listener, &scene, &talk);
        drop(listener);
        let Some(systemd) = systemd else { return };
        systemd.wait_for_start();
        fs::remove_file(&socket).unwrap();
        play(&UnixListener::bind(&socket).unwrap(), &scene, &talk);
    });
}

/// Whether each window asks for this by itself.
const fn is_usual(request: &Request) -> bool {
    matches!(
        request,
        Request::Hello { .. }
            | Request::History { .. }
            | Request::Members { .. }
            | Request::Seen { .. }
            | Request::Search { .. }
            | Request::Around { .. }
            | Request::Newer { .. }
            | Request::Person { .. }
            | Request::Stored
            | Request::Count { .. }
            // Its time depends on the day.
            | Request::Erase { .. }
    )
}

/// The chats with messages, and the size of the history.
fn stored(scene: &Scene) -> Notice {
    let names = scene.networks.iter().flat_map(|network| {
        let chats = network.chats.iter().filter(|chat| !chat.name.is_empty());
        chats.map(|chat| (network.name.clone(), chat.name.clone()))
    });
    Notice::Stored { chats: names.collect(), bytes: 482_300_000 }
}

/// Answers the window as the background part would.
fn play(listener: &UnixListener, scene: &Scene, talk: &Talk) {
    let Ok((stream, _)) = listener.accept() else { return };
    talk.window.lock().unwrap().replace(stream.try_clone().unwrap());
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        let request = decode(&line).unwrap();
        // A chat without unread messages counts as read all the time.
        let is_unread = |name: &str| scene.is_unread(name);
        let marks = matches!(&request, Request::Seen { chat, .. } if is_unread(chat));
        if !is_usual(&request) || marks {
            talk.asks.lock().unwrap().push(request.clone());
        }
        let notices = match request {
            _ if scene.leaves_out(&request) => Vec::new(),
            Request::Hello { .. } => greet(scene),
            Request::History { network, chat, before, limit } => {
                let mut lines = scene.lines_of(&chat);
                lines.retain(|line| before.is_none_or(|before| line.position() < before));
                let start = lines.len().saturating_sub(usize::try_from(limit).unwrap());
                let lines = lines.split_off(start);
                vec![Notice::History { network, chat, lines, has_more: start > 0 }]
            }
            Request::Seen { network, chat: name, line } if is_unread(&name) => {
                let chat = Chat { seen: line, ..chat(&name, "", 0, 0) };
                vec![Notice::Chat { network, chat }]
            }
            Request::Say { network, text, .. } if text.trim() == "/list" => {
                vec![Notice::ShowChannels { network, search: String::new() }]
            }
            Request::Channels { network, .. } => list(&network, scene.listing),
            Request::JoinAll { network, .. } => vec![arrive(network)],
            Request::Say { network, chat, text, .. } => {
                let line = scene.own_line(&chat, text);
                vec![Notice::Line { network, chat, line }]
            }
            Request::Around { network, chat, line, limit } => {
                let place = scene.lines.iter().position(|other| other.id == line).unwrap();
                let half = usize::try_from(limit / 2).unwrap();
                let (start, end) = (place.saturating_sub(half), place + half + 1);
                let has_newer = end < scene.lines.len();
                let lines = scene.lines[start..end.min(scene.lines.len())].to_vec();
                let has_older = start > 0;
                vec![Notice::Around { network, chat, line, lines, has_older, has_newer }]
            }
            Request::Newer { network, chat, after, limit } => {
                let newer = scene.lines.iter().filter(|line| line.position() > after);
                let lines: Vec<_> = newer.take(usize::try_from(limit).unwrap()).cloned().collect();
                let has_newer =
                    lines.last().map(|line| line.id) != scene.lines.last().map(|line| line.id);
                vec![Notice::Newer { network, chat, lines, has_newer }]
            }
            Request::Members { network, chat } => {
                let nicks = scene.writers.iter().map(|nick| (*nick).to_owned()).collect();
                let writers =
                    Notice::Typing { network: network.clone(), chat: chat.clone(), nicks };
                let members =
                    if chat.starts_with('#') { scene.members.clone() } else { Vec::new() };
                vec![Notice::Members { network, chat, members }, writers]
            }
            Request::ChangeNetwork { network: old, settings, .. } if scene.problem.is_none() => {
                let NetworkSettings { name, nick, account, .. } = settings;
                let first = scene.networks[0].clone();
                let is_renamed = old != name;
                let network = Notice::Network { network: Network { name, nick, account, ..first } };
                if is_renamed {
                    vec![network, Notice::NetworkRemoved { network: old }]
                } else {
                    vec![network]
                }
            }
            Request::AddNetwork { settings, .. } | Request::ChangeNetwork { settings, .. } => {
                let (network, chat) = (Some(settings.name), None);
                let problem = scene.problem.map(str::to_owned);
                problem.map(|text| Notice::Problem { network, chat, text }).into_iter().collect()
            }
            Request::Settings { .. } => {
                vec![Notice::Settings { settings: settings(), messages: 12_345 }]
            }
            Request::Stored => vec![stored(scene)],
            Request::Count { extent } => {
                vec![Notice::Counted { extent, messages: 1_204_567, saved: 12 }]
            }
            Request::Erase { extent } => {
                vec![Notice::Erased { extent, messages: Some(1_204_555) }]
            }
            Request::Search { number, query, .. } => {
                vec![Notice::Found { number, hits: pages::found(scene, &query), next: None }]
            }
            Request::RemoveNetwork { network, .. } => vec![Notice::NetworkRemoved { network }],
            Request::Person { network, nick } => people::answers(&network, &nick, None),
            Request::AskProgram { network, nick } => {
                people::answers(&network, &nick, Some("Halfop 2026.12.0"))
            }
            _ => Vec::new(),
        };
        for notice in notices {
            if !talk.tell(&notice) {
                return;
            }
        }
    }
}

/// A program that ends with the test.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn output(command: &mut Command) -> String {
    let output = command.output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Starts a display without a window manager, and returns its name.
fn start_display() -> (Running, String) {
    // Without `-noreset`, the display starts anew after each window, and the next window can come too early.
    let mut display = Command::new("Xvfb")
        .args(["-displayfd", "1", "-screen", "0", "1300x900x24", "-nolisten", "tcp", "-noreset"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut number = String::new();
    BufReader::new(display.stdout.take().unwrap()).read_line(&mut number).unwrap();
    (Running(display), format!(":{}", number.trim()))
}

/// Starts a bus without any program on it, and returns its address.
fn start_bus(folder: &Path) -> (Running, String) {
    let settings = r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
        <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#;
    fs::write(folder.join("bus.conf"), settings).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .arg("--config-file")
        .arg(folder.join("bus.conf"))
        .args(["--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
    (Running(bus), address.trim().to_owned())
}

/// The window with settings of its own in a folder.
fn program(display: &str, look: Look, folder: &Path, bus: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_halfop"));
    command.env("DBUS_SESSION_BUS_ADDRESS", bus);
    command.env("DISPLAY", display).env("GDK_BACKEND", "x11").env("GSK_RENDERER", "cairo");
    for (name, part) in [
        ("XDG_RUNTIME_DIR", "run"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
    ] {
        command.env(name, folder.join(part));
    }
    command
        .env("USER", "ada")
        .env("LANG", "C.UTF-8")
        .env("TZ", "UTC")
        .env("GSETTINGS_BACKEND", "keyfile");
    command.env("GTK_A11Y", "none").env("ADW_DISABLE_PORTAL", "1");
    command
        .env("ADW_DEBUG_COLOR_SCHEME", if look.is_dark { "prefer-dark" } else { "prefer-light" });
    command.env("ADW_DEBUG_HIGH_CONTRAST", if look.has_high_contrast { "1" } else { "0" });
    command.stdout(Stdio::null()).stderr(Stdio::piped());
    command
}

/// Starts the window a second time. The program has to end by itself, because the first one does what it asks for.
fn pass_on(mut program: Command, arguments: &[&str]) {
    let mut program = Running(program.args(arguments).stderr(Stdio::null()).spawn().unwrap());
    let end = Instant::now() + LIMIT;
    loop {
        if let Some(status) = program.0.try_wait().unwrap() {
            assert!(status.success(), "the second program ends with {status}");
            return;
        }
        assert!(Instant::now() < end, "the second program does not end");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Tells what a program without a window waits for, and what it said.
fn state(program: &mut Child) -> String {
    let mut state = String::new();
    for thread in
        fs::read_dir(format!("/proc/{}/task", program.id())).into_iter().flatten().flatten()
    {
        let read = |name: &str| fs::read_to_string(thread.path().join(name)).unwrap_or_default();
        writeln!(state, "{} waits in {}", read("comm").trim(), read("wchan")).unwrap();
    }
    let _ = program.kill();
    program.stderr.take().unwrap().read_to_string(&mut state).unwrap();
    state
}

/// Takes the picture of a scene, and returns what else was wrong in it.
fn draw(display: &str, scene: &Scene, look: Look, picture: &Path) -> String {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    fs::create_dir_all(path("run/halfop")).unwrap();
    fs::create_dir_all(path("config/gtk-4.0")).unwrap();
    let animations = u8::from(scene.has_animations);
    let settings = format!(
        "[Settings]\ngtk-font-name=Adwaita Sans 11\ngtk-enable-animations={animations}\ngtk-cursor-blink=0\ngtk-decoration-layout=:close\n"
    );
    fs::write(path("config/gtk-4.0/settings.ini"), settings).unwrap();
    // The bar of a list disappears after two seconds, so a picture would have it by chance.
    let style = "scrollbar.overlay-indicator { opacity: 0; }";
    fs::write(path("config/gtk-4.0/gtk.css"), style).unwrap();
    let clock = if scene.has_24_hours { "24h" } else { "12h" };
    let settings = format!("[org/gnome/desktop/interface]\nclock-format='{clock}'\n");
    fs::create_dir_all(path("config/glib-2.0/settings")).unwrap();
    fs::write(path("config/glib-2.0/settings/keyfile"), settings).unwrap();
    let icons = path("data/icons/hicolor/scalable/apps");
    fs::create_dir_all(&icons).unwrap();
    let icon = "io.github.collide2954.Halfop.svg";
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    fs::copy(data.join(icon), icons.join(icon)).unwrap();
    if scene.missing == Some(Missing::Everything) {
        fs::create_dir_all(path("state/halfop")).unwrap();
        let memory =
            r##"{"shows-members":true,"open":{"network":"Libera.Chat","chat":"#fedora"}}"##;
        fs::write(path("state/halfop/window.json"), memory).unwrap();
    }
    let (_bus, bus) = start_bus(folder.path());
    let systemd = scene.steps.contains(&&CRASH[..]).then(|| Systemd::start(&bus));
    let talk = Arc::new(Talk::default());
    play_background(path("run/halfop/socket"), scene.clone(), &talk, systemd.clone());

    let start = || program(display, look, folder.path(), &bus);
    let mut program = Running(start().args(scene.arguments).spawn().unwrap());

    let tool = |arguments: &[&str]| {
        // Without a language, the tool types only ASCII.
        let mut command = Command::new("xdotool");
        output(command.env("DISPLAY", display).env("LANG", "C.UTF-8").args(arguments))
    };
    let end = Instant::now() + LIMIT;
    let window = loop {
        let windows = tool(&["search", "--onlyvisible", "--name", "Halfop$"]);
        if let Some(window) = windows.lines().last() {
            break window.to_owned();
        }
        assert!(Instant::now() < end, "{} has no window\n{}", scene.name, state(&mut program.0));
        thread::sleep(Duration::from_millis(50));
    };
    let (width, height) = (look.size.0.to_string(), look.size.1.to_string());
    if !scene.has_own_size {
        tool(&["windowsize", &window, &width, &height]);
    }
    tool(&["windowfocus", &window]);
    tool(&["mousemove", "1200", "800"]);
    let shown = (display, window.as_str(), program.0.id());
    for step in scene.steps {
        // On a busy computer, a key can arrive before the click that it depends on.
        wait_until_still(shown, picture, Duration::from_millis(300));
        if **step == REPAIR {
            let networks = scene.repaired.iter().cloned();
            networks.for_each(|network| assert!(talk.tell(&Notice::Network { network })));
            assert!(talk.tell(&Notice::SettingsFile { mistake: None }));
        } else if let Some(systemd) = systemd.as_ref().filter(|_| **step == CRASH) {
            systemd.fail();
            talk.window.lock().unwrap().take().unwrap().shutdown(Shutdown::Both).unwrap();
            systemd.wait_for_question();
        } else if step[0] == "--open" {
            pass_on(start(), step);
        } else {
            tool(step);
        }
    }
    // The window can still grow until here.
    wait_until_still(shown, picture, scene.rest);
    if scene.has_own_size {
        // Without a compositor, a frame of 5 pixels takes a part of the size that the window has chosen.
        let [width, height, ..] = area(display, &window);
        tool(&["windowsize", &window, &(width + 10).to_string(), &(height + 10).to_string()]);
        wait_until_still(shown, picture, Duration::from_millis(300));
    }
    let _ = program.0.kill();
    // The next scene uses the same mouse, and this one can end in the middle of a drag.
    tool(&["mouseup", "1"]);
    let mut messages = String::new();
    program.0.stderr.take().unwrap().read_to_string(&mut messages).unwrap();
    let warnings = messages.lines().filter(|line| line.contains("(halfop:"));
    // The display server of the test has no window manager, which GDK notices. A busy computer has no more watchers for
    // the file with the settings of the desktop, which only this test has.
    let is_from_test =
        |line: &&str| line.contains("Gdk-WARNING") || line.contains("settings/keyfile");
    let warnings: Vec<_> = warnings.filter(|line| !is_from_test(line)).collect();
    assert!(warnings.is_empty(), "{warnings:#?}");
    let asks = talk.asks.lock().unwrap();
    if *asks == scene.asks { String::new() } else { format!("The window asks for {asks:#?}\n") }
}

/// The width, the height and the place of a window.
fn area(display: &str, window: &str) -> [i32; 4] {
    let text = output(Command::new("xdotool").env("DISPLAY", display).args([
        "getwindowgeometry",
        "--shell",
        window,
    ]));
    ["WIDTH=", "HEIGHT=", "X=", "Y="]
        .map(|name| text.lines().find_map(|line| line.strip_prefix(name)).unwrap().parse().unwrap())
}

/// The processor time that a program has used, in hundredths of a second.
fn work(program: u32) -> u64 {
    let text = fs::read_to_string(format!("/proc/{program}/stat")).unwrap_or_default();
    // The name of the program can have spaces, and it ends with a bracket.
    let values = text.rsplit(')').next().unwrap_or_default().split_whitespace();
    values.skip(11).take(2).filter_map(|value| value.parse::<u64>().ok()).sum()
}

/// Takes pictures until two of them are equal and show something, and the program had nothing to do in between. On a
/// busy computer, a window can look the same for a second and still not be ready. The first picture comes after a pause.
fn wait_until_still(
    (display, window, program): (&str, &str, u32),
    picture: &Path,
    pause: Duration,
) {
    thread::sleep(pause);
    // A menu has a window of its own above this one, so the picture shows the display behind the frame.
    let [width, height, x, y] = area(display, window);
    let area = format!("{width}x{height}+{x}+{y}");
    let take = || {
        let mut command = Command::new("import");
        command.env("DISPLAY", display).args([
            "-window",
            "root",
            "-crop",
            &area,
            "+repage",
            "-strip",
            "-define",
            "png:exclude-chunks=date,time",
        ]);
        assert!(command.arg(picture).status().unwrap().success());
        fs::read(picture).unwrap()
    };
    // On a busy computer, a new window can be empty for longer than the pause.
    let has_content =
        || output(Command::new("identify").args(["-format", "%k"]).arg(picture)) != "1";
    let end = Instant::now() + LIMIT;
    let mut last = take();
    loop {
        let start = work(program);
        thread::sleep(Duration::from_millis(200));
        let next = take();
        if next == last && work(program) <= start + 1 && has_content() {
            return;
        }
        assert!(Instant::now() < end, "the window never comes to rest");
        last = next;
    }
}

/// The share of the pixels that differ in the block of 16 pixels that differs most. A word that moves changes few
/// pixels of a window, but many pixels of a block.
fn difference(approved: &Path, new: &Path, marked: &Path) -> f64 {
    let size = |path: &Path| output(Command::new("identify").args(["-format", "%w %h"]).arg(path));
    let (one, two) = (size(approved), size(new));
    if one != two || one.is_empty() {
        return 1.0;
    }
    let mut command = Command::new("magick");
    command.args([approved, new]).args(["-compose", "difference", "-composite"]);
    command.args(["-colorspace", "gray", "-threshold", "4%", "-scale", "6.25%"]);
    let share = output(command.args(["-format", "%[fx:maxima]", "info:"])).parse().unwrap();
    if share > TOLERANCE {
        let mut command = Command::new("compare");
        command.args([approved, new, marked]).output().unwrap();
    }
    share
}

#[test]
#[ignore = "needs the container in packaging/check"]
fn each_screen_looks_as_approved() {
    let approved = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/look");
    let result = std::env::var_os("HALFOP_LOOK_OUTPUT")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("look"), PathBuf::from);
    fs::create_dir_all(&result).unwrap();
    let is_approval = std::env::var_os("HALFOP_LOOK").is_some_and(|value| value == "approve");
    let (_display, display) = start_display();
    let mut problems = String::new();
    let wanted = std::env::var("HALFOP_SCENES").unwrap_or_default();
    let is_wanted = |scene: &Scene| {
        wanted.is_empty() || wanted.split(' ').any(|start| scene.name.starts_with(start))
    };
    let part = std::env::var("HALFOP_PART").unwrap_or_else(|_| "0/1".to_owned());
    let (part, parts) = part.split_once('/').unwrap();
    let (part, parts): (usize, usize) = (part.parse().unwrap(), parts.parse().unwrap());
    let mut number = 0;
    for scene in scenes().into_iter().filter(is_wanted) {
        for look in scene.looks {
            number += 1;
            if number % parts != part {
                continue;
            }
            let name = format!("{}-{}.png", scene.name, look.name);
            let picture = result.join(&name);
            let problem = draw(&display, &scene, *look, &picture);
            if !problem.is_empty() {
                writeln!(problems, "{name}: {problem}").unwrap();
            }
            if is_approval {
                fs::create_dir_all(&approved).unwrap();
                fs::copy(&picture, approved.join(&name)).unwrap();
                continue;
            }
            let marked = result.join(format!("difference-{name}"));
            let share = difference(&approved.join(&name), &picture, &marked);
            if share > TOLERANCE {
                writeln!(problems, "{name}: {:.0}% of a block differs", share * 100.0).unwrap();
            }
        }
    }
    assert!(problems.is_empty(), "Compare the pictures in {}:\n{problems}", result.display());
}
