//! Finds what completes the word at the cursor.

use std::collections::{HashMap, HashSet};

use gettextrs::gettext;
use halfop_link::commands::{self, COMMANDS, Scope};
use halfop_link::{Kind, Line};

use crate::emoji;
use crate::model::{Model, OpenChat, Pane};
use crate::rows::Item;

/// The people who wrote in this time appear without a key, in milliseconds.
const RECENT: i64 = 4 * 60 * 60 * 1000;
/// The number of names or emoji that appear without a key, and of letters that a word needs for that.
const MOST: usize = 5;
const LETTERS: usize = 2;
/// Signs that can stand directly before a name, as in "(ada".
const OPENING: [char; 9] = ['(', '"', '\'', '“', '„', '‘', '‚', '«', '@'];

/// The word that ends at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// The number of letters before it in the whole text.
    pub start: usize,
    pub text: String,
    /// The message starts with it.
    pub is_first: bool,
}

/// Whom the list offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// The list opens by itself, so it has only what the user most likely means.
    Likely,
    /// The user asked for the list.
    Everything,
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    /// What takes the place of the word.
    pub text: String,
    /// What a command does, or the name of an emoji.
    pub note: Option<String>,
    /// Such a person is gray, as in the list of members.
    pub is_away: bool,
}

/// The word at the cursor, if the user is at its end.
pub fn word_at(before: &str, after: &str) -> Option<Word> {
    if after.starts_with(is_nick_letter) {
        return None;
    }
    if before.strip_prefix('/').is_some_and(|name| name.chars().all(char::is_alphabetic)) {
        return Some(Word { start: 0, text: before.to_owned(), is_first: true });
    }
    let chunk = before.rsplit(char::is_whitespace).next().unwrap_or_default();
    let text = chunk.trim_start_matches(OPENING);
    let rest = &before[..before.len() - text.len()];
    let is_first = rest.rsplit('\n').next().is_some_and(|line| line.trim().is_empty());
    let word = Word { start: rest.chars().count(), text: text.to_owned(), is_first };
    if let Some(name) = text.strip_prefix(':') {
        return is_emoji_name(name).then_some(word);
    }
    let name = text.trim_start_matches(is_channel_sign);
    (!text.is_empty() && name.chars().all(is_name_letter)).then_some(word)
}

/// Whether this can be the name of an emoji. In other chats, it ends with a second colon. A smiley such as `:-)` has no
/// letters, and `:P` has only one.
fn is_emoji_name(text: &str) -> bool {
    let name = text.strip_suffix(':').unwrap_or(text);
    name.contains(char::is_alphanumeric)
        && name.chars().all(|letter| letter.is_alphanumeric() || "_-+".contains(letter))
}

const fn is_channel_sign(letter: char) -> bool {
    matches!(letter, '#' | '&')
}

/// Some networks allow letters of each language.
fn is_nick_letter(letter: char) -> bool {
    letter.is_alphanumeric() || "-_[]{}\\|`^".contains(letter)
}

fn is_name_letter(letter: char) -> bool {
    is_nick_letter(letter) || ".+".contains(letter)
}

/// What completes a word in a chat, with the most likely first. `now` is in milliseconds since 1970.
pub fn choices(model: &Model, pane: Pane, word: &Word, reach: Reach, now: i64) -> Vec<Choice> {
    let Some(open) = model.pane(pane) else { return Vec::new() };
    if let Some(typed) = word.text.strip_prefix('/') {
        return command_choices(model, open, typed);
    }
    if let Some(typed) = word.text.strip_prefix(':') {
        return emoji_choices(typed.trim_end_matches(':'), reach);
    }
    let is_channel = word.text.starts_with(is_channel_sign);
    let name = word.text.trim_start_matches(is_channel_sign);
    let least = match reach {
        Reach::Likely => LETTERS,
        Reach::Everything => usize::from(!is_channel),
    };
    if name.chars().count() < least {
        return Vec::new();
    }
    let names = if is_channel { channels(model, open) } else { people(model, open, reach, now) };
    let names = names.into_iter().filter(|other| fits(other, &word.text));
    let is_away =
        |nick: &str| open.members.iter().any(|member| member.is_away && member.nick == nick);
    let choice = |name: String| Choice {
        text: finished(&name, word.is_first && !is_channel),
        is_away: is_away(&name),
        note: None,
        name,
    };
    let most = if reach == Reach::Likely { MOST } else { usize::MAX };
    names.take(most).map(choice).collect()
}

fn emoji_choices(typed: &str, reach: Reach) -> Vec<Choice> {
    let (least, most) = if reach == Reach::Likely { (LETTERS, MOST) } else { (1, usize::MAX) };
    if typed.chars().count() < least {
        return Vec::new();
    }
    let choice = |emoji: &emoji::Emoji| Choice {
        name: emoji.letters.clone(),
        text: format!("{} ", emoji.letters),
        note: Some(emoji.name.clone()),
        is_away: false,
    };
    emoji::find(typed).into_iter().take(most).map(choice).collect()
}

/// The commands that start with the typed letters, or the one that the user most likely meant.
fn command_choices(model: &Model, open: &OpenChat, typed: &str) -> Vec<Choice> {
    let is_channel = model.chat(&open.place).is_some_and(|chat| chat.is_channel);
    let is_shown = |scope| match scope {
        Scope::Everywhere => true,
        Scope::Chat => !open.place.chat.is_empty(),
        Scope::Channel => is_channel,
        Scope::Moderation => is_channel && is_moderator(model, open),
    };
    let choice = |name: &str| {
        let command = commands::find(name).filter(|command| is_shown(command.scope))?;
        let note = explanation(command.name, is_channel);
        let name = format!("/{name}");
        Some(Choice { text: format!("{name} "), note: Some(note), is_away: false, name })
    };
    let typed = typed.to_lowercase();
    // A name of another program appears only when the user types it.
    let names = COMMANDS.iter().filter_map(|command| {
        let mut names = [command.name].into_iter().chain(command.others.iter().copied());
        names.find(|name| name.starts_with(&typed))
    });
    let found: Vec<_> = names.filter_map(choice).collect();
    if found.is_empty() && !commands::is_for_server(&typed) {
        return commands::similar(&typed).and_then(choice).into_iter().collect();
    }
    found
}

/// Whether the role of the user is higher than the right to speak.
fn is_moderator(model: &Model, open: &OpenChat) -> bool {
    let own = model.network(&open.place.network).map_or("", |network| &network.nick);
    let member = open.members.iter().find(|member| fold(&member.nick) == fold(own));
    member.is_some_and(|member| !["", "+"].contains(&member.sign.as_str()))
}

/// What a command does. A phone has space for about 30 letters.
fn explanation(command: &str, is_channel: bool) -> String {
    match command {
        "away" => gettext("Show that you are away"),
        "back" => gettext("Show that you are back"),
        "ban" => gettext("Ban a person"),
        "close" if is_channel => gettext("Leave this channel"),
        "close" => gettext("Close this chat"),
        "cs" => gettext("Write to the channel service"),
        "deop" => gettext("Remove an operator"),
        "devoice" => gettext("Take the voice from a person"),
        "invite" => gettext("Invite a person"),
        "join" => gettext("Join a channel"),
        "kick" => gettext("Remove a person"),
        "list" => gettext("Browse the public channels"),
        "me" => gettext("Describe what you do"),
        "mode" => gettext("Change the channel modes"),
        "msg" => gettext("Write to a person"),
        "nick" => gettext("Change your nick"),
        "notice" => gettext("Send a notice"),
        "ns" => gettext("Write to the nick service"),
        "op" => gettext("Make a person an operator"),
        "quit" => gettext("Disconnect from this network"),
        "raw" => gettext("Send a line to the server"),
        "topic" => gettext("Change the topic"),
        "unban" => gettext("End a ban"),
        "voice" => gettext("Give a person a voice"),
        "whois" => gettext("Show who a person is"),
        _ => String::new(),
    }
}

/// A name with what follows it. A message to a person starts with a colon after the nick, as in other IRC programs.
fn finished(name: &str, is_address: bool) -> String {
    format!("{name}{} ", if is_address { ":" } else { "" })
}

/// Whether a name starts with the typed letters. The signs before its first letter need no typing.
fn fits(name: &str, typed: &str) -> bool {
    let (name, typed) = (name.to_lowercase(), typed.to_lowercase());
    let is_sign = |letter: char| !letter.is_alphanumeric();
    name.starts_with(&typed)
        || !typed.starts_with(is_sign) && name.trim_start_matches(is_sign).starts_with(&typed)
        || typed.starts_with(is_channel_sign)
            && name
                .trim_start_matches(is_channel_sign)
                .starts_with(typed.trim_start_matches(is_channel_sign))
}

/// The channels of the same network, because a name means another channel elsewhere.
fn channels(model: &Model, open: &OpenChat) -> Vec<String> {
    let network = model.network(&open.place.network);
    let chats = network.into_iter().flat_map(|network| &network.chats);
    chats.filter(|chat| chat.is_channel).map(|chat| chat.name.clone()).collect()
}

/// The people of a chat without the user. Those who wrote last are first.
fn people(model: &Model, open: &OpenChat, reach: Reach, now: i64) -> Vec<String> {
    let own = model.network(&open.place.network).map_or("", |network| &network.nick);
    let lines = open.items.iter().filter_map(|item| match item {
        Item::Line(line) => Some(line),
        Item::Problem { .. } => None,
    });
    let members: HashSet<_> = open.members.iter().map(|member| fold(&member.nick)).collect();
    let is_here = |nick: &str| members.is_empty() || members.contains(&fold(nick));
    let mut names: Vec<_> = writers(lines)
        .into_iter()
        .filter(|(time, nick)| {
            (reach == Reach::Everything || *time >= now - RECENT) && is_here(nick)
        })
        .map(|(_, nick)| nick)
        .collect();
    if reach == Reach::Everything {
        let mut others: Vec<_> = open.members.iter().map(|member| member.nick.as_str()).collect();
        others.sort_by_cached_key(|nick| fold(nick));
        let is_private = model.chat(&open.place).is_some_and(|chat| !chat.is_channel);
        names.extend(others);
        names.extend(is_private.then_some(open.place.chat.as_str()));
    }
    let mut known = HashSet::from([fold(own), String::new()]);
    names.retain(|nick| known.insert(fold(nick)));
    names.into_iter().map(str::to_owned).collect()
}

/// Those who wrote and are still there, with the time of their last line. The latest is first.
fn writers<'a>(lines: impl Iterator<Item = &'a Line>) -> Vec<(i64, &'a str)> {
    let mut last: HashMap<String, (usize, i64, &str)> = HashMap::new();
    for (index, line) in lines.enumerate() {
        match &line.kind {
            Kind::Nick => {
                if let Some((index, time, _)) = last.remove(&fold(&line.nick)) {
                    last.insert(fold(&line.text), (index, time, &line.text));
                }
            }
            Kind::Leave | Kind::Quit => {
                last.remove(&fold(&line.nick));
            }
            Kind::Kick { who } => {
                last.remove(&fold(who));
            }
            kind if kind.is_text() => {
                last.insert(fold(&line.nick), (index, line.time, &line.nick));
            }
            _ => {}
        }
    }
    let mut writers: Vec<_> = last.into_values().collect();
    writers.sort_by_key(|(index, ..)| std::cmp::Reverse(*index));
    writers.into_iter().map(|(_, time, nick)| (time, nick)).collect()
}

fn fold(nick: &str) -> String {
    nick.to_lowercase()
}

#[cfg(test)]
mod tests {
    use halfop_link::{Chat, Delivery, Member, Network, Notice, State};

    use super::*;
    use crate::model::Place;

    const NOW: i64 = 1_798_488_840_000;
    const MINUTE: i64 = 60_000;
    const NOBODY: [&str; 0] = [];

    fn chat(name: &str) -> Chat {
        Chat {
            name: name.to_owned(),
            is_channel: name.starts_with('#'),
            is_joined: true,
            ..Chat::default()
        }
    }

    fn network(name: &str, chats: &[&str]) -> Network {
        Network {
            name: name.to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            saves_data: false,
            misses_login: false,
            host: "irc.example.org".to_owned(),
            chats: chats.iter().map(|name| chat(name)).collect(),
        }
    }

    /// Lines with their age in minutes, the nick, the kind and the text. The oldest is first.
    fn model(place: &str, lines: &[(i64, &str, Kind, &str)], members: &[&str]) -> Model {
        let networks = vec![
            network("Test", &["", "#gtk", "#fedora", "##linux", "Beth"]),
            network("Other", &["", "#gimp"]),
        ];
        let mut model = Model { networks, ..Model::default() };
        let place = Place { network: "Test".to_owned(), chat: place.to_owned() };
        model.open(place.clone(), None);
        let line = |(id, (age, nick, kind, text)): (i64, &(i64, &str, Kind, &str))| Line {
            id,
            time: NOW - age * MINUTE,
            nick: (*nick).to_owned(),
            kind: kind.clone(),
            text: (*text).to_owned(),
            is_own: *nick == "ada",
            is_mention: false,
            delivery: Delivery::Sent,
            note: None,
        };
        let Place { network, chat } = place;
        let lines = (1..).zip(lines).map(line).collect();
        let (one, two) = ((network.clone(), chat.clone()), (network, chat));
        model.apply(Notice::History { network: one.0, chat: one.1, lines, has_more: false }, NOW);
        let member = |nick: &&str| Member { nick: (*nick).to_owned(), ..Member::default() };
        let members = members.iter().map(member).collect();
        model.apply(Notice::Members { network: two.0, chat: two.1, members }, NOW);
        model
    }

    fn names(model: &Model, text: &str, reach: Reach) -> Vec<String> {
        let word = word_at(text, "").unwrap();
        choices(model, Pane::Chat, &word, reach, NOW)
            .into_iter()
            .map(|choice| choice.name)
            .collect()
    }

    #[test]
    fn a_word_ends_at_the_cursor() {
        let word = |before: &str, after: &str| {
            word_at(before, after).map(|word| (word.start, word.text, word.is_first))
        };
        let is = |start, text: &str, is_first| Some((start, text.to_owned(), is_first));
        assert_eq!(word("ad", ""), is(0, "ad", true));
        assert_eq!(word("héllo ad", " and more"), is(6, "ad", false));
        assert_eq!(word("one\nad", ""), is(4, "ad", true), "each line is a message of its own");
        assert_eq!(word("see (ad", ")"), is(5, "ad", false));
        assert_eq!(word("@ad", ""), is(1, "ad", false));
        assert_eq!(word("/ad", ""), is(0, "/ad", true));
        assert_eq!(word("/", ""), is(0, "/", true));
        assert_eq!(word("/msg ad", ""), is(5, "ad", false));
        assert_eq!(word("thanks ad", ". And"), is(7, "ad", false));
        assert_eq!(word("ask in #fe", ""), is(7, "#fe", false));
        assert_eq!(word("nice :sm", ""), is(5, ":sm", false));
        assert_eq!(word(":+1:", ""), is(0, ":+1:", true));
        for (before, after) in [
            ("", ""),
            ("ad ", ""),
            ("ad", "am"),
            ("https://ad", ""),
            ("/ad/", ""),
            ("//", ""),
            ("see /ad", ""),
            ("a,b", ""),
            ("one\n", ""),
            ("@", ""),
            (":", ""),
            (":-", ""),
            ("ada:", ""),
            ("at 10:30", ""),
            (":a:b", ""),
        ] {
            assert_eq!(word(before, after), None, "{before}|{after}");
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_name_after_a_colon_becomes_an_emoji() {
        let model = model("#fedora", &[], &["smith"]);
        let found = names(&model, "nice :smile", Reach::Likely);
        assert_eq!((found.len(), found[0].as_str()), (MOST, "\u{1f604}"));
        assert_eq!(names(&model, ":rocket:", Reach::Likely)[0], "\u{1f680}");
        assert!(names(&model, ":smile", Reach::Everything).len() > MOST);
        // Smileys stay what they are.
        for smiley in [":D", ":P", ":o"] {
            assert_eq!(names(&model, smiley, Reach::Likely), NOBODY, "{smiley}");
        }
        let word = word_at("nice :tada", "").unwrap();
        let choices = choices(&model, Pane::Chat, &word, Reach::Likely, NOW);
        assert_eq!(choices[0].text, "\u{1f389} ");
        assert_eq!(choices[0].note.as_deref(), Some("party popper"));
    }

    #[test]
    fn those_who_wrote_last_appear_by_themselves() {
        let lines = [
            (5 * 60, "berta", Kind::Message, "hours ago"),
            (50, "beth", Kind::Message, "one"),
            (40, "BEN", Kind::Action, "waves"),
            (30, "ada", Kind::Message, "own"),
            (20, "beth", Kind::Message, "two"),
            (10, "bea", Kind::Join, ""),
        ];
        let model = model("#gtk", &lines, &["ada", "bea", "BEN", "berta", "beth", "bella"]);
        assert_eq!(names(&model, "be", Reach::Likely), ["beth", "BEN"]);
        assert_eq!(names(&model, "Bet", Reach::Likely), ["beth"]);
        assert_eq!(names(&model, "b", Reach::Likely), NOBODY, "one letter is too little");
        assert_eq!(names(&model, "ad", Reach::Everything), NOBODY, "nobody writes to themselves");
        assert_eq!(
            names(&model, "b", Reach::Everything),
            ["beth", "BEN", "berta", "bea", "bella"],
            "the writers are first, and the others follow by name"
        );
    }

    #[test]
    fn at_most_five_names_appear_by_themselves() {
        let nicks: Vec<_> = (0..9).map(|number| format!("ben{number}")).collect();
        let lines: Vec<_> =
            nicks.iter().map(|nick| (1, nick.as_str(), Kind::Message, "text")).collect();
        let model = model("#gtk", &lines, &[]);
        assert_eq!(names(&model, "be", Reach::Likely), ["ben8", "ben7", "ben6", "ben5", "ben4"]);
        assert_eq!(names(&model, "be", Reach::Everything).len(), 9);
    }

    #[test]
    fn a_name_follows_its_person() {
        let lines = [
            (9, "carl", Kind::Message, "one"),
            (8, "cara", Kind::Message, "two"),
            (7, "cade", Kind::Message, "three"),
            (6, "caty", Kind::Message, "four"),
            (5, "carl", Kind::Nick, "calvin"),
            (4, "cara", Kind::Quit, "bye"),
            (3, "dana", Kind::Kick { who: "cade".to_owned() }, ""),
        ];
        // The card has no list of members.
        assert_eq!(names(&model("#gtk", &lines, &[]), "ca", Reach::Likely), ["caty", "calvin"]);
        // With the list, a writer from before the known lines is gone too.
        let model = model("#gtk", &lines, &["calvin", "cara"]);
        assert_eq!(
            names(&model, "ca", Reach::Likely),
            ["calvin"],
            "cara came back and did not write"
        );
        assert_eq!(names(&model, "ca", Reach::Everything), ["calvin", "cara"]);
    }

    #[test]
    fn signs_before_a_name_need_no_typing() {
        let lines = [(2, "_erin_", Kind::Message, "one"), (1, "[erik]", Kind::Message, "two")];
        let model = model("#gtk", &lines, &[]);
        assert_eq!(names(&model, "er", Reach::Likely), ["[erik]", "_erin_"]);
        assert_eq!(names(&model, "[er", Reach::Likely), ["[erik]"]);
        assert_eq!(names(&model, "_er", Reach::Likely), ["_erin_"]);
    }

    #[test]
    fn the_other_person_of_a_private_chat_has_no_list_of_members() {
        let model = model("Beth", &[], &[]);
        assert_eq!(names(&model, "b", Reach::Everything), ["Beth"]);
        assert_eq!(names(&model, "be", Reach::Likely), NOBODY, "she did not write yet");
    }

    #[test]
    fn a_channel_completes_after_its_sign() {
        let model = model("#gtk", &[(1, "linus", Kind::Message, "one")], &["linus"]);
        assert_eq!(names(&model, "#fe", Reach::Likely), ["#fedora"]);
        assert_eq!(names(&model, "#li", Reach::Likely), ["##linux"]);
        assert_eq!(names(&model, "#g", Reach::Likely), NOBODY);
        assert_eq!(names(&model, "#g", Reach::Everything), ["#gtk"], "#gimp is on another network");
        assert_eq!(names(&model, "#", Reach::Everything).len(), 3);
        assert_eq!(names(&model, "#12", Reach::Everything), NOBODY);
    }

    #[test]
    fn a_person_can_be_away() {
        let mut model = model("#gtk", &[], &["beth", "bob"]);
        model.open.as_mut().unwrap().members[1].is_away = true;
        let word = word_at("b", "").unwrap();
        let choices = choices(&model, Pane::Chat, &word, Reach::Everything, NOW);
        let states: Vec<_> = choices.iter().map(|choice| (&*choice.name, choice.is_away)).collect();
        assert_eq!(states, [("beth", false), ("bob", true)]);
    }

    #[test]
    fn a_slash_lists_the_commands_that_make_sense() {
        let count = |place: &str, members| names(&model(place, &[], members), "/", Reach::Likely);
        let (page, person, channel) = (count("", &[]), count("Beth", &[]), count("#gtk", &["ada"]));
        assert!(page.contains(&"/join".to_owned()) && !page.contains(&"/me".to_owned()));
        assert!(person.contains(&"/me".to_owned()) && !person.contains(&"/topic".to_owned()));
        assert!(channel.contains(&"/topic".to_owned()) && !channel.contains(&"/kick".to_owned()));
        assert!(channel.is_sorted(), "{channel:?}");
        for command in &COMMANDS {
            let length = explanation(command.name, true).chars().count();
            assert!((1..=30).contains(&length), "/{} has {length} letters", command.name);
        }

        let mut model = model("#gtk", &[], &["ada"]);
        for (sign, has_rights) in [("+", false), ("%", true), ("@", true), ("~", true)] {
            sign.clone_into(&mut model.open.as_mut().unwrap().members[0].sign);
            assert_eq!(!names(&model, "/kick", Reach::Likely).is_empty(), has_rights, "{sign}");
        }
        assert_eq!(names(&model, "/", Reach::Likely).len(), COMMANDS.len());
    }

    #[test]
    fn typing_filters_the_commands() {
        let model = model("#gtk", &[], &["ada"]);
        assert_eq!(names(&model, "/no", Reach::Likely), ["/notice"]);
        assert_eq!(names(&model, "/N", Reach::Likely), ["/nick", "/notice", "/ns"]);
        assert_eq!(names(&model, "/le", Reach::Likely), ["/leave"], "a name from other programs");
        assert_eq!(names(&model, "/jion", Reach::Likely), ["/join"], "a mistake");
        assert_eq!(names(&model, "/motd", Reach::Likely), NOBODY, "the server knows it");
        assert_eq!(names(&model, "/etc", Reach::Likely), NOBODY);
        assert_eq!(names(&model, "/kick", Reach::Likely), NOBODY, "the user has no rights");
        let word = word_at("/top", "").unwrap();
        let choices = choices(&model, Pane::Chat, &word, Reach::Likely, NOW);
        assert_eq!(choices[0].text, "/topic ");
    }

    #[test]
    fn a_colon_follows_only_a_nick_at_the_start() {
        let model = model("#gtk", &[(1, "beth", Kind::Message, "one")], &["beth"]);
        for (text, wanted) in [
            ("be", "beth: "),
            ("one\nbe", "beth: "),
            ("thanks be", "beth "),
            ("/msg be", "beth "),
            ("#fe", "#fedora "),
        ] {
            let word = word_at(text, "").unwrap();
            let choices = choices(&model, Pane::Chat, &word, Reach::Everything, NOW);
            assert_eq!(choices[0].text, wanted, "{text}");
        }
    }
}
