//! The programs of a network that manage nicks and channels.

use crate::message::Message;

/// Networks reserve these nicks, so no person has one of them.
const NAMES: [&str; 12] = [
    "alis",
    "botserv",
    "chanserv",
    "groupserv",
    "helpserv",
    "hostserv",
    "infoserv",
    "memoserv",
    "nickserv",
    "operserv",
    "saslserv",
    "statserv",
];

/// Whether a nick belongs to a service of the network.
pub fn is_service(nick: &str) -> bool {
    NAMES.iter().any(|name| name.eq_ignore_ascii_case(nick))
}

/// Whether a service wrote the message. Most networks give the services a host of their own.
pub fn is_from_service(message: &Message) -> bool {
    let host = message.source.as_ref().and_then(|source| source.host.as_deref());
    is_service(message.from()) || host.is_some_and(|host| host.starts_with("services."))
}
