use std::collections::BTreeMap;

use crate::Support;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub name: String,
    pub topic: String,
    /// The members by the folded form of their nick.
    pub(crate) members: BTreeMap<String, Member>,
    /// The list of members is complete, so the next one replaces it.
    pub(crate) has_all_members: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub nick: String,
    /// The signs of the roles, such as `@+`, from the highest to the lowest.
    pub signs: String,
    pub account: Option<String>,
    /// The host as others see it, once the server has named it.
    pub host: Option<String>,
    pub is_away: bool,
}

impl Channel {
    pub(crate) fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            topic: String::new(),
            members: BTreeMap::new(),
            has_all_members: false,
        }
    }

    pub fn has(&self, nick: &str, support: &Support) -> bool {
        self.members.contains_key(&support.fold(nick))
    }

    /// The members by role and then by name.
    pub fn members(&self, support: &Support) -> Vec<&Member> {
        let mut members: Vec<_> = self.members.iter().collect();
        members.sort_by_key(|(folded, member)| (support.rank(&member.signs), folded.as_str()));
        members.into_iter().map(|(_, member)| member).collect()
    }
}

impl Member {
    pub(crate) fn new(nick: &str) -> Self {
        Self {
            nick: nick.to_owned(),
            signs: String::new(),
            account: None,
            host: None,
            is_away: false,
        }
    }

    pub(crate) fn set_role(&mut self, support: &Support, sign: char, is_set: bool) {
        self.signs.retain(|other| other != sign);
        if is_set {
            self.signs.push(sign);
            let place = |sign: &char| support.roles.iter().position(|(_, other)| other == sign);
            let mut signs: Vec<char> = self.signs.chars().collect();
            signs.sort_by_key(place);
            self.signs = signs.into_iter().collect();
        }
    }
}
