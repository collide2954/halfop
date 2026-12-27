//! What another program wants from Halfop, such as `halfop --open Libera.Chat "#fedora" 42`.

use std::ffi::OsString;

use crate::irc_address::Address;
use crate::model::Place;

/// A chat to open, and the line in it that the user wants to see.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub place: Place,
    pub line: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    /// The window comes to the front, with this chat if there is one.
    Show(Option<Target>),
    /// The window comes to the front and follows a link.
    Follow(Address),
    /// The window comes to the front and says that it cannot read this link.
    Unreadable,
    /// The window comes to the front with the messages that mention the user.
    ShowMentions,
    /// Halfop leaves all networks, without a window.
    GoOffline,
    /// The window and the background part end.
    Quit,
}

/// Reads the arguments after the name of the program.
pub fn read(arguments: &[OsString]) -> Wish {
    match arguments.get(1).and_then(|argument| argument.to_str()) {
        Some("--mentions") => Wish::ShowMentions,
        Some("--offline") => Wish::GoOffline,
        Some("--quit") => Wish::Quit,
        Some(link) if link.contains("://") => {
            Address::read(link).map_or(Wish::Unreadable, Wish::Follow)
        }
        _ => Wish::Show(target(arguments)),
    }
}

fn target(arguments: &[OsString]) -> Option<Target> {
    let mut rest = arguments.iter().skip_while(|argument| *argument != "--open").skip(1);
    let mut text = || rest.next()?.to_str().map(str::to_owned);
    let (network, chat) = (text()?, text()?);
    let line = text().and_then(|line| line.parse().ok());
    Some(Target { place: Place { network, chat }, line })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wish(arguments: &[&str]) -> Wish {
        let arguments: Vec<_> = arguments.iter().map(OsString::from).collect();
        read(&arguments)
    }

    fn target(arguments: &[&str]) -> Option<Target> {
        let Wish::Show(target) = wish(arguments) else { panic!("{arguments:?}") };
        target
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
    fn the_menu_of_the_icon_has_its_own_words() {
        assert_eq!(wish(&["halfop", "--mentions"]), Wish::ShowMentions);
        assert_eq!(wish(&["halfop", "--offline"]), Wish::GoOffline);
        assert_eq!(wish(&["halfop", "--quit"]), Wish::Quit);
        assert_eq!(
            target(&["halfop", "--open", "--quit", "--offline"]).unwrap().place.chat,
            "--offline"
        );
    }

    #[test]
    fn a_link_of_a_browser_names_a_server_and_a_channel() {
        let Wish::Follow(address) = wish(&["halfop", "irc://irc.libera.chat/fedora"]) else {
            panic!("no link")
        };
        assert_eq!((address.host.as_str(), address.chat.as_str()), ("irc.libera.chat", "#fedora"));
        assert_eq!(wish(&["halfop", "irc://irc.libera.chat/a%0Db"]), Wish::Unreadable);
    }

    #[test]
    fn a_start_without_a_chat_only_shows_the_window() {
        for arguments in [&["halfop"][..], &["halfop", "--open"], &["halfop", "--open", "OFTC"]] {
            assert_eq!(target(arguments), None, "{arguments:?}");
        }
    }
}
