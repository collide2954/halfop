//! The texts that the user wrote and did not send, one for each chat.

use std::collections::BTreeMap;

use halfop_link::{Network, Notice};
use serde::{Deserialize, Serialize, Serializer};

use crate::model::{Pane, Place};

/// The text for each chat, below its network.
type Texts = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "Texts")]
pub struct Drafts {
    texts: Texts,
    /// The chat of the text in the field of each pane.
    current: [Option<Place>; 2],
}

impl From<Texts> for Drafts {
    fn from(texts: Texts) -> Self {
        Self { texts, current: [None, None] }
    }
}

impl Drafts {
    pub fn of(&self, place: &Place) -> &str {
        let chats = self.texts.get(&place.network);
        chats.and_then(|chats| chats.get(&place.chat)).map_or("", |text| text)
    }

    pub fn has(&self, network: &str, chat: &str) -> bool {
        self.texts.get(network).is_some_and(|chats| chats.contains_key(chat))
    }

    pub fn is_current(&self, pane: Pane, place: &Place) -> bool {
        self.current[pane as usize].as_ref() == Some(place)
    }

    /// Says for which chat the text in a field is. Without a chat, [`Self::keep`] does nothing.
    pub fn set_current(&mut self, pane: Pane, place: Option<&Place>) {
        self.current[pane as usize] = place.cloned();
    }

    /// Takes the text of a field as the draft of its chat, and returns the chat if that changed the draft.
    pub fn keep(&mut self, pane: Pane, text: &str) -> Option<Place> {
        let place = self.current[pane as usize].clone()?;
        self.set(&place, text).then_some(place)
    }

    /// Replaces a draft, and says whether that changed it. A text without letters is no draft.
    pub fn set(&mut self, place: &Place, text: &str) -> bool {
        if text.trim().is_empty() {
            return self.remove(place);
        }
        if self.of(place) == text {
            return false;
        }
        let chats = self.texts.entry(place.network.clone()).or_default();
        chats.insert(place.chat.clone(), text.to_owned());
        true
    }

    fn remove(&mut self, place: &Place) -> bool {
        let Some(chats) = self.texts.get_mut(&place.network) else { return false };
        let is_removed = chats.remove(&place.chat).is_some();
        if chats.is_empty() {
            self.texts.remove(&place.network);
        }
        is_removed
    }

    /// Gives a network another name, and says whether it had drafts.
    pub fn rename(&mut self, old: &str, new: &str) -> bool {
        for place in self.current.iter_mut().flatten().filter(|place| place.network == old) {
            new.clone_into(&mut place.network);
        }
        let Some(chats) = self.texts.remove(old) else { return false };
        self.texts.entry(new.to_owned()).or_default().extend(chats);
        true
    }

    /// Forgets the draft of a chat that closes, and those of a removed network.
    ///
    /// A server can also say that two names are the same channel. The second one closes then, and its draft moves.
    pub fn follow(&mut self, notice: &Notice, networks: &[Network]) -> bool {
        match notice {
            Notice::ChatClosed { network, chat } => {
                let place = Place { network: network.clone(), chat: chat.clone() };
                for current in &mut self.current {
                    current.take_if(|current| *current == place);
                }
                let draft = self.of(&place).to_owned();
                if !draft.is_empty()
                    && let Some(twin) = twin(&place, networks)
                {
                    let text = join(&draft, self.of(&twin));
                    self.set(&twin, &text);
                }
                self.remove(&place)
            }
            Notice::NetworkRemoved { network } => {
                for current in &mut self.current {
                    current.take_if(|current| current.network == *network);
                }
                self.texts.remove(network).is_some()
            }
            _ => false,
        }
    }
}

/// Another chat whose name differs only in letters that a server can treat as equal.
fn twin(place: &Place, networks: &[Network]) -> Option<Place> {
    let fold = |name: &str| {
        let same = |letter: char| match letter {
            '[' => '{',
            ']' => '}',
            '\\' => '|',
            '~' => '^',
            _ => letter,
        };
        name.to_lowercase().chars().map(same).collect::<String>()
    };
    let network = networks.iter().find(|network| network.name == place.network)?;
    let mut chats = network.chats.iter().filter(|chat| chat.name != place.chat);
    let chat = chats.find(|chat| fold(&chat.name) == fold(&place.chat))?;
    Some(Place { network: place.network.clone(), chat: chat.name.clone() })
}

/// A text that was not sent, above what the user wrote since then.
pub fn join(returned: &str, draft: &str) -> String {
    if draft.trim().is_empty() { returned.to_owned() } else { format!("{returned}\n{draft}") }
}

/// Only the memory of the window has a draft with a password. The file never gets it.
impl Serialize for Drafts {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let networks = self.texts.iter().map(|(network, chats)| {
            let chats = chats.iter().filter(|(chat, text)| !can_have_password(chat, text));
            (network, chats.collect::<BTreeMap<_, _>>())
        });
        serializer.collect_map(networks.filter(|(_, chats)| !chats.is_empty()))
    }
}

fn can_have_password(chat: &str, text: &str) -> bool {
    let is_secret = |line: &str| {
        let Some(command) = line.trim_start().strip_prefix('/') else { return false };
        let mut words = command.split_whitespace();
        match words.next().unwrap_or_default().to_ascii_lowercase().as_str() {
            "msg" | "query" | "notice" => {
                words.next().is_some_and(|names| names.split(',').any(is_service))
            }
            // Halfop does not know all of these, but a user of another client can type them.
            "ns" | "nickserv" | "cs" | "chanserv" | "identify" | "login" | "pass" | "oper"
            | "quote" | "raw" | "register" | "verify" => true,
            _ => false,
        }
    };
    is_service(chat) || text.lines().any(is_secret)
}

/// Whether a nick belongs to a program of the network that knows accounts. `Q` and `X` are those of `QuakeNet` and
/// `Undernet`, and an address with `@` reaches only such a program.
fn is_service(nick: &str) -> bool {
    let nick = nick.to_ascii_lowercase();
    nick.ends_with("serv") || nick.contains('@') || ["q", "x"].contains(&nick.as_str())
}

#[cfg(test)]
mod tests {
    use halfop_link::{Chat, State};

    use super::*;

    fn place(chat: &str) -> Place {
        Place { network: "Test".to_owned(), chat: chat.to_owned() }
    }

    #[test]
    fn each_chat_has_its_own_draft() {
        let mut drafts = Drafts::default();
        assert!(drafts.set(&place("#fedora"), "a private word"));
        assert!(!drafts.set(&place("#fedora"), "a private word"), "nothing changed");
        assert_eq!(drafts.of(&place("#gtk")), "");
        assert_eq!(drafts.of(&place("#fedora")), "a private word");
        let elsewhere = Place { network: "Other".to_owned(), ..place("#fedora") };
        assert_eq!(drafts.of(&elsewhere), "");
        assert!(drafts.has("Test", "#fedora") && !drafts.has("Test", "#gtk"));
    }

    #[test]
    fn a_sent_or_an_empty_text_is_no_draft() {
        let mut drafts = Drafts::default();
        assert_eq!(drafts.keep(Pane::Chat, "a word"), None, "the field has no chat yet");
        drafts.set_current(Pane::Chat, Some(&place("#fedora")));
        assert_eq!(drafts.keep(Pane::Chat, "a word"), Some(place("#fedora")));
        assert_eq!(drafts.keep(Pane::Chat, "a word"), None);
        assert_eq!(drafts.of(&place("#fedora")), "a word");
        assert!(drafts.keep(Pane::Chat, " \n").is_some());
        assert!(!drafts.has("Test", "#fedora") && drafts.texts.is_empty());
    }

    #[test]
    fn a_chat_has_the_same_draft_in_the_card() {
        let mut drafts = Drafts::default();
        drafts.set_current(Pane::Chat, Some(&place("#fedora")));
        drafts.set_current(Pane::Peek, Some(&place("#gtk")));
        drafts.keep(Pane::Chat, "one");
        drafts.keep(Pane::Peek, "two");
        assert_eq!((drafts.of(&place("#fedora")), drafts.of(&place("#gtk"))), ("one", "two"));
        drafts.set_current(Pane::Peek, Some(&place("#fedora")));
        drafts.keep(Pane::Peek, "one and more");
        assert!(drafts.is_current(Pane::Chat, &place("#fedora")));
        assert_eq!(drafts.of(&place("#fedora")), "one and more");
    }

    #[test]
    fn a_closed_chat_loses_its_draft() {
        let mut drafts = Drafts::default();
        drafts.set(&place("#gtk"), "one");
        drafts.set(&place("#rust"), "two");
        drafts.set_current(Pane::Chat, Some(&place("#fedora")));
        drafts.keep(Pane::Chat, "three");
        let closed =
            |chat: &str| Notice::ChatClosed { network: "Test".to_owned(), chat: chat.to_owned() };
        assert!(drafts.follow(&closed("#gtk"), &[]) && !drafts.follow(&closed("#gtk"), &[]));
        assert!(drafts.follow(&closed("#fedora"), &[]));
        assert_eq!(
            drafts.keep(Pane::Chat, "three"),
            None,
            "the text in the field belongs to no chat"
        );
        assert!(drafts.has("Test", "#rust"));
        assert!(drafts.follow(&Notice::NetworkRemoved { network: "Test".to_owned() }, &[]));
        assert!(drafts.texts.is_empty());
    }

    #[test]
    fn a_second_name_of_a_channel_gives_its_draft_to_the_first() {
        let chat = |name: &str| Chat {
            name: name.to_owned(),
            is_channel: true,
            is_joined: true,
            ..Chat::default()
        };
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: vec![chat("#rust"), chat("#a{b}"), chat("#A[b]")],
        };
        let mut drafts = Drafts::default();
        drafts.set_current(Pane::Peek, Some(&place("#A[b]")));
        drafts.keep(Pane::Peek, "a word");
        let closed = Notice::ChatClosed { network: "Test".to_owned(), chat: "#A[b]".to_owned() };
        assert!(drafts.follow(&closed, &[network]));
        assert_eq!(drafts.of(&place("#a{b}")), "a word");
        assert!(!drafts.has("Test", "#A[b]") && !drafts.has("Test", "#rust"));
    }

    #[test]
    fn a_returned_text_is_above_the_new_one() {
        assert_eq!(join("lost", ""), "lost");
        assert_eq!(join("lost", "new"), "lost\nnew");
    }

    #[test]
    fn a_password_never_reaches_the_disk() {
        let is_stored = |chat: &str, text: &str| {
            let mut drafts = Drafts::default();
            drafts.set(&place(chat), text);
            let json = serde_json::to_string(&drafts).unwrap();
            let read: Drafts = serde_json::from_str(&json).unwrap();
            assert_eq!(drafts.of(&place(chat)), text, "the window still has it");
            assert_eq!(json.contains("hunter2"), read == drafts, "{json}");
            read == drafts
        };
        for text in [
            "/msg NickServ IDENTIFY hunter2",
            "/MSG nickserv identify hunter2",
            "  /query NickServ identify hunter2",
            "/msg NickServ@services.example identify hunter2",
            "/msg Q@CServe.example AUTH ada hunter2",
            "/msg ben,NickServ hunter2",
            "hello\n/msg NickServ identify hunter2",
            "/ns identify hunter2",
            "/quote PASS hunter2",
        ] {
            assert!(!is_stored("#fedora", text), "{text}");
        }
        assert!(!is_stored("NickServ", "identify hunter2"));
        for text in ["/msg ben hunter2", "/me has hunter2", "hunter2", "//msg NickServ hunter2"] {
            assert!(is_stored("#fedora", text), "{text}");
        }
    }
}
