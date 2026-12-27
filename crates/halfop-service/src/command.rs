//! The commands that a user types in place of a message.

/// The effect of the input in the message field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Say(&'a str),
    Act(&'a str),
    Join(&'a str),
    /// Leaves the current chat, or the named one.
    Close(Option<&'a str>),
    Nick(&'a str),
    Topic(&'a str),
    Message {
        to: &'a str,
        text: &'a str,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrong<'a> {
    Unknown(&'a str),
    /// The command needs something after its name.
    Incomplete(&'a str),
}

impl Wrong<'_> {
    pub fn text(self) -> String {
        match self {
            Self::Unknown(name) => {
                format!("/{name} is not a command. Start with // to send a slash.")
            }
            Self::Incomplete(name) => format!("/{name} needs more"),
        }
    }
}

/// A command for a service without its passwords, so the history never has one.
pub fn without_secrets(service: &str, text: &str) -> String {
    const SECRETS: [&str; 14] = [
        "confirm",
        "drop",
        "ghost",
        "group",
        "id",
        "identify",
        "login",
        "password",
        "recover",
        "regain",
        "register",
        "release",
        "setpass",
        "sidentify",
    ];
    // A password can start with the sign of a channel, so only these commands show the word after them.
    const FOR_CHANNELS: [&str; 3] = ["drop", "recover", "register"];
    let is_in =
        |list: &[&str], word: &str| list.iter().any(|other| other.eq_ignore_ascii_case(word));
    let mut words = text.split_whitespace().peekable();
    let mut shown: Vec<&str> = Vec::new();
    while let Some(word) = words.next() {
        shown.push(word);
        // "set password" has the secret word in the second place.
        if shown.len() <= 2 && is_in(&SECRETS, word) {
            if shown.len() == 1
                && service.eq_ignore_ascii_case("chanserv")
                && is_in(&FOR_CHANNELS, word)
            {
                shown.extend(words.next_if(|word| word.starts_with('#')));
            }
            if words.next().is_some() {
                shown.push("…");
            }
            break;
        }
    }
    shown.join(" ")
}

/// Reads the input. A slash before a letter starts a command, and two of them start a message with one.
/// Code such as `// a comment` or `/* a comment */` stays as it is.
pub fn parse(text: &str) -> Result<Command<'_>, Wrong<'_>> {
    let Some(command) = text.strip_prefix('/') else { return Ok(Command::Say(text)) };
    let is_word = |text: &str| text.starts_with(char::is_alphabetic);
    if command.strip_prefix('/').is_some_and(is_word) {
        return Ok(Command::Say(command));
    }
    if !is_word(command) {
        return Ok(Command::Say(text));
    }
    let (name, rest) = command.split_once(char::is_whitespace).unwrap_or((command, ""));
    let rest = rest.trim();
    let needed = if rest.is_empty() { Err(Wrong::Incomplete(name)) } else { Ok(rest) };
    match name.to_ascii_lowercase().as_str() {
        "me" => needed.map(Command::Act),
        "join" | "j" => needed.map(Command::Join),
        "part" | "leave" | "close" => Ok(Command::Close((!rest.is_empty()).then_some(rest))),
        "nick" => needed.map(Command::Nick),
        "topic" => needed.map(Command::Topic),
        "msg" | "query" => {
            let (to, text) =
                needed?.split_once(char::is_whitespace).ok_or(Wrong::Incomplete(name))?;
            Ok(Command::Message { to, text: text.trim_start() })
        }
        _ => Err(Wrong::Unknown(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slash_starts_a_command() {
        assert_eq!(parse("hello /me"), Ok(Command::Say("hello /me")));
        assert_eq!(parse("//etc/fstab"), Ok(Command::Say("/etc/fstab")));
        for code in ["// a comment", "/* a comment */", "/// for a function", "/", "//", "/ 2"] {
            assert_eq!(parse(code), Ok(Command::Say(code)));
        }
        assert_eq!(parse("/me  waves "), Ok(Command::Act("waves")));
        assert_eq!(parse("/JOIN #rust"), Ok(Command::Join("#rust")));
        assert_eq!(parse("/part"), Ok(Command::Close(None)));
        assert_eq!(parse("/msg ben a word"), Ok(Command::Message { to: "ben", text: "a word" }));
    }

    #[test]
    fn a_wrong_command_is_never_sent_as_a_message() {
        assert_eq!(parse("/jion #rust"), Err(Wrong::Unknown("jion")));
        assert_eq!(parse("/etc/fstab"), Err(Wrong::Unknown("etc/fstab")));
        for text in ["/me", "/join ", "/msg", "/msg ben"] {
            assert!(matches!(parse(text), Err(Wrong::Incomplete(_))), "{text}");
        }
    }

    #[test]
    fn a_password_for_a_service_is_never_shown() {
        for (service, text, shown) in [
            ("NickServ", "help register", "help register"),
            ("NickServ", "identify secret", "identify …"),
            ("NickServ", "IDENTIFY #hunter2", "IDENTIFY …"),
            ("NickServ", "IDENTIFY ada secret", "IDENTIFY …"),
            ("NickServ", "set password #secret", "set password …"),
            ("NickServ", "register #secret ada@example.org", "register …"),
            ("ChanServ", "register #rust #secret", "register #rust …"),
            ("chanserv", "register #rust", "register #rust"),
            ("ChanServ", "identify #rust secret", "identify …"),
            ("ChanServ", "op #rust ben", "op #rust ben"),
            ("NickServ", "info  ben", "info ben"),
        ] {
            assert_eq!(without_secrets(service, text), shown);
        }
    }
}
