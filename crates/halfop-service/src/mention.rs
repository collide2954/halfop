//! Finds the nick of the user in a message.

use halfop_irc::Support;

/// Whether a message has the nick as a whole word.
pub fn mentions(support: &Support, text: &str, nick: &str) -> bool {
    if nick.is_empty() {
        return false;
    }
    let (text, nick) = (support.fold(text), support.fold(nick));
    let is_part = |letter: char| letter.is_alphanumeric() || "-_[]\\`^{}|".contains(letter);
    text.match_indices(&nick).any(|(start, found)| {
        !text[..start].ends_with(is_part) && !text[start + found.len()..].starts_with(is_part)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_word_mentions_the_user() {
        let support = Support::default();
        for text in ["ada: hi", "hi ADA", "(ada)", "ask @ada, please", "adam or ada?"] {
            assert!(mentions(&support, text, "ada"), "{text}");
        }
        for text in ["adam", "ada_", "canada", "ada-lang", ""] {
            assert!(!mentions(&support, text, "ada"), "{text}");
        }
        assert!(mentions(&support, "hi ada{x}", "ada[x]"));
        assert!(!mentions(&support, "hi", ""));
    }
}
