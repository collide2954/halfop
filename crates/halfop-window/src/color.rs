//! The colors that people give their messages, changed so far that each of them can be read.

use adw::prelude::*;
use gtk::glib;

/// Red, green and blue.
/// The part of the accent color behind a text that a search found.
pub const MARK: f32 = 0.25;

pub type Color = [u8; 3];

/// The colors of the codes 0 to 98, from <https://modern.ircdocs.horse/formatting.html>.
const TABLE: [u32; 99] = [
    0xff_ffff, 0x00_0000, 0x00_007f, 0x00_9300, 0xff_0000, 0x7f_0000, 0x9c_009c, 0xfc_7f00,
    0xff_ff00, 0x00_fc00, 0x00_9393, 0x00_ffff, 0x00_00fc, 0xff_00ff, 0x7f_7f7f, 0xd2_d2d2,
    0x47_0000, 0x47_2100, 0x47_4700, 0x32_4700, 0x00_4700, 0x00_472c, 0x00_4747, 0x00_2747,
    0x00_0047, 0x2e_0047, 0x47_0047, 0x47_002a, 0x74_0000, 0x74_3a00, 0x74_7400, 0x51_7400,
    0x00_7400, 0x00_7449, 0x00_7474, 0x00_4074, 0x00_0074, 0x4b_0074, 0x74_0074, 0x74_0045,
    0xb5_0000, 0xb5_6300, 0xb5_b500, 0x7d_b500, 0x00_b500, 0x00_b571, 0x00_b5b5, 0x00_63b5,
    0x00_00b5, 0x75_00b5, 0xb5_00b5, 0xb5_006b, 0xff_0000, 0xff_8c00, 0xff_ff00, 0xb2_ff00,
    0x00_ff00, 0x00_ffa0, 0x00_ffff, 0x00_8cff, 0x00_00ff, 0xa5_00ff, 0xff_00ff, 0xff_0098,
    0xff_5959, 0xff_b459, 0xff_ff71, 0xcf_ff60, 0x6f_ff6f, 0x65_ffc9, 0x6d_ffff, 0x59_b4ff,
    0x59_59ff, 0xc4_59ff, 0xff_66ff, 0xff_59bc, 0xff_9c9c, 0xff_d39c, 0xff_ff9c, 0xe2_ff9c,
    0x9c_ff9c, 0x9c_ffdb, 0x9c_ffff, 0x9c_d3ff, 0x9c_9cff, 0xdc_9cff, 0xff_9cff, 0xff_94d3,
    0x00_0000, 0x13_1313, 0x28_2828, 0x36_3636, 0x4d_4d4d, 0x65_6565, 0x81_8181, 0x9f_9f9f,
    0xbc_bcbc, 0xe2_e2e2, 0xff_ffff,
];

/// How the desktop shows text at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub is_dark: bool,
    pub has_high_contrast: bool,
}

impl Theme {
    pub fn current() -> Self {
        let style = adw::StyleManager::default();
        Self { is_dark: style.is_dark(), has_high_contrast: style.is_high_contrast() }
    }

    /// The color of usual text. It is `--text` in the style sheet.
    pub const fn text(self) -> Color {
        match (self.is_dark, self.has_high_contrast) {
            (true, _) => [255, 255, 255],
            (false, false) => [0x33, 0x33, 0x38],
            (false, true) => [0, 0, 6],
        }
    }

    /// The color behind a message.
    pub const fn background(self) -> Color {
        if self.is_dark { [0x1d, 0x1d, 0x20] } else { [255, 255, 255] }
    }

    /// The color behind a mention that leaves the least contrast, whatever the accent of the desktop is.
    const fn tint(self) -> Color {
        if self.is_dark { [0x3a, 0x35, 0x20] } else { [0xe2, 0xdf, 0xf3] }
    }

    const fn least_contrast(self) -> f64 {
        if self.has_high_contrast { 7.0 } else { 4.5 }
    }

    /// The nearest color that people can read. Without a background, the text stands directly in a message.
    pub fn readable(self, text: Color, background: Option<Color>) -> Color {
        const STEPS: u16 = 20;
        let background = background.unwrap_or_else(|| self.tint());
        let [black, white] = [[0; 3], [255; 3]];
        let end =
            if contrast(black, background) > contrast(white, background) { black } else { white };
        let mix = |step: u16| {
            let part = |place: usize| {
                let sum = u16::from(text[place]) * (STEPS - step) + u16::from(end[place]) * step;
                u8::try_from(sum / STEPS).unwrap_or(u8::MAX)
            };
            [part(0), part(1), part(2)]
        };
        let is_readable = |color: &Color| contrast(*color, background) >= self.least_contrast();
        (0..STEPS).map(mix).find(is_readable).unwrap_or(end)
    }
}

/// The color of a code. The code 99 stands for the usual color.
pub fn from_code(digits: &str) -> Option<Color> {
    let place = digits.parse::<usize>().ok()?;
    let [_, red, green, blue] = TABLE.get(place)?.to_be_bytes();
    Some([red, green, blue])
}

/// A color with six hexadecimal digits.
pub fn from_hex(digits: &str) -> Option<Color> {
    let [_, red, green, blue] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    (digits.len() == 6).then_some([red, green, blue])
}

pub fn to_hex([red, green, blue]: Color) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// The contrast of two colors, as the accessibility guidelines for the web define it.
pub fn contrast(one: Color, two: Color) -> f64 {
    let (one, two) = (luminance(one), luminance(two));
    (one.max(two) + 0.05) / (one.min(two) + 0.05)
}

fn luminance(color: Color) -> f64 {
    let [red, green, blue] = color.map(|part| {
        let value = f64::from(part) / 255.0;
        if value <= 0.040_45 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    });
    0.2126_f64.mul_add(red, 0.7152_f64.mul_add(green, 0.0722 * blue))
}

/// Runs an action when the desktop changes between light and dark, or changes its contrast.
pub fn connect_changed(action: impl Fn() + Clone + 'static) {
    let style = adw::StyleManager::default();
    for property in ["dark", "high-contrast"] {
        let action = action.clone();
        style.connect_notify_local(Some(property), move |_, _: &glib::ParamSpec| action());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::{DARK, LIGHT, message_backgrounds, parts};

    const THEMES: [Theme; 4] = [
        Theme { is_dark: false, has_high_contrast: false },
        Theme { is_dark: true, has_high_contrast: false },
        Theme { is_dark: false, has_high_contrast: true },
        Theme { is_dark: true, has_high_contrast: true },
    ];

    fn table() -> impl Iterator<Item = Color> {
        (0..99).map(|code| from_code(&code.to_string()).unwrap())
    }

    #[test]
    fn a_code_and_a_number_have_their_color() {
        assert_eq!(from_code("04"), Some([255, 0, 0]));
        assert_eq!(from_code("98"), Some([255, 255, 255]));
        assert_eq!(from_code("99"), None);
        assert_eq!(from_hex("ff8000"), Some([255, 128, 0]));
        assert_eq!(from_hex("ff80"), None);
        assert_eq!(to_hex([255, 128, 0]), "#ff8000");
    }

    #[test]
    fn each_color_can_be_read_in_a_message() {
        for theme in THEMES {
            let gray = if theme.is_dark { DARK[0] } else { LIGHT[0] };
            assert_eq!(to_hex(theme.background()), format!("#{gray}"));
            for color in table() {
                let shown = theme.readable(color, None);
                for background in message_backgrounds(gray) {
                    let contrast = crate::design::contrast(
                        parts(to_hex(shown).trim_start_matches('#')),
                        background,
                    );
                    assert!(contrast >= theme.least_contrast(), "{color:?} {shown:?} {contrast}");
                }
            }
        }
    }

    #[test]
    fn each_color_can_be_read_on_another_one() {
        for theme in THEMES {
            for (text, background) in table().flat_map(|one| table().map(move |two| (one, two))) {
                let shown = contrast(theme.readable(text, Some(background)), background);
                let best = contrast([0; 3], background).max(contrast([255; 3], background));
                assert!(
                    shown >= theme.least_contrast().min(best),
                    "{text:?} {background:?} {shown}"
                );
            }
        }
    }

    #[test]
    fn a_readable_color_stays_as_it_is() {
        assert_eq!(THEMES[0].readable([0x7f, 0, 0], None), [0x7f, 0, 0]);
        assert_eq!(THEMES[1].readable([255, 255, 0], None), [255, 255, 0]);
        assert_eq!(THEMES[0].readable([255, 0, 0], Some([255, 255, 255])), [229, 0, 0]);
    }
}
