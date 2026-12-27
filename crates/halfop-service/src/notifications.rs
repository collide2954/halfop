//! Decides which notifications are on the screen.
//!
//! The hub reports what happened. [`Notifications::poll`] then returns what the desktop shows or removes.

use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use halfop_link::{Cause, Chat, Kind, Line, NotificationSettings};

/// The time that a window has to report that the user sees a message there.
const SEEN_TIME: Duration = Duration::from_secs(1);
/// The time that a network can be away before the user hears of it.
const AWAY_TIME: Duration = Duration::from_secs(300);
/// The time of the button that mutes a chat, in seconds.
pub const MUTE_TIME: i64 = 3600;

/// Whether a new line of a chat belongs in a notification. The chat counts it already, if it is for the user.
pub fn notifies(line: &Line, chat: &Chat, is_old: bool) -> bool {
    let is_for_user = line.is_mention || !chat.is_channel || chat.notifies_always;
    line.kind.is_text() && !line.is_own && !is_old && is_for_user && chat.count() > 0
}

/// What a notification is about. An empty chat is the network itself, and an empty network is Halfop.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Subject {
    pub network: String,
    pub chat: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub title: String,
    /// The text without styles. It is not markup yet.
    pub body: String,
    pub buttons: Buttons,
    pub has_sound: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Buttons {
    None,
    /// "Mark as Read" and "Mute for an hour".
    Chat,
    /// "Join Anyway".
    Login,
}

/// Something that the desktop does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Shows a notification in the place of the last one with the same subject.
    Show(Subject, Notification),
    Remove(Subject),
}

/// What the user selected on a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Click {
    /// The desktop gives a token, with which the window can come to the front.
    Open {
        token: Option<String>,
    },
    MarkAsRead,
    Mute,
    JoinAnyway,
}

#[derive(Debug)]
enum News {
    /// The newest message for the user, and how many of them are unread.
    Message {
        line: i64,
        title: String,
        body: String,
        count: u32,
    },
    Away {
        reason: String,
    },
    /// The network does not confirm the login.
    Unanswered,
    /// The disk has no room for new messages.
    NoRoom,
    WindowCrashed {
        is_online: bool,
        /// It happened several times, so the next window opens without a chat.
        is_often: bool,
    },
    Refused {
        cause: Cause,
        reason: String,
    },
}

impl News {
    const fn line(&self) -> Option<i64> {
        match self {
            Self::Message { line, .. } => Some(*line),
            Self::Away { .. }
            | Self::Unanswered
            | Self::NoRoom
            | Self::WindowCrashed { .. }
            | Self::Refused { .. } => None,
        }
    }
}

#[derive(Debug)]
struct Entry {
    subject: Subject,
    /// The news that the user does not know yet.
    waiting: Option<News>,
    /// When these news appear. While the computer is offline, there is no such time for a network.
    due: Option<Instant>,
    shown: Option<News>,
}

#[derive(Debug)]
pub struct Notifications {
    settings: NotificationSettings,
    /// The computer has a connection to the internet.
    is_online: bool,
    entries: Vec<Entry>,
    changes: VecDeque<Change>,
}

impl Notifications {
    pub const fn new(settings: NotificationSettings) -> Self {
        Self { settings, is_online: true, entries: Vec::new(), changes: VecDeque::new() }
    }

    pub fn set_settings(&mut self, settings: NotificationSettings) {
        self.settings = settings;
    }

    pub fn poll(&mut self) -> Option<Change> {
        self.changes.pop_front()
    }

    /// Adds a message for the user, who then has this number of them in the chat.
    pub fn message(
        &mut self,
        subject: Subject,
        chat: &Chat,
        line: &Line,
        count: u32,
        now: Instant,
    ) {
        let title = if chat.is_channel {
            format!("{} in {}", line.nick, chat.name)
        } else {
            line.nick.clone()
        };
        let text = plain(&line.text);
        let body = match line.kind {
            _ if !self.settings.show_text => String::new(),
            Kind::Action => format!("{} {text}", line.nick),
            Kind::File => format!("Offers the file {text}"),
            _ => text,
        };
        let entry = self.entry(subject);
        entry.waiting = Some(News::Message { line: line.id, title, body, count });
        entry.due.get_or_insert(now + SEEN_TIME);
    }

    /// The user has seen a chat up to this line. The number of messages after it is `count`.
    pub fn seen(&mut self, subject: &Subject, seen: i64, count: u32) {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.subject == *subject) else {
            return;
        };
        let is_seen = |news: &mut News| news.line().is_some_and(|line| line <= seen);
        if entry.waiting.take_if(is_seen).is_some() {
            entry.due = None;
        }
        if let Some(News::Message { count: old, .. }) = &mut entry.waiting {
            *old = count;
        }
        if entry.shown.take_if(is_seen).is_some() {
            self.changes.push_back(Change::Remove(subject.clone()));
        }
        self.forget_empty();
    }

    /// The user deleted a message, so its text goes from the screen too.
    pub fn deleted(&mut self, subject: &Subject, line: i64, count: u32) {
        let is_it = |news: &Option<News>| news.as_ref().and_then(News::line) == Some(line);
        let mut entries = self.entries.iter();
        if entries.any(|it| it.subject == *subject && (is_it(&it.waiting) || is_it(&it.shown))) {
            self.seen(subject, line, count);
        }
    }

    /// The network cannot be reached. This comes again after each attempt.
    pub fn away(&mut self, network: &str, reason: &str, now: Instant) {
        let is_online = self.is_online;
        let entry = self.entry(Subject::network(network));
        if matches!(entry.shown, Some(News::Away { .. })) {
            return;
        }
        entry.waiting = Some(News::Away { reason: reason.to_owned() });
        if is_online {
            entry.due.get_or_insert(now + AWAY_TIME);
        }
        // Without a connection, its button can do nothing.
        if entry.shown.take_if(|news| matches!(news, News::Unanswered)).is_some() {
            let subject = entry.subject.clone();
            self.changes.push_back(Change::Remove(subject));
        }
    }

    /// The network does not confirm the login, so the channels wait for the user.
    pub fn unanswered(&mut self, network: &str, now: Instant) {
        let entry = self.entry(Subject::network(network));
        entry.waiting = Some(News::Unanswered);
        entry.due = Some(now);
    }

    /// New messages stay in memory, because the disk is nearly full.
    pub fn no_room(&mut self, now: Instant) {
        let entry = self.entry(Subject::halfop());
        entry.waiting = Some(News::NoRoom);
        entry.due = Some(now);
    }

    /// The window is gone, and the background part is still there.
    pub fn window_crashed(&mut self, is_online: bool, is_often: bool, now: Instant) {
        let entry = self.entry(Subject::window());
        entry.waiting = Some(News::WindowCrashed { is_online, is_often });
        entry.due = Some(now);
    }

    /// The network waits for a decision of the user.
    pub fn refused(&mut self, network: &str, cause: Cause, reason: &str, now: Instant) {
        let entry = self.entry(Subject::network(network));
        entry.waiting = Some(News::Refused { cause, reason: reason.to_owned() });
        entry.due = Some(now);
    }

    /// The connection of the computer to the internet came back or went away.
    pub fn set_online(&mut self, is_online: bool, now: Instant) {
        self.is_online = is_online;
        self.wake(now);
    }

    /// Counts the absence of each network from here, because the computer itself was away before.
    pub fn wake(&mut self, now: Instant) {
        for entry in &mut self.entries {
            if matches!(entry.waiting, Some(News::Away { .. })) {
                entry.due = self.is_online.then(|| now + AWAY_TIME);
            }
        }
    }

    pub fn remove(&mut self, subject: &Subject) {
        self.remove_if(|other| other == subject);
    }

    /// Removes the notifications of a network and of all its chats.
    pub fn remove_network(&mut self, network: &str) {
        self.remove_if(|subject| subject.network == network);
    }

    fn remove_if(&mut self, is_gone: impl Fn(&Subject) -> bool) {
        for entry in self.entries.extract_if(.., |entry| is_gone(&entry.subject)) {
            if entry.shown.is_some() {
                self.changes.push_back(Change::Remove(entry.subject));
            }
        }
    }

    /// Shows the news whose time has come.
    pub fn tick(&mut self, now: Instant) {
        for entry in &mut self.entries {
            if entry.due.take_if(|due| *due <= now).is_some()
                && let Some(news) = entry.waiting.take()
            {
                let has_sound = self.settings.sound;
                let notification = notification(&entry.subject.network, &news, has_sound);
                self.changes.push_back(Change::Show(entry.subject.clone(), notification));
                entry.shown = Some(news);
            }
        }
    }

    /// When the next news appear.
    pub fn next_tick(&self) -> Option<Instant> {
        self.entries.iter().filter_map(|entry| entry.due).min()
    }

    /// The message that the user sees in the notification of a chat.
    pub fn line(&self, subject: &Subject) -> Option<i64> {
        self.entries.iter().find(|entry| entry.subject == *subject)?.shown.as_ref()?.line()
    }

    /// Whether a chat has a message that is not in its notification yet.
    pub fn is_waiting(&self, subject: &Subject) -> bool {
        self.entries.iter().any(|entry| entry.subject == *subject && entry.waiting.is_some())
    }

    fn entry(&mut self, subject: Subject) -> &mut Entry {
        let place = self.entries.iter().position(|entry| entry.subject == subject);
        let place = place.unwrap_or_else(|| {
            self.entries.push(Entry { subject, waiting: None, due: None, shown: None });
            self.entries.len() - 1
        });
        &mut self.entries[place]
    }

    fn forget_empty(&mut self) {
        self.entries.retain(|entry| entry.waiting.is_some() || entry.shown.is_some());
    }
}

impl Subject {
    /// Halfop itself, without a network.
    pub const fn halfop() -> Self {
        Self { network: String::new(), chat: String::new() }
    }

    /// The window of Halfop, without a network.
    pub fn window() -> Self {
        Self { network: String::new(), chat: "window".to_owned() }
    }

    /// The network itself, without one of its chats.
    pub fn network(name: &str) -> Self {
        Self { network: name.to_owned(), chat: String::new() }
    }
}

fn notification(network: &str, news: &News, has_sound: bool) -> Notification {
    let (title, body) = match news {
        News::Message { title, body, count: 0 | 1, .. } => (title.clone(), body.clone()),
        News::Message { title, body, count, .. } => (format!("{title} ({count})"), body.clone()),
        News::Away { reason } => (
            format!("{network} is unreachable"),
            format!("{}. Halfop keeps trying.", reason.trim_end_matches('.')),
        ),
        News::Unanswered => (
            format!("{network} does not confirm your login"),
            "Your channels wait, because others could see your address there.".to_owned(),
        ),
        News::NoRoom => (
            "The disk is nearly full".to_owned(),
            "Halfop keeps new messages in memory and saves them once there is more room."
                .to_owned(),
        ),
        News::WindowCrashed { is_online, is_often } => {
            let start = if *is_online { "Your connections go on. " } else { "" };
            let end = if *is_often {
                "It opens without your last chat now."
            } else {
                "Open it to continue where you were."
            };
            ("The Halfop window crashed".to_owned(), format!("{start}{end}"))
        }
        News::Refused { cause, reason } => {
            let title = match cause {
                Cause::Login => format!("Cannot log in to {network}"),
                Cause::Nick => format!("{network} needs another nick"),
                Cause::Ban => format!("{network} does not let you in"),
            };
            (title, reason.clone())
        }
    };
    let buttons = match news {
        News::Message { .. } => Buttons::Chat,
        News::Unanswered => Buttons::Login,
        News::Away { .. } | News::NoRoom | News::WindowCrashed { .. } | News::Refused { .. } => {
            Buttons::None
        }
    };
    Notification { title, body, buttons, has_sound }
}

/// The text of a message without the codes of IRC for styles and colors.
pub fn plain(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        match letter {
            '\u{3}' => rest = without_color(rest, 1..=2, |digit| digit.is_ascii_digit()),
            '\u{4}' => rest = without_color(rest, 6..=6, |digit| digit.is_ascii_hexdigit()),
            '\t' | '\n' => result.push(' '),
            _ if letter.is_control() => {}
            _ => result.push(letter),
        }
    }
    result
}

/// Skips the number of a color, and that of a background after a comma.
fn without_color(
    text: &str,
    length: RangeInclusive<usize>,
    is_digit: impl Fn(char) -> bool,
) -> &str {
    let count = |text: &str| {
        let count = text.chars().take(*length.end()).take_while(|&letter| is_digit(letter)).count();
        if length.contains(&count) { count } else { 0 }
    };
    let front = count(text);
    let rest = &text[front..];
    match rest.strip_prefix(',') {
        Some(back) if front > 0 && count(back) > 0 => &back[count(back)..],
        _ => rest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_loses_its_codes_and_keeps_its_letters() {
        for (text, expected) in [
            ("\u{2}bold\u{2} and \u{1d}italic\u{f}", "bold and italic"),
            ("\u{3}04red\u{3} \u{3}4,12blue\u{3}, end", "red blue, end"),
            ("\u{3}123", "3"),
            ("\u{4}ff0000,00ff00hex\u{4}", "hex"),
            ("\u{4}7f0000bad\u{4}bad", "badbad"),
            ("\u{3},5 is a text", ",5 is a text"),
            ("one\ttwo\nthree", "one two three"),
            ("a < b & c > d", "a < b & c > d"),
        ] {
            assert_eq!(plain(text), expected);
        }
    }
}
