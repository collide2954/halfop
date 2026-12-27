//! The commands that a user types in place of a message. The window lists them, and the background part runs them.

/// Where a command makes sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Also on the page of a network.
    Everywhere,
    /// In a channel or with one person.
    Chat,
    Channel,
    /// In a channel in which the user has a role with rights.
    Moderation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub name: &'static str,
    /// The names of the same command in other programs.
    pub others: &'static [&'static str],
    pub scope: Scope,
}

const fn command(name: &'static str, others: &'static [&'static str], scope: Scope) -> Command {
    Command { name, others, scope }
}

/// The commands of Halfop by their name.
pub const COMMANDS: [Command; 24] = [
    command("away", &[], Scope::Everywhere),
    command("back", &[], Scope::Everywhere),
    command("ban", &[], Scope::Moderation),
    command("close", &["part", "leave"], Scope::Chat),
    command("cs", &["chanserv"], Scope::Everywhere),
    command("deop", &[], Scope::Moderation),
    command("devoice", &[], Scope::Moderation),
    command("invite", &[], Scope::Channel),
    command("join", &["j"], Scope::Everywhere),
    command("kick", &[], Scope::Moderation),
    command("list", &["channels"], Scope::Everywhere),
    command("me", &[], Scope::Chat),
    command("mode", &[], Scope::Moderation),
    command("msg", &["query", "privmsg"], Scope::Everywhere),
    command("nick", &[], Scope::Everywhere),
    command("notice", &[], Scope::Everywhere),
    command("ns", &["nickserv"], Scope::Everywhere),
    command("op", &[], Scope::Moderation),
    command("quit", &["disconnect"], Scope::Everywhere),
    command("raw", &["quote"], Scope::Everywhere),
    command("topic", &[], Scope::Channel),
    command("unban", &[], Scope::Moderation),
    command("voice", &[], Scope::Moderation),
    command("whois", &["wi"], Scope::Everywhere),
];

/// The commands of servers for which Halfop has no function. Some of them are only for the people who run a network.
const FOR_SERVERS: [&str; 60] = [
    "accept", "admin", "cnotice", "connect", "cprivmsg", "dccallow", "die", "dline", "etrace",
    "gline", "globops", "help", "helpop", "info", "ison", "kill", "kline", "knock", "links",
    "locops", "lusers", "map", "metadata", "monitor", "motd", "names", "oper", "operwall",
    "redact", "register", "rehash", "remove", "restart", "resv", "rules", "sajoin", "samode",
    "sanick", "sapart", "setname", "shun", "silence", "squit", "stats", "time", "trace", "undline",
    "ungline", "unkline", "unresv", "unxline", "userhost", "userip", "verify", "version",
    "wallops", "watch", "who", "whowas", "xline",
];

/// The command with a name of any program.
pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| {
        let mut names = command.others.iter().chain([&command.name]);
        names.any(|other| other.eq_ignore_ascii_case(name))
    })
}

/// Whether a server knows a command that Halfop does not have.
pub fn is_for_server(name: &str) -> bool {
    FOR_SERVERS.iter().any(|other| other.eq_ignore_ascii_case(name))
}

/// The command that a user most likely meant with a wrong name.
pub fn similar(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    let own = || COMMANDS.iter().flat_map(|command| command.others.iter().chain([&command.name]));
    // Two wrong letters in a short word leave too little of it.
    let most = match name.chars().count() {
        0 | 1 => return None,
        2 => 0,
        3..=5 => 1,
        _ => 2,
    };
    if let Some(longer) = own().find(|other| other.starts_with(&name)) {
        return Some(longer);
    }
    let known = own().chain(&FOR_SERVERS).filter(|other| other.len() > 1);
    let distances = known.map(|other| (distance(&name, other), *other));
    let near = distances.filter(|(distance, _)| *distance <= most);
    // The commands of Halfop come first, so they win between equal ones.
    near.min_by_key(|(distance, _)| *distance).map(|(_, other)| other)
}

/// The number of letters that are wrong, missing, too much, or in the wrong order.
fn distance(one: &str, other: &str) -> usize {
    let (one, other): (Vec<_>, Vec<_>) = (one.chars().collect(), other.chars().collect());
    let mut rows = vec![vec![0; other.len() + 1]; one.len() + 1];
    for (y, row) in rows.iter_mut().enumerate() {
        row[0] = y;
    }
    for (x, place) in rows[0].iter_mut().enumerate() {
        *place = x;
    }
    for y in 1..=one.len() {
        for x in 1..=other.len() {
            let is_wrong = usize::from(one[y - 1] != other[x - 1]);
            let mut least =
                (rows[y - 1][x - 1] + is_wrong).min(rows[y - 1][x] + 1).min(rows[y][x - 1] + 1);
            if y > 1 && x > 1 && one[y - 1] == other[x - 2] && one[y - 2] == other[x - 1] {
                least = least.min(rows[y - 2][x - 2] + 1);
            }
            rows[y][x] = least;
        }
    }
    rows[one.len()][other.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_name_stands_for_one_command() {
        let own = COMMANDS.iter().flat_map(|command| command.others.iter().chain([&command.name]));
        let mut names: Vec<_> = own.chain(&FOR_SERVERS).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        assert_eq!(find("LEAVE").unwrap().name, "close");
        assert!(find("links").is_none() && is_for_server("LINKS"));
    }

    #[test]
    fn a_likely_mistake_has_a_right_command() {
        for (name, wanted) in [
            ("jion", "join"),
            ("JION", "join"),
            ("joinn", "join"),
            ("tpoic", "topic"),
            ("mgs", "msg"),
            ("quti", "quit"),
            ("mee", "me"),
            ("to", "topic"),
            ("whios", "whois"),
            ("disconect", "disconnect"),
            ("whowsa", "whowas"),
        ] {
            assert_eq!(similar(name), Some(wanted), "{name}");
        }
        for name in ["xy", "etc/fstab", "home", "usr", "ignore", "server"] {
            assert_eq!(similar(name), None, "{name}");
        }
    }
}
