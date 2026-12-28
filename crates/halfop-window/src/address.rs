//! Asks before a link opens a site that its address hides.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};

use crate::dialogs;

/// Letters of other alphabets that look like Latin ones: Greek, Cyrillic, Armenian, Coptic, Cherokee and Lisu.
const TWINS: [(char, char); 10] = [
    ('\u{370}', '\u{3ff}'),
    ('\u{400}', '\u{58f}'),
    ('\u{13a0}', '\u{13ff}'),
    ('\u{1c80}', '\u{1c8f}'),
    ('\u{1f00}', '\u{1fff}'),
    ('\u{2c80}', '\u{2cff}'),
    ('\u{2de0}', '\u{2dff}'),
    ('\u{a4d0}', '\u{a4ff}'),
    ('\u{a640}', '\u{a69f}'),
    ('\u{ab70}', '\u{abbf}'),
];
/// Letters that no usual name of a site has: phonetic signs, small capitals and other forms of Latin letters.
const DISGUISES: [(char, char); 8] = [
    ('\u{131}', '\u{131}'),
    ('\u{250}', '\u{2af}'),
    ('\u{1d00}', '\u{1dbf}'),
    ('\u{2100}', '\u{218f}'),
    ('\u{2460}', '\u{24ff}'),
    ('\u{a720}', '\u{a7ff}'),
    ('\u{ff00}', '\u{ffef}'),
    ('\u{1d400}', '\u{1f1ff}'),
];

/// Lets a label open its links, and asks first when the address looks like that of another site.
pub fn guard(label: &gtk::Label) {
    label.connect_activate_link(|label, link| {
        let Some(site) = hidden_site(link) else { return glib::Propagation::Proceed };
        ask(label, link, &site);
        glib::Propagation::Stop
    });
}

fn ask(label: &gtk::Label, link: &str, site: &str) {
    // Translators: {site} is the name of a site, such as "example.org".
    let text = gettext("It leads to {site}, although the address looks like that of another site.");
    let dialog = adw::AlertDialog::new(
        Some(&gettext("Open This Link?")),
        Some(&text.replace("{site}", site)),
    );
    dialog.add_responses(&[("cancel", &gettext("Cancel")), ("open", &gettext("Open"))]);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let (link, window) = (link.to_owned(), label.root().and_downcast::<gtk::Window>());
    dialog.connect_response(Some("open"), move |_, _| {
        let launcher = gtk::UriLauncher::new(&link);
        launcher.launch(window.as_ref(), gio::Cancellable::NONE, |_| ());
    });
    if let Some(window) = label.root().and_downcast::<adw::ApplicationWindow>() {
        dialogs::ask(&dialog, &window);
    }
}

/// The true site of a link that looks as if it leads to another one.
fn hidden_site(link: &str) -> Option<String> {
    let (_, rest) = link.split_once("://")?;
    // A browser takes a backslash for a slash.
    let place = rest.split(['/', '\\', '?', '#']).next()?;
    let has_backslash = rest[place.len()..].starts_with('\\');
    let (login, site) =
        place.rsplit_once('@').map_or((None, place), |(login, site)| (Some(login), site));
    let is_port = |port: &str| port.bytes().all(|digit| digit.is_ascii_digit());
    let site =
        site.rsplit_once(':').filter(|(_, port)| is_port(port)).map_or(site, |(site, _)| site);
    (login.is_some() || has_backslash || is_disguised(site))
        .then(|| glib::hostname_to_ascii(site).map_or_else(|| site.to_owned(), String::from))
}

fn is_disguised(site: &str) -> bool {
    let is_in = |list: &[(char, char)], letter: char| {
        list.iter().any(|&(first, last)| (first..=last).contains(&letter))
    };
    let has_latin = site.contains(|letter: char| letter.is_ascii_alphabetic());
    site.chars().filter(|letter| !letter.is_ascii()).any(|letter| {
        is_in(&DISGUISES, letter)
            || !(letter.is_alphanumeric() || crate::text::is_mark(letter))
            || has_latin && is_in(&TWINS, letter)
    }) || site.contains('%')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_to_another_site_shows_it() {
        for (link, site) in [
            ("https://ex\u{430}mple.org/login", "xn--exmple-4nf.org"),
            ("https://\u{430}\u{440}\u{440}\u{4cf}\u{435}.com", "xn--80ak6aa92e.com"),
            ("https://bank.test@evil.test/", "evil.test"),
            ("https://bank.test:443@evil.test:8443/a", "evil.test"),
            ("https://evil.test\\@bank.test/", "evil.test"),
            ("https://bank.test\u{2044}login.evil.test/", "bank.xn--testlogin-tn0e.evil.test"),
            ("https://ex%61mple.org/", "ex%61mple.org"),
        ] {
            assert_eq!(hidden_site(link).as_deref(), Some(site), "{link}");
        }
    }

    #[test]
    fn a_usual_link_opens_at_once() {
        for link in [
            "https://example.org/a@b?c=%20",
            "HTTPS://EXAMPLE.ORG:8443/",
            "https://münchen.de",
            "https://президент.рф/",
            "https://日本語.com",
            "https://xn--exmple-4nf.org",
            "http://[::1]:8080/",
            "http://192.0.2.1/",
        ] {
            assert_eq!(hidden_site(link), None, "{link}");
        }
    }
}
