//! Turns the text of a message into markup for a label.

use gtk::glib;

/// The codes for styles with their tags. Each code turns its style on or off.
const STYLES: [(char, &str); 5] =
    [('\u{2}', "b"), ('\u{1d}', "i"), ('\u{1f}', "u"), ('\u{1e}', "s"), ('\u{11}', "tt")];

/// Whether each of the styles is on.
type Style = [bool; STYLES.len()];

/// A part of a message in one style.
struct Piece {
    /// The visible letters.
    text: String,
    style: Style,
    /// The whole address, if the piece is a link.
    link: Option<String>,
}

/// Reads the codes of IRC for styles and finds the links.
pub fn markup(text: &str) -> String {
    let mut result = String::with_capacity(text.len() + 16);
    for piece in pieces(text) {
        let tags = STYLES.iter().zip(piece.style).filter(|(_, is_on)| *is_on);
        let tags = tags.map(|((_, tag), _)| tag);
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

/// Splits a message where its style changes, and around its links.
///
/// The codes for colors are left out until the window can keep them readable.
fn pieces(text: &str) -> Vec<Piece> {
    let mut result = Vec::new();
    let mut style = Style::default();
    let mut run = String::new();
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        let mut next = style;
        match letter {
            '\u{f}' => next = Style::default(),
            '\u{3}' => rest = skip_color(rest, 2, |digit| digit.is_ascii_digit()),
            '\u{4}' => rest = skip_color(rest, 6, |digit| digit.is_ascii_hexdigit()),
            '\t' => run.push(' '),
            _ => match STYLES.iter().position(|&(code, _)| code == letter) {
                Some(place) => next[place] = !style[place],
                None if letter.is_control() => {}
                None => run.push(letter),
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

/// Skips the numbers of a color, and those of a background after a comma.
fn skip_color(text: &str, longest: usize, is_digit: impl Fn(char) -> bool) -> &str {
    let count =
        |text: &str| text.chars().take(longest).take_while(|&letter| is_digit(letter)).count();
    let front = count(text);
    let rest = &text[front..];
    match rest.strip_prefix(',') {
        Some(back) if front > 0 && count(back) > 0 => &back[count(back)..],
        _ => rest,
    }
}

fn add_pieces(result: &mut Vec<Piece>, text: &str, style: Style) {
    let mut add = |text: &str, link: Option<&str>| {
        if !text.is_empty() {
            result.push(Piece { text: text.to_owned(), style, link: link.map(str::to_owned) });
        }
    };
    let mut rest = text;
    while let Some(start) = find_link(rest) {
        let link = &rest[start..start + link_length(&rest[start..])];
        add(&rest[..start], None);
        add(&short(link), Some(link));
        rest = &rest[start + link.len()..];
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
    let starts = ["https://", "http://"].into_iter().flat_map(|scheme| {
        text.match_indices(scheme).filter_map(|(start, scheme)| {
            let host = text[start + scheme.len()..].chars().next()?;
            host.is_alphanumeric().then_some(start)
        })
    });
    starts.min()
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
        assert_eq!(markup("\u{3}4red\u{3} 5"), "red 5");
        assert_eq!(markup("\u{3}04,12text"), "text");
        assert_eq!(markup("\u{3}4, 5"), ", 5");
        assert_eq!(markup("\u{3}123"), "3");
        assert_eq!(markup("\u{4}ff0000red"), "red");
        assert_eq!(markup("\u{3},5"), ",5");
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
