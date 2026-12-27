//! One line of the protocol, with its tags, source, command and parameters.

use std::fmt::{self, Display, Formatter, Write as _};

/// A tag of the `message-tags` extension.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub key: String,
    pub value: String,
}

/// The server or the person that sent a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub user: Option<String>,
    pub host: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub tags: Vec<Tag>,
    pub source: Option<Source>,
    /// A command in capital letters, or a numeric of three digits.
    pub command: String,
    pub params: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The line has no command.
    Command,
}

impl Display for ParseError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command => f.write_str("the line has no command"),
        }
    }
}

impl std::error::Error for ParseError {}

impl Message {
    pub fn new<P: Into<String>>(command: &str, params: impl IntoIterator<Item = P>) -> Self {
        Self {
            tags: Vec::new(),
            source: None,
            command: command.to_owned(),
            params: params.into_iter().map(Into::into).collect(),
        }
    }

    /// Reads a line without its line break.
    pub fn parse(line: &str) -> Result<Self, ParseError> {
        let mut rest = line.trim_start_matches(' ');
        let mut tags = Vec::new();
        if let Some(tagged) = rest.strip_prefix('@') {
            let (list, after) = split_word(tagged);
            tags = list.split(';').filter(|tag| !tag.is_empty()).map(Tag::parse).collect();
            rest = after;
        }
        let mut source = None;
        if let Some(sourced) = rest.strip_prefix(':') {
            let (name, after) = split_word(sourced);
            source = Some(Source::parse(name));
            rest = after;
        }
        let (command, mut rest) = split_word(rest);
        if command.is_empty() || !command.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return Err(ParseError::Command);
        }
        let mut params = Vec::new();
        while !rest.is_empty() {
            if let Some(last) = rest.strip_prefix(':') {
                params.push(last.to_owned());
                break;
            }
            let (param, after) = split_word(rest);
            params.push(param.to_owned());
            rest = after;
        }
        Ok(Self { tags, source, command: command.to_ascii_uppercase(), params })
    }

    /// The parameter at an index, or an empty string.
    pub fn param(&self, index: usize) -> &str {
        self.params.get(index).map_or("", String::as_str)
    }

    pub fn tag(&self, key: &str) -> Option<&str> {
        self.tags.iter().find(|tag| tag.key == key).map(|tag| tag.value.as_str())
    }

    /// The nick or the name of the server that sent the message.
    pub fn from(&self) -> &str {
        self.source.as_ref().map_or("", |source| source.name.as_str())
    }
}

/// Writes the line without its line break. A line break inside a parameter becomes a space, so that a
/// parameter never starts a second command.
impl Display for Message {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (index, tag) in self.tags.iter().enumerate() {
            f.write_char(if index == 0 { '@' } else { ';' })?;
            f.write_str(&tag.key)?;
            if !tag.value.is_empty() {
                f.write_char('=')?;
                tag.write_value(f)?;
            }
        }
        if !self.tags.is_empty() {
            f.write_char(' ')?;
        }
        if let Some(source) = &self.source {
            write!(f, ":{source} ")?;
        }
        f.write_str(&self.command)?;
        for (index, param) in self.params.iter().enumerate() {
            let param = param.replace(['\r', '\n', '\0'], " ");
            let is_last = index + 1 == self.params.len();
            let needs_colon = param.is_empty() || param.starts_with(':') || param.contains(' ');
            f.write_str(if is_last && needs_colon { " :" } else { " " })?;
            if is_last { f.write_str(&param)? } else { f.write_str(&param.replace(' ', "_"))? }
        }
        Ok(())
    }
}

impl Tag {
    fn parse(tag: &str) -> Self {
        let (key, escaped) = tag.split_once('=').unwrap_or((tag, ""));
        let mut value = String::with_capacity(escaped.len());
        let mut letters = escaped.chars();
        while let Some(letter) = letters.next() {
            if letter != '\\' {
                value.push(letter);
                continue;
            }
            match letters.next() {
                Some(':') => value.push(';'),
                Some('s') => value.push(' '),
                Some('r') => value.push('\r'),
                Some('n') => value.push('\n'),
                Some(other) => value.push(other),
                None => {}
            }
        }
        Self { key: key.to_owned(), value }
    }

    fn write_value(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for letter in self.value.chars() {
            match letter {
                ';' => f.write_str("\\:")?,
                ' ' => f.write_str("\\s")?,
                '\\' => f.write_str("\\\\")?,
                '\r' => f.write_str("\\r")?,
                '\n' => f.write_str("\\n")?,
                other => f.write_char(other)?,
            }
        }
        Ok(())
    }
}

impl Source {
    fn parse(source: &str) -> Self {
        let (rest, host) = match source.split_once('@') {
            Some((rest, host)) => (rest, Some(host.to_owned())),
            None => (source, None),
        };
        let (name, user) = match rest.split_once('!') {
            Some((name, user)) => (name, Some(user.to_owned())),
            None => (rest, None),
        };
        Self { name: name.to_owned(), user, host }
    }
}

impl Display for Source {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)?;
        if let Some(user) = &self.user {
            write!(f, "!{user}")?;
        }
        if let Some(host) = &self.host {
            write!(f, "@{host}")?;
        }
        Ok(())
    }
}

/// Splits at the first run of spaces.
fn split_word(text: &str) -> (&str, &str) {
    match text.split_once(' ') {
        Some((word, rest)) => (word, rest.trim_start_matches(' ')),
        None => (text, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_line_has_tags_a_source_and_parameters() {
        let message = Message::parse(
            "@time=2026-12-27T01:02:03.004Z;+x=a\\sb\\:c;empty :ada!u@example.org PRIVMSG  #rust :hello  you",
        )
        .unwrap();
        assert_eq!(message.tag("time"), Some("2026-12-27T01:02:03.004Z"));
        assert_eq!(message.tag("+x"), Some("a b;c"));
        assert_eq!(message.tag("empty"), Some(""));
        assert_eq!(message.from(), "ada");
        assert_eq!(message.source.as_ref().unwrap().host.as_deref(), Some("example.org"));
        assert_eq!(message.command, "PRIVMSG");
        assert_eq!(message.params, ["#rust", "hello  you"]);
    }

    #[test]
    fn a_line_without_a_command_is_refused() {
        for line in ["", "   ", ":ada", "@a=b", ":ada  ", "@a=b :ada", "PRIV-MSG x"] {
            assert_eq!(Message::parse(line), Err(ParseError::Command), "{line:?}");
        }
    }

    #[test]
    fn a_parameter_never_starts_a_second_command() {
        let message = Message::new("PRIVMSG", ["#rust", "one\r\nQUIT :two"]);
        assert_eq!(message.to_string(), "PRIVMSG #rust :one  QUIT :two");
        assert_eq!(Message::new("JOIN", ["#a b", "key"]).to_string(), "JOIN #a_b key");
    }

    #[test]
    fn a_last_parameter_can_be_empty_or_start_with_a_colon() {
        assert_eq!(Message::new("TOPIC", ["#rust", ""]).to_string(), "TOPIC #rust :");
        assert_eq!(Message::new("PRIVMSG", ["#rust", ":)"]).to_string(), "PRIVMSG #rust ::)");
    }

    proptest! {
        #[test]
        fn any_text_parses_without_a_panic(line in ".*") {
            let _ = Message::parse(&line);
        }

        #[test]
        fn a_written_line_reads_back(
            key in "[a-z+/.-]{1,12}",
            value in "[^\0]{0,20}",
            middle in "[a-zA-Z0-9#&][^ \r\n\0]{0,10}",
            last in "[^\r\n\0]{0,40}",
        ) {
            let mut message = Message::new("PRIVMSG", [middle, last]);
            message.tags.push(Tag { key, value });
            prop_assert_eq!(Message::parse(&message.to_string()), Ok(message));
        }
    }
}
