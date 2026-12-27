//! Turns the text of a message into markup for a label.

use std::ops::RangeInclusive;

use gtk::glib;

use crate::color::{self, Color, Theme};

/// The codes for styles with their tags. Each code turns its style on or off.
const STYLES: [(char, &str); 5] =
    [('\u{2}', "b"), ('\u{1d}', "i"), ('\u{1f}', "u"), ('\u{1e}', "s"), ('\u{11}', "tt")];

/// The number of signs above and below one letter. More of them would reach into other lines.
const MOST_MARKS: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Style {
    /// Whether each of the styles is on.
    is_on: [bool; STYLES.len()],
    text: Option<Color>,
    background: Option<Color>,
    /// The two colors change their places.
    is_reversed: bool,
}

impl Style {
    /// The colors of a text, if the sender chose any.
    fn colors(self, theme: Theme) -> (Option<Color>, Option<Color>) {
        let (text, background) = if self.is_reversed {
            let text = self.text.unwrap_or_else(|| theme.text());
            (Some(self.background.unwrap_or_else(|| theme.background())), Some(text))
        } else {
            (self.text, self.background)
        };
        // A background needs a text that is made for it.
        let text = text.or_else(|| background.map(|_| theme.text()));
        (text.map(|text| theme.readable(text, background)), background)
    }
}

/// A part of a message in one style.
struct Piece {
    /// The visible letters.
    text: String,
    style: Style,
    /// The whole address, if the piece is a link.
    link: Option<String>,
}

/// Reads the codes of IRC for styles and colors, and finds the links.
pub fn markup(text: &str, theme: Theme) -> String {
    write(pieces(text), theme)
}

/// The same without links, for a text that is a button itself.
pub fn plain_markup(text: &str, theme: Theme) -> String {
    let plain = |piece: Piece| Piece { link: None, ..piece };
    write(pieces(text).into_iter().map(plain), theme)
}

fn write(pieces: impl IntoIterator<Item = Piece>, theme: Theme) -> String {
    let mut result = String::new();
    for piece in pieces {
        let tags = STYLES.iter().zip(piece.style.is_on).filter(|(_, is_on)| *is_on);
        let tags = tags.map(|((_, tag), _)| tag);
        // A link has the color of a link, so everyone can see what it is.
        let (front, back) =
            if piece.link.is_some() { (None, None) } else { piece.style.colors(theme) };
        for (name, color) in [("foreground", front), ("background", back)] {
            if let Some(color) = color {
                result.extend(["<span ", name, "=\"", &color::to_hex(color), "\">"]);
            }
        }
        for tag in tags.clone() {
            result.extend(["<", tag, ">"]);
        }
        let shown = glib::markup_escape_text(&piece.text);
        match piece.link {
            Some(link) => {
                let link = glib::markup_escape_text(&link);
                // The label reads the title as markup once more.
                let title = glib::markup_escape_text(&link);
                result.extend(["<a href=\"", &link, "\" title=\"", &title, "\">", &shown, "</a>"]);
            }
            None => result.push_str(&shown),
        }
        for tag in tags.rev() {
            result.extend(["</", tag, ">"]);
        }
        for _ in [front, back].iter().flatten() {
            result.push_str("</span>");
        }
    }
    result
}

/// The text for the clipboard, from the letters `start` to `end` of the visible ones.
///
/// A link that is selected as a whole becomes its whole address.
pub fn copy(text: &str, start: usize, end: usize) -> String {
    let mut result = String::new();
    let mut place = 0;
    for piece in pieces(text) {
        let length = piece.text.chars().count();
        let (from, to) = (start.max(place), end.min(place + length));
        match piece.link {
            Some(link) if start <= place && place + length <= end => result.push_str(&link),
            _ if from < to => result.extend(piece.text.chars().skip(from - place).take(to - from)),
            _ => {}
        }
        place += length;
    }
    result
}

/// The addresses in a text. With a visible letter, only the one that has this letter.
pub fn links(text: &str, letter: Option<usize>) -> Vec<String> {
    let mut place = 0;
    let mut links = Vec::new();
    for piece in pieces(text) {
        let start = place;
        place += piece.text.chars().count();
        if letter.is_none_or(|letter| (start..place).contains(&letter)) {
            links.extend(piece.link);
        }
    }
    links
}

/// The visible letters of a message without their styles.
pub fn letters(text: &str) -> String {
    pieces(text).into_iter().map(|piece| piece.text).collect()
}

/// Splits a message where its style changes, and around its links.
fn pieces(text: &str) -> Vec<Piece> {
    let mut result = Vec::new();
    let mut style = Style::default();
    let mut run = String::new();
    let mut marks = 0;
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        let mut next = style;
        match letter {
            '\u{f}' => next = Style::default(),
            '\u{3}' => {
                let is_digit = |digit: char| digit.is_ascii_digit();
                rest = read_colors(rest, 1..=2, is_digit, color::from_code, &mut next);
            }
            '\u{4}' => {
                let is_digit = |digit: char| digit.is_ascii_hexdigit();
                rest = read_colors(rest, 6..=6, is_digit, color::from_hex, &mut next);
            }
            '\u{16}' => next.is_reversed = !style.is_reversed,
            '\t' => run.push(' '),
            _ => match STYLES.iter().position(|&(code, _)| code == letter) {
                Some(place) => next.is_on[place] = !style.is_on[place],
                None if letter.is_control() => {}
                None => {
                    marks = if is_mark(letter) { marks + 1 } else { 0 };
                    if marks <= MOST_MARKS {
                        run.push(letter);
                    }
                }
            },
        }
        if next != style {
            add_pieces(&mut result, &run, style);
            run.clear();
            style = next;
        }
    }
    add_pieces(&mut result, &run, style);
    result
}

/// Reads the number of a color, and that of a background after a comma. Without a number, both colors end.
fn read_colors<'a>(
    text: &'a str,
    length: RangeInclusive<usize>,
    is_digit: impl Fn(char) -> bool,
    read: impl Fn(&str) -> Option<Color>,
    style: &mut Style,
) -> &'a str {
    let split = |text: &'a str| {
        let count = text.chars().take(*length.end()).take_while(|&letter| is_digit(letter)).count();
        text.split_at(if length.contains(&count) { count } else { 0 })
    };
    let (front, rest) = split(text);
    if front.is_empty() {
        (style.text, style.background) = (None, None);
        return rest;
    }
    style.text = read(front);
    match rest.strip_prefix(',').map(split) {
        Some((back, rest)) if !back.is_empty() => {
            style.background = read(back);
            rest
        }
        _ => rest,
    }
}

/// Whether a letter stands above or below the one before it.
pub fn is_mark(letter: char) -> bool {
    matches!(letter,
        '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{591}'..='\u{5bd}' | '\u{610}'..='\u{61a}'
        | '\u{64b}'..='\u{65f}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}'
        | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}'
        | '\u{fe20}'..='\u{fe2f}')
}

fn add_pieces(result: &mut Vec<Piece>, text: &str, style: Style) {
    let mut add = |text: &str, link: Option<&str>| {
        if !text.is_empty() {
            result.push(Piece { text: text.to_owned(), style, link: link.map(str::to_owned) });
        }
    };
    let mut rest = text;
    while let Some(start) = find_link(rest) {
        let length = link_length(&rest[start..]);
        // Not each program knows a scheme in capital letters.
        let (scheme, address) = rest[start..start + length].split_once(':').unwrap_or_default();
        let link = format!("{}:{address}", scheme.to_ascii_lowercase());
        add(&rest[..start], None);
        add(&short(&link), Some(&link));
        rest = &rest[start + length..];
    }
    add(rest, None);
}

/// A link as the user sees it: without the usual `https://`, and with its middle left out if it is long.
///
/// The whole name of the site always stays, because it is the target of the link.
fn short(link: &str) -> String {
    const LONGEST: usize = 50;
    const START: usize = 30;
    const END: usize = 12;
    let name = link.strip_prefix("https://").unwrap_or(link);
    let name = name.strip_suffix('/').unwrap_or(name);
    let length = name.chars().count();
    let scheme = name.find("://").map_or(0, |end| end + 3);
    let site = name[scheme..].find('/').map_or(length, |end| name[..=scheme + end].chars().count());
    let start = site.max(START);
    let end = LONGEST.saturating_sub(start + 1).max(END);
    if length <= LONGEST || length <= start + 1 + end {
        return name.to_owned();
    }
    let first: String = name.chars().take(start).collect();
    let last: String = name.chars().skip(length - end).collect();
    format!("{first}…{last}")
}

/// The start of the next link, which has something after its scheme.
fn find_link(text: &str) -> Option<usize> {
    text.match_indices("://").find_map(|(end, mark)| {
        let is_link = |scheme: &str| {
            let start = end.checked_sub(scheme.len())?;
            text.get(start..end)?.eq_ignore_ascii_case(scheme).then_some(start)
        };
        let start = ["https", "http"].into_iter().find_map(is_link)?;
        text[end + mark.len()..].starts_with(char::is_alphanumeric).then_some(start)
    })
}

/// The length of a link without the end of the sentence around it.
fn link_length(text: &str) -> usize {
    let end = text
        .find(|letter: char| letter.is_whitespace() || "<>\"".contains(letter))
        .unwrap_or(text.len());
    let mut link = &text[..end];
    loop {
        let Some(last) = link.chars().next_back() else { return 0 };
        let is_open = |open: char| link.matches(open).count() < link.matches(last).count();
        let is_end = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' => true,
            ')' => is_open('('),
            ']' => is_open('['),
            _ => false,
        };
        if !is_end {
            return link.len();
        }
        link = &link[..link.len() - last.len_utf8()];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: Theme = Theme { is_dark: false, has_high_contrast: false };

    fn markup(text: &str) -> String {
        super::markup(text, THEME)
    }

    /// The parts of a text with their colors, such as "text #ff0000 on #00007f".
    fn colors(text: &str) -> Vec<String> {
        let show = |color: Option<Color>| color.map_or("-".to_owned(), color::to_hex);
        let pieces = pieces(text).into_iter().map(|piece| {
            let (front, back) = piece.style.colors(THEME);
            format!("{} {} on {}", piece.text, show(front), show(back))
        });
        pieces.collect()
    }

    #[test]
    fn a_text_has_the_colors_of_its_sender() {
        assert_eq!(colors("\u{3}5a\u{3} b"), ["a #7f0000 on -", " b - on -"]);
        assert_eq!(
            colors("\u{3}0,2a\u{3}8b\u{f}c"),
            ["a #ffffff on #00007f", "b #ffff00 on #00007f", "c - on -"]
        );
        assert_eq!(colors("\u{3}5,99a\u{3}99b"), ["a #7f0000 on -", "b - on -"]);
        assert_eq!(colors("\u{4}7f0000,ffffffa\u{4}b"), ["a #7f0000 on #ffffff", "b - on -"]);
        assert_eq!(colors("\u{3}8a"), ["a #666600 on -"], "yellow gets darker on white");
    }

    #[test]
    fn reversed_colors_change_their_places() {
        assert_eq!(colors("\u{16}a\u{16}b"), ["a #ffffff on #333338", "b - on -"]);
        assert_eq!(colors("\u{3}0,2\u{16}a"), ["a #00007f on #ffffff"]);
        let markup = markup("\u{16}a\u{16}");
        assert_eq!(
            markup,
            "<span foreground=\"#ffffff\"><span background=\"#333338\">a</span></span>"
        );
    }

    #[test]
    fn a_link_keeps_the_color_of_links() {
        let markup = markup("\u{3}4,2https://a.test\u{3}");
        assert_eq!(markup, "<a href=\"https://a.test\" title=\"https://a.test\">a.test</a>");
    }

    #[test]
    fn stacked_accents_stay_in_their_line() {
        let tower = format!("a{}b\u{301}\u{323}", "\u{301}".repeat(40));
        assert_eq!(markup(&tower), "a\u{301}\u{301}b\u{301}\u{323}");
        assert_eq!(markup("ที่นี่"), "ที่นี่");
    }

    #[test]
    fn a_text_cannot_bring_its_own_markup() {
        assert_eq!(markup("<b>a & b</b>"), "&lt;b&gt;a &amp; b&lt;/b&gt;");
        assert_eq!(
            markup("https://a.test/?q=\"><b>x"),
            "<a href=\"https://a.test/?q=\" title=\"https://a.test/?q=\">a.test/?q=</a>&quot;&gt;&lt;b&gt;x"
        );
    }

    #[test]
    fn styles_open_and_close() {
        assert_eq!(markup("a \u{2}bold\u{2} b"), "a <b>bold</b> b");
        assert_eq!(markup("\u{2}a\u{1d}b\u{2}c"), "<b>a</b><b><i>b</i></b><i>c</i>");
        assert_eq!(markup("\u{2}\u{1f}a\u{f}b"), "<b><u>a</u></b>b");
        assert_eq!(markup("\u{11}ls\u{11}"), "<tt>ls</tt>");
    }

    #[test]
    fn colors_leave_no_numbers_behind() {
        for (text, wanted) in [
            ("\u{3}4red\u{3} 5", "red 5"),
            ("\u{3}04,12text", "text"),
            ("\u{3}4, 5", ", 5"),
            ("\u{3}123", "3"),
            ("\u{4}ff0000red", "red"),
            ("\u{4}7f0000bad\u{4}bad", "badbad"),
            ("\u{3},5", ",5"),
        ] {
            assert_eq!(copy(text, 0, 100), wanted);
        }
    }

    #[test]
    fn links_end_before_the_sentence_does() {
        let link = |text: &str| {
            let markup = markup(text);
            let start = markup.find("href=\"").map(|start| start + 6)?;
            Some(markup[start..].split('"').next()?.to_owned())
        };
        for (text, wanted) in [
            ("see https://a.test/b.", "https://a.test/b"),
            ("(https://a.test/b)", "https://a.test/b"),
            ("https://a.test/b_(c)", "https://a.test/b_(c)"),
            ("<https://a.test>", "https://a.test"),
            ("http://a.test?!", "http://a.test"),
            ("HTTPS://A.test/B", "https://A.test/B"),
            ("xhttps://a.test", "https://a.test"),
        ] {
            assert_eq!(link(text).as_deref(), Some(wanted), "{text}");
        }
        for text in ["https://", "https:// a", "no link", "javascript:alert(1)"] {
            assert_eq!(link(text), None, "{text}");
        }
    }

    #[test]
    fn a_long_link_keeps_its_site_and_its_end() {
        for (link, wanted) in [
            ("https://a.test/", "a.test"),
            ("http://a.test/", "http://a.test"),
            ("https://bodhi.test/updates/FEDORA-2026-1", "bodhi.test/updates/FEDORA-2026-1"),
            (
                "https://koji.test/packages/mesa/26.3.2/1.fc45/data/logs/x86_64/build.log",
                "koji.test/packages/mesa/26.3.2…ogs/x86_64/build.log",
            ),
            (
                "https://bank.test.a-very-long-name-that-hides-its-end.example/log/in/form/now",
                "bank.test.a-very-long-name-that-hides-its-end.example/…/in/form/now",
            ),
        ] {
            assert_eq!(short(link), wanted.replace("…ogs/", "…gs/"), "{link}");
        }
    }

    #[test]
    fn a_copy_has_whole_links() {
        let text = "see \u{2}https://a.test/b/\u{2} & more";
        assert_eq!(copy(text, 0, 100), "see https://a.test/b/ & more");
        assert_eq!(copy(text, 4, 12), "https://a.test/b/");
        assert_eq!(copy(text, 2, 10), "e a.test");
        assert_eq!(copy(text, 13, 14), "&");
        assert_eq!(copy("äöü", 1, 2), "ö");
    }

    #[test]
    fn a_letter_belongs_to_one_link() {
        let text = "\u{2}see\u{2} https://a.test/b/ and http://b.test";
        assert_eq!(links(text, None), ["https://a.test/b/", "http://b.test"]);
        assert_eq!(links(text, Some(4)), ["https://a.test/b/"]);
        assert_eq!(links(text, Some(11)), ["https://a.test/b/"], "the link appears as a.test/b");
        assert_eq!(links(text, Some(12)), [""; 0]);
        assert_eq!(links(text, Some(200)), [""; 0]);
    }

    /// Only a label knows links, so Pango gets the text without them.
    fn without_links(markup: &str) -> String {
        let mut parts = markup.split("<a href=\"");
        let mut result = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            result.push_str(part.split_once("\">").unwrap().1);
        }
        result.replace("</a>", "")
    }

    #[test]
    fn every_result_is_valid_markup() {
        for text in ["\u{2}a & <b> https://a.test/?a=1&b=2 \u{1d}c", "\u{1e}\u{11}\u{16}x\u{0}", ""]
        {
            let markup = without_links(&markup(text));
            assert!(gtk::pango::parse_markup(&markup, '\0').is_ok(), "{markup}");
        }
    }
}
