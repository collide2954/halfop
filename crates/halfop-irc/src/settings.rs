/// The identity of a client on a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub nick: String,
    /// The nick for a server where the first one is in use.
    pub second_nick: Option<String>,
    pub real_name: Option<String>,
    pub login: Option<Login>,
    /// The login goes to `NickServ` if the server offers no SASL. This is only safe on a network that
    /// keeps this nick for its services.
    pub uses_nickserv: bool,
    /// The channels to join after each connection.
    pub channels: Vec<String>,
    /// The answer to a question for the version of the client.
    pub version: Option<String>,
}

impl Settings {
    pub fn new(nick: impl Into<String>) -> Self {
        Self {
            nick: nick.into(),
            second_nick: None,
            real_name: None,
            login: None,
            uses_nickserv: false,
            channels: Vec::new(),
            version: None,
        }
    }
}

/// The password of a channel. Its debug text hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct Key(pub String);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub account: String,
    pub password: String,
}

/// Leaves the password out, so that it never reaches a log.
impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Login").field("account", &self.account).finish_non_exhaustive()
    }
}
