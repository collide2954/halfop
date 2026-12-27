//! Links such as `irc://irc.libera.chat/#fedora`, which a browser passes on. Any page can have one, so nothing in them is
//! trusted.

use gtk::glib;

/// The goal of a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    /// The port, unless the link has none, or one for connections without encryption.
    pub port: Option<u16>,
    /// A channel with its sign, or a person. It is empty for the network itself.
    pub chat: String,
}

impl Address {
    pub fn read(link: &str) -> Option<Self> {
        let (scheme, rest) = link.split_once("://")?;
        let is_secure = scheme.eq_ignore_ascii_case("ircs");
        if !is_secure && !scheme.eq_ignore_ascii_case("irc") {
            return None;
        }
        let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
        let server = server.rsplit_once('@').map_or(server, |(_, server)| server);
        let is_port =
            |port: &str| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit());
        let (host, port) = match server.rsplit_once(':') {
            Some((host, port)) if is_port(port) => (host, Some(port.parse().ok()?)),
            _ => (server, None),
        };
        let host = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')).unwrap_or(host);
        let is_plain = |port: &u16| !is_secure && (*port == 6667 || (6660..=6669).contains(port));

        let path = path.split('?').next().unwrap_or_default();
        let path = glib::Uri::unescape_string(path, None::<&str>)?;
        let mut parts = path.split(',');
        let name = parts.next().unwrap_or_default();
        let is_person = parts.any(|part| matches!(part, "isnick" | "isuser"));
        let has_sign = name.starts_with(['#', '&', '+', '!']);
        let chat = if name.is_empty() || is_person || has_sign {
            name.to_owned()
        } else {
            format!("#{name}")
        };
        let is_name = |letter: char| letter.is_alphanumeric() || matches!(letter, '-' | '.' | ':');
        let is_wrong = |letter: char| letter.is_control() || letter.is_whitespace();
        if host.is_empty() || !host.chars().all(is_name) || chat.contains(is_wrong) {
            return None;
        }
        Some(Self { host: host.to_owned(), port: port.filter(|port| !is_plain(port)), chat })
    }

    pub fn is_channel(&self) -> bool {
        self.chat.starts_with(['#', '&', '+', '!'])
    }

    /// Whether a server belongs to the network of the link. Networks have several names for their servers, such as
    /// `irc.libera.chat` and `irc.eu.libera.chat`.
    pub fn is_on(&self, server: &str) -> bool {
        let (link, server) = (name(&self.host), name(server));
        let domain = server.split_once('.').map(|(_, domain)| domain);
        let domain = domain.filter(|domain| domain.contains('.') && !is_number(&server));
        link == server
            || domain.is_some_and(|domain| {
                link.strip_suffix(domain).is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
            })
    }

    /// The server as the form for a network has it.
    pub fn server(&self) -> String {
        self.port.map_or_else(|| self.host.clone(), |port| with_port(&self.host, port))
    }
}

/// A server with its port. An address of IPv6 has colons itself, so it gets brackets.
pub fn with_port(host: &str, port: u16) -> String {
    if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") }
}

fn name(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

fn is_number(host: &str) -> bool {
    host.parse::<std::net::IpAddr>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(link: &str) -> Option<(String, String)> {
        Address::read(link).map(|address| (address.server(), address.chat))
    }

    #[test]
    fn links_have_many_forms() {
        for (link, server, chat) in [
            ("irc://irc.libera.chat/#fedora", "irc.libera.chat", "#fedora"),
            ("irc://irc.libera.chat/fedora", "irc.libera.chat", "#fedora"),
            ("IRCS://irc.libera.chat:6697/%23%23rust", "irc.libera.chat:6697", "##rust"),
            ("ircs://irc.oftc.net", "irc.oftc.net", ""),
            ("irc://irc.oftc.net/", "irc.oftc.net", ""),
            ("irc://irc.oftc.net:6667/debian?key", "irc.oftc.net", "#debian"),
            ("irc://irc.oftc.net:7000/debian,needkey", "irc.oftc.net:7000", "#debian"),
            ("irc://ada@irc.oftc.net/ben,isnick", "irc.oftc.net", "ben"),
            ("irc://[::1]:6697/halfop", "[::1]:6697", "#halfop"),
        ] {
            assert_eq!(read(link), Some((server.to_owned(), chat.to_owned())), "{link}");
        }
    }

    #[test]
    fn a_link_cannot_smuggle_a_command() {
        for link in [
            "irc://irc.oftc.net/debian%0D%0AQUIT",
            "irc://irc.oftc.net/debian%20key",
            "irc://irc.oftc.net%0a/debian",
            "irc:///debian",
            "irc://irc.oftc.net:99999/debian",
            "https://irc.oftc.net/debian",
            "irc.oftc.net",
        ] {
            assert_eq!(read(link), None, "{link}");
        }
    }

    #[test]
    fn a_link_finds_the_network_by_its_domain() {
        let is_on = |link: &str, server: &str| {
            Address::read(&format!("irc://{link}/a")).unwrap().is_on(server)
        };
        assert!(is_on("irc.libera.chat", "irc.libera.chat"));
        assert!(is_on("Libera.Chat", "irc.libera.chat."));
        assert!(is_on("irc.eu.libera.chat", "irc.libera.chat"));
        assert!(!is_on("irc.evil-libera.chat", "irc.libera.chat"));
        assert!(!is_on("libera.chat.evil.org", "irc.libera.chat"));
        assert!(!is_on("irc.oftc.net", "irc.libera.chat"));
        assert!(!is_on("example.org", "test.org"), "one label is no domain");
        assert!(!is_on("10.0.0.2", "10.0.0.1"));
        assert!(is_on("10.0.0.1", "10.0.0.1"));
    }
}
