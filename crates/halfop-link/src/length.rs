//! Cuts a text into messages of the length that a server allows. The background part sends them, and the window says
//! how many there are.

/// The bytes around the text of a line such as "Ada waves".
const ACTION: usize = "\u{1}ACTION \u{1}".len();
/// Each message has space for so many letters, whatever the server says.
const LEAST: usize = 64;
/// The codes that turn a style on and off: bold, italic, underline, strikethrough, monospace and reverse.
const STYLES: [char; 6] = ['\u{2}', '\u{1d}', '\u{1f}', '\u{1e}', '\u{11}', '\u{16}'];
/// The code that ends all styles.
const PLAIN: char = '\u{f}';

/// The bytes for the text of one message, if a message and the name of its chat have `room` bytes together.
pub fn limit(room: usize, chat: &str, is_action: bool) -> usize {
    let extra = if is_action { ACTION } else { 0 };
    room.saturating_sub(chat.len() + extra).max(LEAST)
}

/// The messages of a text. Each line is a message of its own, and a long line becomes several ones.
///
/// The cuts are between words. Only a word that is longer than a message is cut itself, and a link never, as long as
/// [`has_long_link`] says that none is too long.
pub fn messages(text: &str, limit: usize) -> Vec<String> {
    text.split(['\r', '\n'])
        .filter(|line| !is_blank(line))
        .flat_map(|line| split(line, limit))
        .collect()
}

/// Whether the text has a link that does not fit into one message.
pub fn has_long_link(text: &str, limit: usize) -> bool {
    let is_end = |letter: char| letter.is_whitespace() || letter.is_control();
    text.split(is_end).any(|word| {
        // The message with the link can start with the codes for its styles.
        link(word).is_some_and(|start| word.len() - start + STYLES.len() > limit)
    })
}

/// Whether nobody could see anything of this text.
fn is_blank(text: &str) -> bool {
    text.chars().all(|letter| letter.is_whitespace() || letter.is_control())
}

/// The start of a link in a word. It goes on to the end of the word.
fn link(word: &str) -> Option<usize> {
    let is_scheme = |letter: char| letter.is_ascii_alphanumeric() || "+-.".contains(letter);
    let scheme = word.find("://").map(|place| word[..place].trim_end_matches(is_scheme).len());
    let host = word.find("www.").filter(|place| {
        !word[..*place].ends_with(|letter: char| letter.is_alphanumeric() || letter == '.')
    });
    scheme.into_iter().chain(host).min()
}

fn split(line: &str, limit: usize) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = line;
    // The next message continues the styles, because each message starts without one.
    let mut styles = String::new();
    while !is_blank(rest) {
        let space = limit - styles.len();
        let end = if rest.len() <= space { rest.len() } else { cut(rest, space) };
        let part = rest[..end].trim_end_matches(' ');
        parts.push(format!("{styles}{part}"));
        for letter in part.chars() {
            if letter == PLAIN {
                styles.clear();
            } else if STYLES.contains(&letter) {
                match styles.find(letter) {
                    Some(place) => drop(styles.remove(place)),
                    None => styles.push(letter),
                }
            }
        }
        rest = rest[end..].trim_start_matches(' ');
    }
    parts
}

/// The best place to cut a line that is longer than the space.
fn cut(line: &str, space: usize) -> usize {
    let end = line.floor_char_boundary(space);
    if line[end..].starts_with(' ') {
        return end;
    }
    let start = line[..end].rfind(' ').map_or(0, |place| place + 1);
    let word = line[start..].split(' ').next().unwrap_or_default();
    if word.len() <= space && !is_blank(&line[..start]) {
        return start;
    }
    if let Some(link) = link(word).map(|place| start + place)
        && link <= end
        && !is_blank(&line[..link])
    {
        return link;
    }
    // Letters that look like one letter stay together.
    let is_joined =
        |place: usize| line[place..].starts_with(is_joint) || line[..place].ends_with('\u{200d}');
    let mut places = line[..end].char_indices().map(|(place, _)| place).chain([end]).rev();
    places.find(|place| !is_joined(*place)).filter(|place| *place > 0).unwrap_or(end)
}

/// A mark on the letter before it, or a part of the same emoji.
fn is_joint(letter: char) -> bool {
    matches!(letter,
        '\u{300}'..='\u{36f}' | '\u{200d}' | '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn a_split_text_keeps_its_words_and_links(
            words in prop::collection::vec(
                prop_oneof![
                    "[a-zé🎉]{1,14}",
                    "[a-z看]{0,3}https://[a-z]{1,9}\\.org/[a-z/]{0,30}",
                    "\u{2}[a-z]{1,9}\u{2}?",
                ],
                1..30,
            ),
            limit in 64_usize..200,
        ) {
            let line = words.join(" ");
            prop_assert!(!has_long_link(&line, limit));
            let parts = messages(&line, limit);
            prop_assert!(parts.iter().all(|part| part.len() <= limit));
            // Each word is in one message, and all of them are in their order.
            let plain = |text: &str| text.replace(STYLES, "");
            let sent: Vec<_> = parts
                .iter()
                .flat_map(|part| plain(part).split(' ').map(str::to_owned).collect::<Vec<_>>())
                .collect();
            prop_assert_eq!(sent, words.iter().map(|word| plain(word)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn each_line_is_a_message() {
        assert_eq!(messages("one\r\n\n  two\n \u{2}\n", 64), ["one", "  two"]);
        assert_eq!(messages("", 64), [""; 0]);
    }

    #[test]
    fn a_cut_is_before_the_word_that_does_not_fit() {
        let (first, second) = ("a".repeat(40), "b".repeat(40));
        assert_eq!(messages(&format!("{first} {second}"), 64), [&*first, &*second]);
        assert_eq!(messages(&format!("{first} {}", "b".repeat(23)), 64).len(), 1);
        // A short word stands alone rather than a long one with a cut.
        let long = "b".repeat(64);
        assert_eq!(messages(&format!("so {long}"), 64), ["so", &long]);
    }

    #[test]
    fn a_word_longer_than_a_message_fills_the_messages() {
        let parts = messages(&format!("so {}", "b".repeat(100)), 64);
        assert_eq!(parts, [format!("so {}", "b".repeat(61)), "b".repeat(39)]);
        // A family of four is one emoji with 25 bytes.
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}";
        assert_eq!(messages(&family.repeat(3), 64), [family.repeat(2), family.to_owned()]);
        assert_eq!(messages(&"e\u{301}".repeat(30), 64)[0], "e\u{301}".repeat(21));
    }

    #[test]
    fn a_link_stays_whole() {
        let link = format!("https://example.org/{}", "a".repeat(30));
        let text = format!("{}{link}", "看".repeat(20));
        assert_eq!(messages(&text, 64), ["看".repeat(20), link.clone()], "without a space");
        assert!(!has_long_link(&text, 64));
        for (text, is_long) in [
            (format!("{link}{link}"), true),
            (format!("see www.example.org/{}", "a".repeat(60)), true),
            (format!("see {} www.example.org", "a".repeat(80)), false),
            ("a".repeat(100), false),
        ] {
            assert_eq!(has_long_link(&text, 64), is_long, "{text}");
        }
    }

    #[test]
    fn a_style_goes_on_in_the_next_message() {
        let word = "a".repeat(40);
        let text = format!("\u{2}{word} \u{1d}{word} {word}\u{2} {word}\u{f} {word}");
        let parts = messages(&text, 64);
        assert_eq!(parts[0], format!("\u{2}{word}"));
        assert_eq!(parts[1], format!("\u{2}\u{1d}{word}"));
        assert_eq!(parts[2], format!("\u{2}\u{1d}{word}\u{2}"));
        assert_eq!(parts[3], format!("\u{1d}{word}\u{f}"));
        assert_eq!(parts[4], word);
    }

    #[test]
    fn the_name_of_the_chat_needs_space_too() {
        assert_eq!(limit(400, "#rust", false), 395);
        assert_eq!(limit(400, "#rust", true), 386);
        assert_eq!(limit(10, "#rust", false), LEAST);
    }
}
