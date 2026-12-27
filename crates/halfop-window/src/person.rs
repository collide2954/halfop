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

    /// The number of colors with the setting for fewer. Two of the usual classes share one.
    const FEW: usize = COLORS as usize / 2;

    /// The colors of the rules that start like this, for light, dark, and both with high contrast.
    fn colors(start: &str, count: usize) -> Vec<Vec<&'static str>> {
        let colors: Vec<_> = include_str!("style.css")
            .lines()
            .filter(|line| line.trim_start().starts_with(start))
            .map(|line| &line.split_once('#').unwrap().1[..6])
            .collect();
        assert_eq!(colors.len(), count * 4);
        colors.chunks(count).map(<[_]>::to_vec).collect()
    }

    #[test]
    fn each_color_is_readable_on_its_background() {
        for looks in [colors(".person-", COLORS as usize), colors(".few-colors ", FEW)] {
            check_contrast(&looks);
        }
    }

    fn check_contrast(colors: &[Vec<&str>]) {
        let looks = [("ffffff", 4.5), ("1d1d20", 4.5), ("ffffff", 7.0), ("1d1d20", 7.0)];
        let looks = looks.into_iter().zip([LIGHT, DARK, LIGHT, DARK].into_iter().zip(fields()));
        // The card of a person is a dialog.
        let cards = ["fafafb", "222226"].into_iter().cycle();
        for ((colors, ((gray, least), (grays, selected))), card) in
            colors.iter().zip(looks).zip(cards)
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

    /// How people see a color with all cones, without the red ones and without the green ones, by Machado, Oliveira and
    /// Fernandes (2009). The numbers work on linear light.
    const SIGHTS: [[[f64; 3]; 3]; 3] = [
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        [
            [0.152_286, 1.052_583, -0.204_868],
            [0.114_503, 0.786_281, 0.099_216],
            [-0.003_882, -0.048_116, 1.051_998],
        ],
        [
            [0.367_322, 0.860_646, -0.227_968],
            [0.280_085, 0.672_501, 0.047_413],
            [-0.011_820, 0.042_940, 0.968_881],
        ],
    ];

    fn times(matrix: [[f64; 3]; 3], [one, two, three]: [f64; 3]) -> [f64; 3] {
        matrix.map(|row| row[0].mul_add(one, row[1].mul_add(two, row[2] * three)))
    }

    /// A color in Oklab, where a distance is close to the difference that people see.
    fn oklab(color: &str, sight: [[f64; 3]; 3]) -> [f64; 3] {
        let linear = parts(color).map(|part| {
            if part <= 0.040_45 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
        });
        let seen = times(sight, linear).map(|part| part.clamp(0.0, 1.0));
        let cones = [
            [0.412_221_470_8, 0.536_332_536_3, 0.051_445_992_9],
            [0.211_903_498_2, 0.680_699_545_1, 0.107_396_956_6],
            [0.088_302_461_9, 0.281_718_837_6, 0.629_978_700_5],
        ];
        let lab = [
            [0.210_454_255_3, 0.793_617_785_0, -0.004_072_046_8],
            [1.977_998_495_1, -2.428_592_205_0, 0.450_593_709_9],
            [0.025_804_013_1, 0.782_771_766_2, -0.808_675_766_0],
        ];
        times(lab, times(cones, seen).map(f64::cbrt))
    }

    #[test]
    fn a_few_colors_stay_different_for_everybody() {
        for (look, colors) in colors(".few-colors ", FEW).into_iter().enumerate() {
            for (index, one) in colors.iter().enumerate() {
                for two in &colors[..index] {
                    // The nearest of the 24 usual colors are 0.003 apart for the last two.
                    for (sight, least) in SIGHTS.into_iter().zip([0.09, 0.045, 0.045]) {
                        let (a, b) = (oklab(one, sight), oklab(two, sight));
                        let distance = [0, 1, 2].map(|part| (a[part] - b[part]).powi(2));
                        let distance = distance.iter().sum::<f64>().sqrt();
                        assert!(distance >= least, "{one} and {two} in look {look}: {distance:.3}");
                    }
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
