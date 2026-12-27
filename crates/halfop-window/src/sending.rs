//! Decides what a text of the user becomes, and asks before it becomes many messages.

use std::time::Duration;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use halfop_link::length;

/// The number of messages that go out without a question.
const FEW: usize = 3;
/// The limits of the background part for one text.
const MOST: usize = 500;
const LONGEST: usize = 64 * 1024;
/// The background part sends some messages at once, and then waits before each other one.
const AT_ONCE: usize = 5;
const PAUSE: Duration = Duration::from_secs(2);

/// What happens with the text in the field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    Nothing,
    Send(Text),
    Ask(Text),
    /// The number of messages is too large for a chat.
    TooLong(usize),
    /// A link does not fit into one message, which has space for this number of letters.
    LongLink(usize),
}

/// Where a text goes, and how much space its messages have there.
#[derive(Clone, Copy, Debug)]
pub struct Goal<'a> {
    pub chat: &'a str,
    /// The bytes for the text of a message and the name of the chat.
    pub room: usize,
}

impl Goal<'_> {
    /// The text that goes to the chat, and the length of its messages. The text of a command does not go there.
    fn messages<'a>(&self, text: &'a str) -> Option<(&'a str, usize)> {
        let limit = |is_action| length::limit(self.room, self.chat, is_action);
        let is_word = |text: &str| text.starts_with(char::is_alphabetic);
        let Some(command) = text.strip_prefix('/').filter(|_| !text.trim_end().contains('\n'))
        else {
            return Some((text, limit(false)));
        };
        if command.strip_prefix('/').is_some_and(is_word) {
            return Some((command, limit(false)));
        }
        if !is_word(command) {
            return Some((text, limit(false)));
        }
        let (name, text) = command.split_once(char::is_whitespace)?;
        (name.to_lowercase() == "me").then(|| (text.trim(), limit(true)))
    }
}

/// The number of messages, once a text comes near the end of the first one. A text that stays here has none.
pub fn count(text: &str, goal: Goal<'_>) -> Option<usize> {
    // Nobody can send a longer text, and a count of it takes time.
    let (text, limit) = goal
        .messages(text)
        .filter(|(text, limit)| text.len() <= LONGEST && !length::has_long_link(text, *limit))?;
    let count = length::messages(text, limit).len();
    (count > 1 || count == 1 && text.len() > limit - limit / 10).then_some(count)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub content: String,
    pub messages: usize,
    /// The text has more than one line, so none of them is a command.
    pub is_plain: bool,
    /// A line looks like a command, although it is only text.
    has_command: bool,
}

pub fn plan(text: &str, goal: Goal<'_>) -> Plan {
    let lines: Vec<_> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    if lines.is_empty() {
        return Plan::Nothing;
    }
    let messages = match goal.messages(text) {
        Some((text, limit)) if length::has_long_link(text, limit) => return Plan::LongLink(limit),
        Some((text, limit)) => length::messages(text, limit).len(),
        None => 1,
    };
    if messages > MOST || text.len() > LONGEST {
        return Plan::TooLong(messages);
    }
    let is_plain = lines.len() > 1;
    let is_command = |line: &&str| {
        line.strip_prefix('/')
            .is_some_and(|rest| rest.starts_with(|first: char| first.is_ascii_alphabetic()))
    };
    let has_command = is_plain && lines.iter().any(is_command);
    let text = Text { content: lines.join("\n"), messages, is_plain, has_command };
    if messages > FEW || has_command { Plan::Ask(text) } else { Plan::Send(text) }
}

/// Asks before a long text goes to other people. `send` runs when the user agrees.
pub fn question(text: &Text, send: impl FnOnce() + 'static) -> adw::AlertDialog {
    let count = u32::try_from(text.messages).unwrap_or(u32::MAX);
    let title = ngettext("Send %d Message?", "Send %d Messages?", count);
    let mut parts = vec![if text.is_plain {
        gettext("Each line becomes a message of its own.")
    } else {
        gettext("The text is too long for one message.")
    }];
    let wait = PAUSE * u32::try_from(text.messages.saturating_sub(AT_ONCE)).unwrap_or(u32::MAX);
    if let Some(time) = duration(wait) {
        // Translators: {time} is a text such as "20 seconds" or "3 minutes".
        parts.push(gettext("This takes about {time}.").replace("{time}", &time));
    }
    if text.has_command {
        parts.push(gettext("A line that starts with / is sent as text, not as a command."));
    }
    let dialog = adw::AlertDialog::new(
        Some(&title.replace("%d", &count.to_string())),
        Some(&parts.join(" ")),
    );
    dialog.add_responses(&[("cancel", &gettext("Cancel")), ("send", &gettext("Send"))]);
    dialog.set_response_appearance("send", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("send"));
    dialog.set_close_response("cancel");
    let send = std::cell::Cell::new(Some(send));
    dialog.connect_response(Some("send"), move |_, _| {
        if let Some(send) = send.take() {
            send();
        }
    });
    dialog
}

/// Says why a text stays in the field.
pub fn refusal(messages: usize) -> adw::AlertDialog {
    let text = gettext(
        "It would become %d messages. Put it on a website for texts, and send the link to it.",
    );
    let dialog = adw::AlertDialog::new(
        Some(&gettext("This Text Is Too Long for a Chat")),
        Some(&text.replace("%d", &messages.to_string())),
    );
    dialog.add_response("close", &gettext("Close"));
    dialog.set_close_response("close");
    dialog
}

/// Says why a link stays in the field.
pub fn long_link(limit: usize) -> adw::AlertDialog {
    let text = gettext("A message has space for %d letters on this network.");
    let dialog = adw::AlertDialog::new(
        Some(&gettext("This Link Is Too Long for a Message")),
        Some(&text.replace("%d", &limit.to_string())),
    );
    dialog.add_response("close", &gettext("Close"));
    dialog.set_close_response("close");
    dialog
}

/// A time in words. A few seconds are not worth a word.
fn duration(time: Duration) -> Option<String> {
    let seconds = time.as_secs();
    let fill = |text: String, number: u64| text.replace("%d", &number.to_string());
    let number = |number: u64| u32::try_from(number).unwrap_or(u32::MAX);
    match seconds {
        0..5 => None,
        5..90 => Some(fill(ngettext("%d second", "%d seconds", number(seconds)), seconds)),
        _ => {
            let minutes = seconds.div_ceil(60);
            Some(fill(ngettext("%d minute", "%d minutes", number(minutes)), minutes))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each message has space for 395 letters.
    const GOAL: Goal<'_> = Goal { chat: "#rust", room: 400 };

    fn plan(text: &str) -> Plan {
        super::plan(text, GOAL)
    }

    fn text(text: &str, messages: usize) -> Text {
        let is_plain = text.contains('\n');
        Text { content: text.to_owned(), messages, is_plain, has_command: false }
    }

    #[test]
    fn a_short_text_goes_out_at_once() {
        for empty in ["", " \n\t\n"] {
            assert_eq!(plan(empty), Plan::Nothing);
        }
        assert_eq!(plan("/me waves"), Plan::Send(text("/me waves", 1)));
        assert_eq!(plan("one\n\n  two\nthree\n"), Plan::Send(text("one\n  two\nthree", 3)));
    }

    #[test]
    fn many_messages_need_an_answer() {
        assert_eq!(plan("a\nb\nc\nd"), Plan::Ask(text("a\nb\nc\nd", 4)));
        let long = "word ".repeat(300).trim_end().to_owned();
        assert_eq!(plan(&long), Plan::Ask(text(&long, 4)));
        assert_eq!(plan(&"a\n".repeat(501)), Plan::TooLong(501));
        assert_eq!(plan(&"a".repeat(70_000)), Plan::TooLong(178));
    }

    #[test]
    fn a_link_that_does_not_fit_stays_in_the_field() {
        let link = |length| format!("https://example.org/{}", "a".repeat(length));
        assert_eq!(
            plan(&format!("see {}", link(300))),
            Plan::Send(text(&format!("see {}", link(300)), 1))
        );
        assert_eq!(plan(&format!("see {}", link(400))), Plan::LongLink(395));
        assert_eq!(plan(&format!("/me reads {}", link(400))), Plan::LongLink(386));
    }

    #[test]
    fn a_count_appears_near_the_end_of_a_message() {
        let count = |text: &str| count(text, GOAL);
        let long = |length| "a".repeat(length);
        assert_eq!(count(""), None);
        assert_eq!(count(&long(350)), None);
        assert_eq!(count(&long(357)), Some(1));
        assert_eq!(count(&long(395)), Some(1));
        assert_eq!(count(&long(396)), Some(2));
        assert_eq!(count("one\ntwo\n"), Some(2));
        assert_eq!(count(&format!("/me {}", long(387))), Some(2), "the form needs space too");
        assert_eq!(count(&format!("//{}", long(394))), Some(1), "the first slash stays here");
        assert_eq!(count(&format!("/topic {}", long(500))), None);
        assert_eq!(count(&format!("/etc/{}", long(500))), None, "Halfop does not send it");
        assert_eq!(count(&long(70_000)), None);
        assert_eq!(count(&format!("https://{}", long(400))), None, "it stays in the field");
    }

    #[test]
    fn a_command_in_a_text_is_no_command() {
        let Plan::Ask(code) = plan("first\n/msg NickServ identify secret") else { panic!() };
        assert!(code.is_plain && code.has_command);
        assert!(matches!(plan("// one\n/* two */"), Plan::Send(text) if text.is_plain));
    }

    #[test]
    fn a_time_has_words() {
        let time = |messages: u64| duration(PAUSE * u32::try_from(messages).unwrap());
        assert_eq!(time(1), None);
        assert_eq!(time(12).unwrap(), "24 seconds");
        assert_eq!(time(195).unwrap(), "7 minutes");
    }
}
