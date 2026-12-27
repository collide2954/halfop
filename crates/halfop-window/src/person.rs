//! The color of a person.

/// The number of colors in the style sheet.
const COLORS: u32 = 24;

/// The class with the color of a nick. It is the same after each start and in each spelling.
fn class(nick: &str) -> String {
    // A client adds such a letter when the nick is in use, so it is the same person.
    let nick = nick.trim_end_matches(['_', '`', '^']);
    // FNV-1a is short and spreads similar nicks.
    let hash = nick.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
    });
    format!("person-{}", (hash ^ (hash >> 16)) % COLORS)
}

/// The style of the nick of the user, which has the accent color as a mention does.
const OWN: &str = "own";

/// The style of a nick, wherever it stands.
pub fn style(nick: &str, is_own: bool) -> String {
    if is_own { OWN.to_owned() } else { class(nick) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{DARK, LIGHT, contrast, fields, message_backgrounds, parts};

    #[test]
    fn each_color_is_readable_on_its_background() {
        let style = include_str!("style.css");
        let colors: Vec<_> = style
            .lines()
            .filter(|line| line.trim_start().starts_with(".person-"))
            .map(|line| &line.split_once('#').unwrap().1[..6])
            .collect();
        // Light, dark, and both with high contrast, in the order of the style sheet.
        let looks = [("ffffff", 4.5), ("1d1d20", 4.5), ("ffffff", 7.0), ("1d1d20", 7.0)];
        assert_eq!(colors.len(), COLORS as usize * looks.len());
        let looks = looks.into_iter().zip([LIGHT, DARK, LIGHT, DARK].into_iter().zip(fields()));
        // The card of a person is a dialog.
        let cards = ["fafafb", "222226"].into_iter().cycle();
        for ((colors, ((gray, least), (grays, selected))), card) in
            colors.chunks(COLORS as usize).zip(looks).zip(cards)
        {
            // A nick also stands in a selected message, and in the list of members, on the gray of a sidebar.
            let others = [parts(grays[2]), selected, parts(card)];
            for background in message_backgrounds(gray).into_iter().chain(others) {
                for color in colors {
                    let contrast = contrast(parts(color), background);
                    assert!(contrast >= least, "{color} on {background:.2?}: {contrast:.2}");
                }
            }
        }
    }

    #[test]
    fn a_person_keeps_the_color() {
        assert_eq!(class("Ada"), class("ada_"));
        let nicks = ["adam", "beth", "carl", "dana", "erin", "finn", "gus", "hana"];
        let classes: std::collections::HashSet<_> = nicks.into_iter().map(class).collect();
        assert!(classes.len() >= 6, "{classes:?}");
    }
}
