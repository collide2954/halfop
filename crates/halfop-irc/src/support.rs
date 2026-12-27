//! The features of a server, from its numeric 005.

/// The rule by which two names are the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaseMapping {
    Ascii,
    /// `{}|^` are the small forms of `[]\~`.
    #[default]
    Rfc1459,
    /// As [`CaseMapping::Rfc1459`], without `^` and `~`.
    StrictRfc1459,
}

impl CaseMapping {
    /// The form of a name that is equal for all its spellings.
    pub fn fold(self, name: &str) -> String {
        name.chars()
            .map(|letter| match (letter, self) {
                ('[', Self::Rfc1459 | Self::StrictRfc1459) => '{',
                (']', Self::Rfc1459 | Self::StrictRfc1459) => '}',
                ('\\', Self::Rfc1459 | Self::StrictRfc1459) => '|',
                ('~', Self::Rfc1459) => '^',
                (other, _) => other.to_ascii_lowercase(),
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Support {
    pub network: Option<String>,
    pub case_mapping: CaseMapping,
    /// The characters that start the name of a channel.
    pub channel_types: String,
    /// The modes of members with their signs, from the highest to the lowest.
    pub roles: Vec<(char, char)>,
    /// The modes of a channel that always have a parameter, lists included.
    pub modes_with_param: String,
    /// The modes of a channel that have a parameter only when they are set.
    pub modes_with_param_when_set: String,
    /// The most channels in one `JOIN`.
    pub most_joins: usize,
    /// The most people on the list of `MONITOR`, or zero without this extension.
    pub(crate) most_watched: usize,
    /// What starts a ban that is no address, and the letters of these bans.
    pub(crate) extended_bans: Option<(String, String)>,
    /// The name of the ban for an account.
    pub(crate) account_ban: Option<String>,
    /// The tags of clients that the server does not pass on, such as `*` for all of them.
    pub(crate) denied_tags: Vec<String>,
    /// The length of a line in bytes, with its line break and without its tags.
    pub line_length: usize,
    /// A long list of channels does not end the connection.
    pub(crate) has_safe_list: bool,
    /// The list of channels can leave out those with few members.
    pub(crate) lists_by_members: bool,
}

impl Default for Support {
    fn default() -> Self {
        Self {
            network: None,
            case_mapping: CaseMapping::default(),
            channel_types: "#&".to_owned(),
            roles: vec![('o', '@'), ('v', '+')],
            modes_with_param: "beIk".to_owned(),
            modes_with_param_when_set: "l".to_owned(),
            most_joins: usize::MAX,
            most_watched: 0,
            extended_bans: None,
            account_ban: None,
            denied_tags: Vec::new(),
            line_length: 512,
            has_safe_list: false,
            lists_by_members: false,
        }
    }
}

impl Support {
    /// Reads the tokens of one line 005, without the nick and the closing text.
    pub fn read<'a>(&mut self, tokens: impl IntoIterator<Item = &'a str>) {
        for token in tokens {
            let (key, value) = token.split_once('=').unwrap_or((token, ""));
            match key {
                "NETWORK" if !value.is_empty() => self.network = Some(value.replace("\\x20", " ")),
                "CASEMAPPING" => {
                    self.case_mapping = match value {
                        "ascii" => CaseMapping::Ascii,
                        "rfc1459-strict" => CaseMapping::StrictRfc1459,
                        _ => CaseMapping::Rfc1459,
                    }
                }
                "CHANTYPES" => value.clone_into(&mut self.channel_types),
                "PREFIX" => {
                    if let Some((modes, signs)) =
                        value.strip_prefix('(').and_then(|value| value.split_once(')'))
                    {
                        self.roles = modes.chars().zip(signs.chars()).collect();
                    }
                }
                "CHANMODES" => {
                    let mut groups = value.split(',');
                    let lists = groups.next().unwrap_or_default();
                    let always = groups.next().unwrap_or_default();
                    self.modes_with_param = format!("{lists}{always}");
                    groups
                        .next()
                        .unwrap_or_default()
                        .clone_into(&mut self.modes_with_param_when_set);
                }
                "TARGMAX" => {
                    let most = value.split(',').find_map(|limit| limit.strip_prefix("JOIN:"));
                    self.most_joins =
                        most.and_then(|most| most.parse().ok()).unwrap_or(usize::MAX).max(1);
                }
                // Without a number, there is no limit.
                "MONITOR" => self.most_watched = value.parse().unwrap_or(usize::MAX),
                "EXTBAN" => {
                    self.extended_bans = value
                        .split_once(',')
                        .map(|(start, types)| (start.to_owned(), types.to_owned()));
                }
                "ACCOUNTEXTBAN" => {
                    self.account_ban = value.split(',').next().map(str::to_owned);
                }
                "CLIENTTAGDENY" => {
                    self.denied_tags = value.split(',').map(str::to_owned).collect();
                }
                "SAFELIST" => self.has_safe_list = true,
                "ELIST" => self.lists_by_members = value.contains(['U', 'u']),
                "LINELEN" => {
                    if let Ok(length) = value.parse::<usize>() {
                        self.line_length = length.clamp(512, 16_384);
                    }
                }
                _ => {}
            }
        }
    }

    /// The mask of a ban for an account, if the server knows such a ban.
    pub fn account_mask(&self, account: &str) -> Option<String> {
        let (start, types) = self.extended_bans.as_ref()?;
        let name = match &self.account_ban {
            Some(name) => name,
            // The servers with one of these signs all use this letter for accounts.
            None if ["$", "~"].contains(&start.as_str()) && types.contains('a') => "a",
            None => return None,
        };
        Some(format!("{start}{name}:{account}"))
    }

    pub fn is_channel(&self, name: &str) -> bool {
        name.starts_with(|first| self.channel_types.contains(first))
    }

    /// Whether a channel can have this name at all. A server can send anything.
    pub fn is_valid_channel(&self, name: &str) -> bool {
        self.is_channel(name)
            && name.len() <= 200
            && !name.contains(|letter: char| letter == ',' || letter == ' ' || letter.is_control())
    }

    /// The form of a name that is equal for all its spellings.
    pub fn fold(&self, name: &str) -> String {
        self.case_mapping.fold(name)
    }

    pub fn is_same(&self, one: &str, other: &str) -> bool {
        self.fold(one) == self.fold(other)
    }

    /// Splits a nick of the list of members into its signs and its name.
    pub fn split_signs<'a>(&self, nick: &'a str) -> (&'a str, &'a str) {
        let is_sign = |letter: char| self.roles.iter().any(|(_, sign)| *sign == letter);
        nick.split_at(nick.find(|letter| !is_sign(letter)).unwrap_or(nick.len()))
    }

    pub fn sign(&self, mode: char) -> Option<char> {
        self.roles.iter().find(|(role, _)| *role == mode).map(|(_, sign)| *sign)
    }

    /// The place of a member in the list. The highest role is 0.
    pub fn rank(&self, signs: &str) -> usize {
        self.roles.iter().position(|(_, sign)| signs.contains(*sign)).unwrap_or(self.roles.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_describes_itself() {
        let mut support = Support::default();
        support.read([
            "NETWORK=Libera.Chat",
            "CASEMAPPING=ascii",
            "PREFIX=(qaohv)~&@%+",
            "CHANMODES=eIbq,k,flj,CFLMPQ",
            "CHANTYPES=#",
            "TARGMAX=NAMES:1,JOIN:4,WHOIS:",
            "UNKNOWN",
        ]);
        assert_eq!(support.network.as_deref(), Some("Libera.Chat"));
        assert_eq!(support.split_signs("@%ada"), ("@%", "ada"));
        assert_eq!(support.most_joins, 4);
        support.read(["TARGMAX=JOIN:,KICK:1"]);
        assert_eq!(support.most_joins, usize::MAX);
        assert_eq!(support.split_signs("ada"), ("", "ada"));
        assert_eq!(support.rank("%"), 3);
        assert_eq!(support.rank(""), 5);
        assert_eq!(support.modes_with_param, "eIbqk");
        assert_eq!(support.modes_with_param_when_set, "flj");
        assert!(support.is_channel("#rust") && !support.is_channel("&rust"));
    }

    #[test]
    fn a_server_names_its_ban_for_accounts() {
        let mask = |tokens: &[&str]| {
            let mut support = Support::default();
            support.read(tokens.iter().copied());
            support.account_mask("ben")
        };
        for (tokens, wanted) in [
            (&["EXTBAN=$,ajrxz"][..], "$a:ben"),
            (&["ACCOUNTEXTBAN=R", "EXTBAN=$,ARar"], "$R:ben"),
            (&["EXTBAN=~,a", "ACCOUNTEXTBAN=a,account"], "~a:ben"),
            (&["EXTBAN=,ACR", "ACCOUNTEXTBAN=R"], "R:ben"),
        ] {
            assert_eq!(mask(tokens).as_deref(), Some(wanted));
        }
        for tokens in [&[][..], &["EXTBAN=,ACRa"], &["EXTBAN=$,jr"], &["ACCOUNTEXTBAN=R"]] {
            assert_eq!(mask(tokens), None, "{tokens:?}");
        }
    }

    #[test]
    fn a_channel_needs_a_sign_and_a_short_name() {
        let support = Support::default();
        assert!(support.is_valid_channel("#rust") && support.is_valid_channel("&é"));
        for name in ["rust", "", "#a b", "#a,b", "#a\u{7}"] {
            assert!(!support.is_valid_channel(name), "{name}");
        }
        assert!(!support.is_valid_channel(&format!("#{}", "a".repeat(300))));
    }

    #[test]
    fn brackets_have_two_forms_on_old_servers() {
        let mut support = Support::default();
        assert!(support.is_same("Ada[x]~", "ada{x}^"));
        support.read(["CASEMAPPING=rfc1459-strict"]);
        assert!(support.is_same("Ada[x]", "ada{x}") && !support.is_same("a~", "a^"));
        support.read(["CASEMAPPING=ascii"]);
        assert!(support.is_same("Ada", "ada") && !support.is_same("a[", "a{"));
    }
}
