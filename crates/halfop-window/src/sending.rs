//! Decides what a text of the user becomes, and asks before it becomes many messages.

use std::time::Duration;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};

/// The number of messages that go out without a question.
const FEW: usize = 3;
/// The limits of the background part for one text.
const MOST: usize = 500;
const LONGEST: usize = 64 * 1024;
/// The bytes of one message that each network allows.
const MESSAGE: usize = 400;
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

pub fn plan(text: &str) -> Plan {
    let lines: Vec<_> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    let messages = lines.iter().map(|line| line.len().div_ceil(MESSAGE)).sum();
    if messages == 0 {
        return Plan::Nothing;
    }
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
    let mut parts = vec![gettext("Each line becomes a message of its own.")];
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
        assert_eq!(plan(&"a".repeat(70_000)), Plan::TooLong(175));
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
