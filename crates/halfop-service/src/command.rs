//! The commands that a user types in place of a message.

use halfop_link::commands;

/// The effect of the input in the message field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Say(&'a str),
    Act(&'a str),
    Notice {
        to: &'a str,
        text: &'a str,
    },
    Message {
        to: &'a str,
        text: &'a str,
    },
    Join {
        channel: &'a str,
        password: Option<&'a str>,
    },
    /// Leaves the current chat, or the named one.
    Close(Option<&'a str>),
    Nick(&'a str),
    Topic(&'a str),
    /// Without a text, the text is "Away".
    Away(Option<&'a str>),
    Back,
    /// Disconnects from the network, with a text for the others.
    Quit(Option<&'a str>),
    WhoIs(&'a str),
    /// Shows the list of channels, with a search in it.
    List(Option<&'a str>),
    /// Invites a person to the current channel, or to the named one.
    Invite {
        nick: &'a str,
        channel: Option<&'a str>,
    },
    Kick {
        nick: &'a str,
        reason: Option<&'a str>,
    },
    /// Bans a person or a mask, or ends the ban.
    Ban {
        who: &'a str,
        is_set: bool,
    },
    /// Gives a role such as `o` to people, or takes it away.
    Role {
        nicks: &'a str,
        role: char,
        is_set: bool,
    },
    /// Changes the modes of the current channel, or shows them.
    Mode(&'a str),
    /// A line for the server as it is.
    Raw(String),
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
            Self::Unknown(name) => match commands::similar(name) {
                Some(other) => format!("/{name} is not a command. Did you mean /{other}?"),
                None => format!("/{name} is not a command. Start with // to send a slash."),
            },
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
    let option = (!rest.is_empty()).then_some(rest);
    let needed = option.ok_or(Wrong::Incomplete(name));
    let two = || {
        let (one, two) = needed?.split_once(char::is_whitespace).ok_or(Wrong::Incomplete(name))?;
        Ok((one, two.trim_start()))
    };
    let one_or_two = || {
        let (one, two) = needed?.split_once(char::is_whitespace).unzip();
        Ok((one.unwrap_or(rest), two.map(str::trim_start)))
    };
    let role = |role, is_set| needed.map(|nicks| Command::Role { nicks, role, is_set });
    let Some(known) = commands::find(name) else {
        // The server knows best what a command of its own needs.
        return if commands::is_for_server(name) {
            Ok(Command::Raw(format!("{} {rest}", name.to_ascii_uppercase()).trim_end().to_owned()))
        } else {
            Err(Wrong::Unknown(name))
        };
    };
    match known.name {
        "away" => Ok(Command::Away(option)),
        "back" => Ok(Command::Back),
        "ban" => needed.map(|who| Command::Ban { who, is_set: true }),
        "close" => Ok(Command::Close(option)),
        "cs" => needed.map(|text| Command::Message { to: "ChanServ", text }),
        "deop" => role('o', false),
        "devoice" => role('v', false),
        "invite" => one_or_two().map(|(nick, channel)| Command::Invite { nick, channel }),
        "join" => one_or_two().map(|(channel, password)| Command::Join { channel, password }),
        "kick" => one_or_two().map(|(nick, reason)| Command::Kick { nick, reason }),
        "me" => needed.map(Command::Act),
        "mode" => Ok(Command::Mode(rest)),
        "msg" => two().map(|(to, text)| Command::Message { to, text }),
        "nick" => needed.map(Command::Nick),
        "notice" => two().map(|(to, text)| Command::Notice { to, text }),
        "ns" => needed.map(|text| Command::Message { to: "NickServ", text }),
        "op" => role('o', true),
        "quit" => Ok(Command::Quit(option)),
        "raw" => needed.map(|line| Command::Raw(line.to_owned())),
        "topic" => needed.map(Command::Topic),
        "unban" => needed.map(|who| Command::Ban { who, is_set: false }),
        "voice" => role('v', true),
        "whois" => needed.map(Command::WhoIs),
        "list" => Ok(Command::List(option)),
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
        let channel = "#rust";
        assert_eq!(parse("/JOIN #rust"), Ok(Command::Join { channel, password: None }));
        let password = Some("secret");
        assert_eq!(parse("/join #rust  secret"), Ok(Command::Join { channel, password }));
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
    fn each_command_of_the_list_works() {
        for command in &commands::COMMANDS {
            for name in command.others.iter().chain([&command.name]) {
                let text = format!("/{name} one two");
                assert!(!matches!(parse(&text), Err(_) | Ok(Command::Say(_))), "{text}");
            }
        }
        assert_eq!(parse("/away"), Ok(Command::Away(None)));
        assert_eq!(parse("/quit good night"), Ok(Command::Quit(Some("good night"))));
        assert_eq!(
            parse("/kick ben  no spam"),
            Ok(Command::Kick { nick: "ben", reason: Some("no spam") })
        );
        assert_eq!(parse("/kick ben"), Ok(Command::Kick { nick: "ben", reason: None }));
        assert_eq!(
            parse("/ns info ben"),
            Ok(Command::Message { to: "NickServ", text: "info ben" })
        );
        assert_eq!(parse("/mode"), Ok(Command::Mode("")));
    }

    #[test]
    fn a_command_of_the_server_goes_there() {
        assert_eq!(parse("/who #rust"), Ok(Command::Raw("WHO #rust".to_owned())));
        assert_eq!(parse("/motd"), Ok(Command::Raw("MOTD".to_owned())));
        assert_eq!(parse("/quote LIST >100"), Ok(Command::Raw("LIST >100".to_owned())));
    }

    #[test]
    fn a_likely_mistake_names_the_right_command() {
        let text = |text| parse(text).unwrap_err().text();
        assert_eq!(text("/jion #rust"), "/jion is not a command. Did you mean /join?");
        assert_eq!(
            text("/etc/fstab"),
            "/etc/fstab is not a command. Start with // to send a slash."
        );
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
