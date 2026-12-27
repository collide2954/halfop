//! What another program wants from the window, such as `halfop --open Libera.Chat "#fedora" 42`.

use std::ffi::OsString;

use crate::model::Place;

/// A chat to open, and the line in it that the user wants to see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub place: Place,
    pub line: Option<i64>,
}

/// Reads the arguments after the name of the program. Without a target, the window only comes to the front.
pub fn read(arguments: &[OsString]) -> Option<Target> {
    let mut rest = arguments.iter().skip_while(|argument| *argument != "--open").skip(1);
    let mut text = || rest.next()?.to_str().map(str::to_owned);
    let (network, chat) = (text()?, text()?);
    let line = text().and_then(|line| line.parse().ok());
    Some(Target { place: Place { network, chat }, line })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(arguments: &[&str]) -> Option<Target> {
        let arguments: Vec<_> = arguments.iter().map(OsString::from).collect();
        read(&arguments)
    }

    fn at(chat: &str, line: Option<i64>) -> Target {
        let place = Place { network: "Libera.Chat".to_owned(), chat: chat.to_owned() };
        Target { place, line }
    }

    #[test]
    fn a_notification_names_a_chat_and_a_line() {
        assert_eq!(
            target(&["halfop", "--open", "Libera.Chat", "#gtk", "42"]),
            Some(at("#gtk", Some(42)))
        );
        assert_eq!(target(&["halfop", "--open", "Libera.Chat", "#gtk"]), Some(at("#gtk", None)));
        assert_eq!(
            target(&["halfop", "--open", "Libera.Chat", ""]),
            Some(at("", None)),
            "its page"
        );
        assert_eq!(
            target(&["halfop", "--open", "Libera.Chat", "#gtk", "x"]),
            Some(at("#gtk", None))
        );
    }

    #[test]
    fn a_start_without_a_chat_only_shows_the_window() {
        for arguments in [&["halfop"][..], &["halfop", "--open"], &["halfop", "--open", "OFTC"]] {
            assert_eq!(target(arguments), None, "{arguments:?}");
        }
    }
}
