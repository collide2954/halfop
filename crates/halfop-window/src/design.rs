//! Checks the rules in `docs/design.md` that a program can measure.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const STYLE: &str = include_str!("style.css");
const SPACES: [u32; 8] = [0, 1, 2, 3, 6, 12, 18, 24];
/// The grays of `libadwaita` 1.10 behind text: messages, window, sidebar.
const LIGHT: [&str; 3] = ["ffffff", "fafafb", "ebebed"];
const DARK: [&str; 3] = ["1d1d20", "222226", "2e2e32"];

/// The accent colors of GNOME. A mention has 14% of one of them behind its text.
const ACCENTS: [&str; 9] =
    ["3584e4", "2190a4", "3a944a", "c88800", "ed5b00", "e62d42", "d56199", "9141ac", "6f8396"];
const TINT: f64 = 0.14;

/// The rules of the style sheet without comments, as pairs of a property and its value.
fn properties() -> Vec<(String, String)> {
    let mut style = String::new();
    for part in STYLE.split("/*") {
        style.push_str(part.split_once("*/").map_or(part, |(_, rest)| rest));
    }
    style
        .split(['{', '}', ';'])
        .filter_map(|part| part.split_once(": "))
        .filter(|(name, _)| !name.contains(['.', '>', '@', '(']))
        .map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned()))
        .collect()
}

/// The code of the window without this file, and without tests.
fn sources() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = fs::read_dir(folder).unwrap().map(|file| file.unwrap().path());
    files
        .filter(|path| path.extension().is_some_and(|end| end == "rs"))
        .filter(|path| !path.ends_with("design.rs"))
        .map(|path| {
            let text = fs::read_to_string(&path).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap().to_owned();
            (path.file_name().unwrap().to_string_lossy().into_owned(), code)
        })
        .collect()
}

/// The numbers directly after each place of a text.
fn numbers_after(code: &str, start: &str) -> Vec<u32> {
    let numbers = code
        .split(start)
        .skip(1)
        .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect::<String>());
    numbers.filter_map(|number| number.parse().ok()).collect()
}

/// The red, green and blue of a color, each from 0 to 1.
pub type Parts = [f64; 3];

pub fn parts(color: &str) -> Parts {
    [0, 2, 4]
        .map(|start| f64::from(u8::from_str_radix(&color[start..start + 2], 16).unwrap()) / 255.0)
}

/// A message in its usual gray, and as a mention in each accent color.
pub fn message_backgrounds(gray: &str) -> Vec<Parts> {
    let gray = parts(gray);
    let tint = |accent: &str| {
        let accent = parts(accent);
        [0, 1, 2].map(|part| accent[part].mul_add(TINT, gray[part] * (1.0 - TINT)))
    };
    std::iter::once(gray).chain(ACCENTS.map(tint)).collect()
}

/// The value of a color in the light style, in the dark style, and with high contrast in both.
fn color(name: &str) -> [String; 4] {
    let values: Vec<_> = properties()
        .into_iter()
        .filter(|(property, _)| property == name)
        .map(|(_, value)| value.trim_start_matches('#').to_owned())
        .collect();
    values.try_into().unwrap_or_else(|values| panic!("{name} has the values {values:?}"))
}

pub fn contrast(one: Parts, two: Parts) -> f64 {
    let luminance = |color: Parts| {
        let [red, green, blue] = color.map(|value| {
            if value <= 0.040_45 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        });
        0.2126_f64.mul_add(red, 0.7152_f64.mul_add(green, 0.0722 * blue))
    };
    let (one, two) = (luminance(one), luminance(two));
    (one.max(two) + 0.05) / (one.min(two) + 0.05)
}

#[test]
fn each_space_is_on_the_scale() {
    for (name, value) in properties() {
        if !["margin", "padding", "border-spacing"].iter().any(|space| name.starts_with(space)) {
            continue;
        }
        for part in value.split(' ') {
            let pixels = part.trim_end_matches("px").parse().unwrap_or(u32::MAX);
            assert!(SPACES.contains(&pixels), "{name}: {value}");
        }
    }
    for (file, code) in sources() {
        let starts = [
            "margin_top(",
            "margin_bottom(",
            "margin_start(",
            "margin_end(",
            "spacing(",
            "Orientation::Horizontal, ",
            "Orientation::Vertical, ",
        ];
        for number in starts.iter().flat_map(|start| numbers_after(&code, start)) {
            assert!(SPACES.contains(&number), "{file} has a space of {number}");
        }
    }
}

#[test]
fn there_are_two_sizes_and_two_weights() {
    for (name, value) in properties() {
        match name.as_str() {
            "font-size" => assert_eq!(value, "0.9em"),
            "font-weight" => assert!(["normal", "600"].contains(&value.as_str()), "{value}"),
            "font" | "font-family" | "letter-spacing" | "text-transform" => {
                panic!("the desktop decides {name}")
            }
            _ => {}
        }
    }
}

#[test]
fn color_is_only_where_the_rules_allow_it() {
    for (name, value) in properties() {
        assert!(!value.contains("gradient") && !name.contains("shadow"), "{name}: {value}");
        assert!(name != "opacity" && name != "filter", "{name}: {value}");
        let has_own_color =
            value.contains('#') || value.contains("rgb(") || value.contains("rgba(");
        // The people have a test of their own.
        assert!(!has_own_color || name == "color" || name.starts_with("--"), "{name}: {value}");
    }
    for line in STYLE.lines().filter(|line| line.contains("{ color: #")) {
        assert!(line.trim_start().starts_with(".person-"), "{line}");
    }
    for (file, code) in sources() {
        for class in ["dim-label", "card", "boxed-list", "title-1", "title-2", "accent", "opacity("]
        {
            assert!(!code.contains(&format!("\"{class}")), "{file} uses {class}");
        }
    }
}

#[test]
fn text_is_readable_everywhere() {
    for name in ["--text", "--quiet"] {
        let grays = [(LIGHT, 4.5), (DARK, 4.5), (LIGHT, 7.0), (DARK, 7.0)];
        for (color, (grays, least)) in color(name).into_iter().zip(grays) {
            let messages = message_backgrounds(grays[0]);
            for background in messages.into_iter().chain(grays.map(parts)) {
                let contrast = contrast(parts(&color), background);
                assert!(contrast >= least, "{name} {color} on {background:.2?}: {contrast:.2}");
            }
        }
    }
}

#[test]
fn no_text_is_transparent() {
    for (name, value) in properties() {
        assert!(name != "color" || !value.contains("transparent"), "{name}: {value}");
    }
    assert!(STYLE.contains(&format!("{:.0}%, transparent", TINT * 100.0)), "the tint of mentions");
    let areas = STYLE.lines().find(|line| line.ends_with("{ color: var(--text); }")).unwrap();
    for area in [".chats", ".messages", ".members", ".field", ".status", ".form"] {
        assert!(areas.contains(area), "{area} has the transparent text of the library");
    }
}

#[test]
fn each_icon_is_known_and_each_icon_button_has_a_name() {
    let known = BTreeSet::from(["open-menu-symbolic", "system-users-symbolic"]);
    for (file, code) in sources() {
        let icons = code.split("icon_name(\"").skip(1).filter_map(|rest| rest.split('"').next());
        let icons: Vec<_> = icons.collect();
        for icon in &icons {
            assert!(known.contains(icon), "{file} uses {icon}");
        }
        assert!(code.matches("tooltip_text(gettext(").count() >= icons.len(), "{file}");
        assert!(code.matches("Property::Label(").count() >= icons.len(), "{file}");
    }
}
