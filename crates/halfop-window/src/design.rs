//! Checks the rules in `docs/design.md` that a program can measure.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const STYLE: &str = include_str!("style.css");
const SPACES: [u32; 7] = [0, 1, 2, 6, 12, 18, 24];
/// The grays of `libadwaita` 1.10 behind text: messages, window, sidebar.
pub const LIGHT: [&str; 3] = ["ffffff", "fafafb", "ebebed"];
pub const DARK: [&str; 3] = ["1d1d20", "222226", "2e2e32"];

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
    let mut folders = vec![folder.clone()];
    let mut found = Vec::new();
    while let Some(next) = folders.pop() {
        for file in fs::read_dir(next).unwrap() {
            let path = file.unwrap().path();
            let is_test = ["design", "tests"].iter().any(|name| path.file_stem().unwrap() == *name);
            if is_test {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|end| end == "rs") {
                let text = fs::read_to_string(&path).unwrap();
                let code = text.split("#[cfg(test)]").next().unwrap().to_owned();
                let name = path.strip_prefix(&folder).unwrap().to_string_lossy().into_owned();
                found.push((name, code));
            }
        }
    }
    found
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

/// A gray field or a selected row, which has a part of the text color in its background.
pub fn raised(gray: &str, text: &str, part: f64) -> Parts {
    let (gray, text) = (parts(gray), parts(text));
    [0, 1, 2].map(|index| text[index].mul_add(part, gray[index] * (1.0 - part)))
}

/// The backgrounds of the message field in light, in dark, and with high contrast in both.
pub fn fields() -> [Parts; 4] {
    let (texts, [normal, high]) = (color("--text"), percents("--raised"));
    [
        raised(LIGHT[0], &texts[0], normal),
        raised(DARK[0], &texts[1], normal),
        raised(LIGHT[0], &texts[2], high),
        raised(DARK[0], &texts[3], high),
    ]
}

/// The menus of the library in the same order as the fields, and their marked rows.
fn menus() -> [[Parts; 2]; 4] {
    let texts = color("--text");
    [0, 1, 2, 3].map(|index| {
        let gray = if index % 2 == 0 { "ffffff" } else { "36363a" };
        [parts(gray), raised(gray, &texts[index], 0.1)]
    })
}

/// A part of a color, first in the usual style and then with high contrast.
fn percents(name: &str) -> [f64; 2] {
    let values: Vec<_> = properties()
        .into_iter()
        .filter(|(property, _)| property == name)
        .map(|(_, value)| value.trim_end_matches('%').parse::<f64>().unwrap() / 100.0)
        .collect();
    values.try_into().unwrap_or_else(|values| panic!("{name} has the values {values:?}"))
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

/// A form or a question of an open dialog is a page of it, and any other dialog closes the one before it.
#[test]
fn one_door_opens_every_dialog() {
    for (name, code) in sources() {
        if name != "dialogs.rs" {
            assert!(!code.contains(".present(Some("), "{name} opens a dialog past dialogs.rs");
            assert!(!code.contains("FileDialog"), "{name} opens a window above the dialog");
        }
    }
}

/// The first of the ten rules: no colored line at the side of a row.
#[test]
fn no_row_has_a_line_at_its_side() {
    for (name, value) in properties() {
        let is_side = ["border-left", "border-right", "border-inline", "border-color"]
            .iter()
            .any(|side| name.starts_with(side));
        assert!(!is_side, "{name}: {value}");
    }
}

/// Everything that loads has the same gray shapes, so nothing else says that it waits.
#[test]
fn one_skeleton_stands_for_everything_that_loads() {
    for (name, code) in sources() {
        assert!(!code.contains("SpinnerPaintable"), "{name} has a loading page of its own");
        let draws = code.contains("DrawingArea") && code.contains("\"skeleton\"");
        assert!(name == "skeleton.rs" || !draws, "{name} draws shapes of its own");
    }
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
            "font-size" => assert_eq!(value, "0.82em"),
            "font-weight" => assert!(["normal", "600"].contains(&value.as_str()), "{value}"),
            // Only the setting for code uses another font, and it is the one of the desktop.
            "font-family" => assert_eq!(value, "var(--monospace-font-family)"),
            "font" | "letter-spacing" | "text-transform" => {
                panic!("the desktop decides {name}")
            }
            _ => {}
        }
    }
}

#[test]
fn color_is_only_where_the_rules_allow_it() {
    for (name, value) in properties() {
        let is_flat = !value.contains("gradient") && (!name.contains("shadow") || value == "none");
        assert!(is_flat, "{name}: {value}");
        assert!(name != "opacity" && name != "filter", "{name}: {value}");
        let has_own_color =
            value.contains('#') || value.contains("rgb(") || value.contains("rgba(");
        // The people have a test of their own.
        assert!(!has_own_color || name == "color" || name.starts_with("--"), "{name}: {value}");
    }
    for line in STYLE.lines().filter(|line| line.contains("{ color: #")) {
        let line = line.trim_start();
        assert!(line.starts_with(".person-") || line.starts_with(".few-colors "), "{line}");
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
fn text_is_readable_on_gray_fields() {
    let (texts, quiets) = (color("--text"), color("--quiet"));
    let least = [4.5, 4.5, 7.0, 7.0];
    for (index, field) in fields().into_iter().enumerate() {
        for text in [&texts[index], &quiets[index]] {
            let contrast = contrast(parts(text), field);
            assert!(contrast >= least[index], "{text} on {field:.2?}: {contrast:.2}");
        }
        // The library makes a selected row, which is darker below the mouse pointer.
        let sidebar = if index % 2 == 0 { LIGHT[2] } else { DARK[2] };
        let contrast = contrast(parts(&texts[index]), raised(sidebar, &texts[index], 0.13));
        assert!(contrast >= least[index], "a selected row: {contrast:.2}");
    }
    assert!(STYLE.contains(".chats > row:selected .quiet { color: var(--text); }"));
}

#[test]
fn text_is_readable_in_menus() {
    let (texts, quiets) = (color("--text"), color("--quiet"));
    let least = [4.5, 4.5, 7.0, 7.0];
    for (index, [gray, marked]) in menus().into_iter().enumerate() {
        for (text, background) in [(&texts, gray), (&texts, marked), (&quiets, gray)] {
            let contrast = contrast(parts(&text[index]), background);
            assert!(contrast >= least[index], "{} on {background:.2?}: {contrast:.2}", text[index]);
        }
    }
    assert!(STYLE.contains(".suggestions > row:selected .quiet { color: var(--text); }"));
}

/// An accent color as the library uses it for text: the same hue with a limit for its lightness in `Oklab`.
fn accent_text(accent: &str, is_dark: bool) -> Parts {
    let linear = parts(accent).map(|value| {
        if value <= 0.040_45 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
    });
    let sum = |weights: Parts, values: Parts| weights.iter().zip(values).map(|(a, b)| a * b).sum();
    let cones = [
        [0.412_221, 0.536_333, 0.051_446],
        [0.211_903, 0.680_700, 0.107_397],
        [0.088_302, 0.281_719, 0.629_979],
    ]
    .map(|weights| f64::cbrt(sum(weights, linear)));
    let lightness: f64 = sum([0.210_454, 0.793_618, -0.004_072], cones);
    let a: f64 = sum([1.977_998, -2.428_592, 0.450_594], cones);
    let b: f64 = sum([0.025_904, 0.782_772, -0.808_676], cones);
    let lightness = if is_dark { lightness.max(0.85) } else { lightness.min(0.5) };
    let cones = [
        0.396_338_f64.mul_add(a, 0.215_804_f64.mul_add(b, lightness)),
        (-0.105_561_f64).mul_add(a, (-0.063_854_f64).mul_add(b, lightness)),
        (-0.089_484_f64).mul_add(a, (-1.291_486_f64).mul_add(b, lightness)),
    ]
    .map(|value| value.powi(3));
    [
        [4.076_742, -3.307_712, 0.230_970],
        [-1.268_438, 2.609_757, -0.341_319],
        [-0.004_196, -0.703_419, 1.707_615],
    ]
    .map(|weights| {
        let value: f64 = f64::clamp(sum(weights, cones), 0.0, 1.0);
        if value <= 0.003_130_8 {
            value * 12.92
        } else {
            1.055_f64.mul_add(value.powf(1.0 / 2.4), -0.055)
        }
    })
}

#[test]
fn the_nick_of_the_user_and_links_are_readable_in_each_accent() {
    // The color of the library for the usual blue is `#0461be`.
    let blue = accent_text("3584e4", false).map(|value| (value * 255.0).round());
    assert_eq!(blue, [4.0, 97.0, 190.0]);
    for accent in ACCENTS {
        for (is_dark, gray, field) in [(false, LIGHT[0], fields()[0]), (true, DARK[0], fields()[1])]
        {
            // The nick also stands in the list of members, on the gray of a sidebar.
            let sidebar = parts(if is_dark { DARK[2] } else { LIGHT[2] });
            for background in [parts(gray), field, sidebar] {
                let contrast = contrast(accent_text(accent, is_dark), background);
                assert!(contrast >= 4.5, "{accent} on {background:.2?}: {contrast:.2}");
            }
        }
    }
}

#[test]
fn a_count_is_readable_in_each_accent() {
    for (part, least) in percents("--pill").into_iter().zip([4.5, 7.0]) {
        for accent in ACCENTS {
            let contrast = contrast([1.0; 3], parts(accent).map(|value| value * part));
            assert!(contrast >= least, "white on {accent}: {contrast:.2}");
        }
    }
}

/// The space at the left of an area, which is its margin and its padding.
fn left(selector: &str) -> u32 {
    let spaces = STYLE
        .lines()
        .filter_map(|line| line.split_once(" { "))
        .filter(|(name, _)| name.split(", ").any(|name| name == selector));
    let mut left = 0;
    for part in spaces.flat_map(|(_, rules)| rules.split(';')) {
        let Some((name, value)) = part.trim().split_once(": ") else { continue };
        if ["margin", "padding"].contains(&name) {
            let values: Vec<_> = value.split(' ').collect();
            let left_value = values[if values.len() == 4 { 3 } else { values.len().min(2) - 1 }];
            left += left_value.trim_end_matches("px").parse::<u32>().unwrap();
        }
    }
    left
}

#[test]
fn a_conversation_has_one_left_edge() {
    for area in [".line", ".rule", ".rule.new", ".above", ".field", ".empty"] {
        assert_eq!(left(area), 24, "{area}");
    }
}

#[test]
fn the_rows_of_the_lists_have_the_height_of_the_library() {
    let own = |line: &&str| line.contains(".messages") || line.contains(".results");
    for line in STYLE.lines().filter(|line| line.contains("> row") && !own(line)) {
        assert!(!line.contains("height") && !line.contains("padding"), "{line}");
    }
    for (file, class) in [("sidebar.rs", "chats"), ("lists.rs", "members")] {
        let (_, code) = sources().into_iter().find(|(name, _)| name == file).unwrap();
        assert!(code.contains("\"navigation-sidebar\""), "the list of {class}");
    }
}

#[test]
fn a_form_and_a_problem_have_the_widgets_of_the_library() {
    // Each of these would need sizes and gaps of its own.
    let own =
        ["Grid::", "gtk::Entry", "gtk::PasswordEntry", "CheckButton", "DropDown", "gtk::Switch"];
    for (file, code) in sources() {
        for widget in own {
            assert!(!code.contains(widget), "{file} has a {widget}");
        }
    }
    for widget in ["preferences", "banner", "statuspage", "dialog", "headerbar", "pill {"] {
        assert!(!STYLE.contains(widget), "a style for {widget}");
    }
}

#[test]
fn corners_are_as_round_as_in_the_library() {
    for (name, value) in properties() {
        if name.contains("radius") {
            assert!(["0", "6px", "9px"].contains(&value.as_str()), "{name}: {value}");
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
    for area in [".chats", ".messages", ".results", ".members", ".field", ".full-topic"] {
        assert!(areas.contains(area), "{area} has the transparent text of the library");
    }
}

/// Without this rule, old pixels stay in the window. The picture of the folded lists shows them.
#[test]
fn text_that_moves_is_redrawn_as_a_whole() {
    let rule = "color-mix(in srgb, var(--text) 0.4%, transparent)";
    let areas = STYLE.lines().find(|line| line.contains(rule)).unwrap();
    for area in [
        ".chats label:not(.count)",
        ".messages label",
        ".search label",
        ".members label",
        ".topic label",
        ".name",
    ] {
        assert!(areas.contains(area), "{area}");
    }
}

/// A label that can lose the end of its text shows all of it in a tooltip.
#[test]
fn each_text_that_can_be_cut_has_a_hint() {
    // The topic has a button that shows it. The field has the nick of the user, and the name of the chat above it.
    let known = [("header.rs", 1), ("field.rs", 2)];
    for (file, code) in sources() {
        let cut = code.matches("EllipsizeMode::End").count();
        let without = known.iter().find(|(name, _)| *name == file).map_or(0, |(_, count)| *count);
        assert_eq!(cut, code.matches("explain_cut(&").count() + without, "{file}");
    }
}

#[test]
fn the_rows_of_the_library_keep_their_own_classes() {
    for (file, code) in sources() {
        for start in code.split("adw::").skip(1) {
            let Some((name, rest)) = start.split_once("::builder()") else { continue };
            let chain = rest.split(';').next().unwrap();
            // An action row has no classes of its own.
            let has_own = name.ends_with("Row") && name != "ActionRow";
            let is_wrong = has_own && chain.contains(".css_classes(");
            assert!(!is_wrong, "{file}: {name} loses its height and its frame with css_classes");
        }
    }
}

#[test]
fn each_icon_is_known_and_each_icon_button_has_a_name() {
    let known = BTreeSet::from([
        "avatar-default-symbolic",
        "chat-message-new-symbolic",
        "contact-new-symbolic",
        "dialog-warning-symbolic",
        "document-edit-symbolic",
        "edit-undo-symbolic",
        "go-down-symbolic",
        "go-next-symbolic",
        "go-previous-symbolic",
        "input-keyboard-symbolic",
        "list-add-symbolic",
        "mail-unread-symbolic",
        "network-offline-symbolic",
        "network-server-symbolic",
        "non-starred-symbolic",
        "notifications-disabled-symbolic",
        "open-menu-symbolic",
        "pan-down-symbolic",
        "pan-end-symbolic",
        "preferences-system-notifications-symbolic",
        "preferences-system-privacy-symbolic",
        "process-stop-symbolic",
        "software-update-available-symbolic",
        "starred-symbolic",
        "system-search-symbolic",
        "system-users-symbolic",
        "user-bookmarks-symbolic",
        "view-refresh-symbolic",
        "view-more-symbolic",
        "user-trash-symbolic",
        "x-office-calendar-symbolic",
    ]);
    for (file, code) in sources() {
        let icons: Vec<_> = code.split('"').filter(|text| text.ends_with("-symbolic")).collect();
        for icon in &icons {
            assert!(known.contains(icon), "{file} uses {icon}");
        }
        let buttons = code.matches(".icon_name(\"").count();
        assert!(code.matches("tooltip_text(gettext(").count() >= buttons, "{file}");
        assert!(code.matches("Property::Label(").count() >= buttons, "{file}");
    }
}
