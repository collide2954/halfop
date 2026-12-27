//! Says who writes a message at this moment.

use gettextrs::gettext;

/// More letters do not fit above the field on a phone, and the end of the text is the important part.
const LONGEST: usize = 48;

/// A text such as "adam and beth are typing…", or nothing if nobody writes.
pub fn text(nicks: &[String]) -> String {
    let named = match nicks {
        [] => return String::new(),
        // Translators: {nick} is a person who writes a message at this moment.
        [one] => return gettext("{nick} is typing…").replace("{nick}", one),
        // Translators: {first} and {second} are people who write messages at this moment.
        [one, two] => fill(&gettext("{first} and {second} are typing…"), &[one, two]),
        // Translators: {first}, {second} and {third} are people who write messages at this moment.
        [one, two, three] => {
            fill(&gettext("{first}, {second} and {third} are typing…"), &[one, two, three])
        }
        _ => None,
    };
    named.unwrap_or_else(|| gettext("several people are typing…"))
}

/// Says that a message does not reach the person of this private chat.
pub fn offline(nick: &str) -> String {
    // Translators: {nick} is the person of a private chat, who is not connected to the network.
    gettext("{nick} is offline").replace("{nick}", nick)
}

/// Puts the names into the text in one pass, because a nick can look like a place for another one.
fn fill(text: &str, nicks: &[&String]) -> Option<String> {
    let mut filled = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let (place, after) = after.split_once('}')?;
        let index = ["first", "second", "third"].iter().position(|name| *name == place)?;
        filled.push_str(before);
        filled.push_str(nicks.get(index)?);
        rest = after;
    }
    filled.push_str(rest);
    (filled.chars().count() <= LONGEST).then_some(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_has_up_to_three_names() {
        let text =
            |nicks: &[&str]| text(&nicks.iter().map(|nick| (*nick).to_owned()).collect::<Vec<_>>());
        assert_eq!(text(&[]), "");
        assert_eq!(text(&["adam"]), "adam is typing…");
        assert_eq!(text(&["adam", "beth"]), "adam and beth are typing…");
        assert_eq!(text(&["adam", "beth", "carl"]), "adam, beth and carl are typing…");
        assert_eq!(text(&["adam", "beth", "carl", "dana"]), "several people are typing…");
        assert_eq!(text(&["{second}", "{first}"]), "{second} and {first} are typing…");
        let long = "a_nick_that_is_very_long";
        assert_eq!(text(&[long]), format!("{long} is typing…"));
        assert_eq!(text(&[long, "another_nick_of_this_kind"]), "several people are typing…");
    }
}
