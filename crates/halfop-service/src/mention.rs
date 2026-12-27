//! Finds the nick and the keywords of the user in a message.

use halfop_irc::Support;
use halfop_link::Keyword;
use regex::Regex;

/// The keywords of the user, ready for the search.
#[derive(Debug, Default)]
pub struct Keywords(Vec<(Keyword, Regex)>);

impl Keywords {
    /// A pattern with a mistake finds nothing. The settings file and the window refuse it.
    pub fn new(keywords: &[Keyword]) -> Self {
        let compile = |keyword: &Keyword| Some((keyword.clone(), keyword.compile().ok()?));
        Self(keywords.iter().filter_map(compile).collect())
    }

    /// Whether a message without styles has a keyword that belongs to its chat.
    pub fn find(&self, support: &Support, network: &str, chat: &str, text: &str) -> bool {
        let is_here = |keyword: &Keyword| {
            keyword.network.as_ref().is_none_or(|name| name == network)
                && keyword
                    .channel
                    .as_ref()
                    .is_none_or(|channel| support.fold(channel) == support.fold(chat))
        };
        self.0.iter().any(|(keyword, regex)| is_here(keyword) && regex.is_match(text))
    }
}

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

    fn keyword(text: &str) -> Keyword {
        Keyword { text: text.to_owned(), ..Keyword::default() }
    }

    fn finds(keyword: &Keyword, text: &str) -> bool {
        let keywords = Keywords::new(std::slice::from_ref(keyword));
        keywords.find(&Support::default(), "Libera.Chat", "#rust", text)
    }

    #[test]
    fn a_keyword_is_a_whole_word_in_any_case() {
        for text in ["art", "The ART of it", "(art)", "art."] {
            assert!(finds(&keyword("art"), text), "{text}");
        }
        for text in ["start", "arts", "art_1", ""] {
            assert!(!finds(&keyword("art"), text), "{text}");
        }
        assert!(finds(&keyword("c++"), "I like C++, really"));
        assert!(finds(&keyword(" silver blue "), "on Silver Blue 45"));
        assert!(finds(&keyword("größe"), "Die GRÖßE!"));
        assert!(!finds(&keyword("a.b"), "acb"), "a word is no pattern");
    }

    #[test]
    fn a_pattern_finds_what_a_word_cannot() {
        let pattern = |text| Keyword { is_pattern: true, ..keyword(text) };
        assert!(finds(&pattern("bz#[0-9]+"), "see BZ#2391"));
        assert!(!finds(&pattern("bz#[0-9]+"), "see BZ#"));
        for wrong in ["[0-9", "(", "", r"\p{L}{100000}"] {
            let error = pattern(wrong).compile().unwrap_err();
            assert!(!error.contains('\n') && error.len() < 100, "{error}");
            assert!(!finds(&pattern(wrong), "0 ("), "{wrong}");
        }
    }

    #[test]
    fn a_keyword_can_belong_to_one_network_or_channel() {
        let network = Some("Libera.Chat".to_owned());
        let here = Keyword { network, ..keyword("mesa") };
        assert!(finds(&here, "mesa"));
        assert!(!finds(&Keyword { network: Some("OFTC".to_owned()), ..here.clone() }, "mesa"));
        assert!(finds(&Keyword { channel: Some("#RUST".to_owned()), ..here.clone() }, "mesa"));
        assert!(!finds(&Keyword { channel: Some("#gtk".to_owned()), ..here }, "mesa"));
    }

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
