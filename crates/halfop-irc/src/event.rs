use jiff::Timestamp;

use crate::{ListEnd, Listed, Person, Typing};

/// A change that a program shows or stores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The server accepted the client under this nick.
    Online {
        nick: String,
    },
    /// The client has another nick.
    Nick {
        nick: String,
    },
    /// The name of the network, from the server.
    Network {
        name: String,
    },
    /// The rule for equal names is another one than before.
    CaseMapping,
    /// The client is in a channel.
    Joined {
        channel: String,
    },
    /// The client left a channel or was removed from it.
    Left {
        channel: String,
    },
    /// The server lets the user into another channel than the wanted one.
    Forwarded {
        from: String,
        to: String,
    },
    Topic {
        channel: String,
        topic: String,
    },
    /// The members of a channel changed.
    Members {
        channel: String,
    },
    /// Something to read in a chat. A chat is a channel or a person.
    Line {
        chat: String,
        line: Line,
    },
    /// The sender or an operator deleted a message with this ID for everyone.
    Deleted {
        chat: String,
        id: String,
        by: String,
    },
    /// Someone in a channel of the user has another nick.
    Renamed {
        from: String,
        to: String,
    },
    /// Someone from [`crate::Client::watch`] is online, or no longer. It also comes for each of them at
    /// the start, and for anybody whom a message did not reach.
    Presence {
        nick: String,
        is_online: bool,
    },
    /// Someone in a channel of the user has left the network.
    Gone {
        nick: String,
    },
    /// Someone writes a message in a chat, or no longer.
    Typing {
        chat: String,
        nick: String,
        typing: Typing,
    },
    /// The server has this message of the user, with the ID that it gave.
    Sent {
        ticket: i64,
        id: Option<String>,
    },
    NotSent {
        ticket: i64,
        failure: Failure,
    },
    /// A notice from the server that belongs to none of the chats.
    Server {
        text: String,
    },
    /// A text with a number from the server. It answers a command, or it is a part of the greeting.
    Answer {
        text: String,
    },
    /// A part of the list of all channels.
    Listed {
        channels: Vec<Listed>,
    },
    ListEnd {
        end: ListEnd,
    },
    /// The answer to a question about a person.
    Person(Person),
    /// The name of the program that a person uses, from that program.
    Program {
        nick: String,
        text: String,
    },
    /// The server takes only encrypted connections, on this port. The connection without encryption ends.
    MustEncrypt {
        port: u16,
    },
    /// The server takes only encrypted connections for this time. Zero ends an earlier rule.
    OnlyEncrypted {
        seconds: u64,
    },
    /// The server refused an action in a chat.
    Refused {
        code: u16,
        chat: String,
        text: String,
    },
    /// The server refused each nick, so the client gave up.
    NickRefused {
        nick: String,
        text: String,
    },
    /// The network does not want the user. Another attempt makes it worse.
    Banned {
        text: String,
    },
    /// The server refused the login. Another attempt needs other settings.
    LoginRefused {
        /// Without a number, the server offers no login, or a service answered.
        code: Option<u16>,
        text: String,
    },
    /// A service confirmed the login after the client was online.
    LoggedIn,
    /// The service for logins does not answer. The client joins no channels until the answer comes or
    /// the user decides, because others could see the address of the user there.
    LoginUnanswered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub time: Timestamp,
    /// The ID that the server gave the message.
    pub id: Option<String>,
    pub nick: String,
    pub account: Option<String>,
    /// The name of the login on their computer, and the host.
    pub address: Option<String>,
    pub kind: Kind,
    pub text: String,
    /// The user of the client wrote it.
    pub is_own: bool,
    /// The server sent it from its history.
    pub is_old: bool,
    /// It comes from a service of the network, or goes to one.
    pub is_service: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Message,
    /// A line in the form "Ada waves".
    Action,
    Notice,
    Join,
    /// The text is the reason.
    Leave,
    /// The text is the reason.
    Quit,
    /// The text is the new nick.
    Nick,
    /// The text is the reason.
    Kick {
        who: String,
    },
    /// The text has the modes with their parameters.
    Mode,
    /// The text is the topic.
    Topic,
    /// Someone offers the user a file over a direct connection (`DCC`). The text is its name.
    File,
}

/// Why a message of the user has no answer from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The message never went out.
    Unsent,
    /// The message went out, and nobody knows whether it arrived.
    Unconfirmed,
    /// The server refused the message, with this reason.
    Refused(String),
}
