//! What the user can do with a message.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use halfop_link::{Chat, CopyFormat, Delivery, Kind, Line};

use crate::rows::Clock;
use crate::text;

/// An entry in the menu of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deed {
    Copy,
    CopyLink,
    /// Makes the message and those after it new again.
    Unsee,
    /// Removes the message from the own history.
    Delete,
    /// Opens the card of the person.
    Person,
    /// Opens the private chat with the person.
    Talk,
}

impl Deed {
    pub const ALL: [Self; 6] =
        [Self::Copy, Self::CopyLink, Self::Unsee, Self::Delete, Self::Person, Self::Talk];

    /// The name of its action.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::CopyLink => "copy-link",
            Self::Unsee => "unsee",
            Self::Delete => "delete",
            Self::Person => "person",
            Self::Talk => "talk",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Copy => gettext("_Copy"),
            Self::CopyLink => gettext("Copy _Link"),
            Self::Unsee => gettext("Mark as _Unread from Here"),
            Self::Delete => gettext("_Delete…"),
            // Translators: Opens the card of the person who wrote a message.
            Self::Person => gettext("_About This Person"),
            Self::Talk => gettext("_Private Chat"),
        }
    }

    /// The keys that do the same with a selected message.
    const fn keys(self) -> Option<&'static str> {
        match self {
            Self::Copy => Some("<Control>c"),
            Self::Person => Some("Return"),
            _ => None,
        }
    }

    /// The part of the menu that has the entry. The last one is about the person.
    const fn part(self) -> usize {
        match self {
            Self::Copy | Self::CopyLink => 0,
            Self::Unsee | Self::Delete => 1,
            Self::Person | Self::Talk => 2,
        }
    }
}

/// Whether a person sent the message. Only the name of a server has a dot.
pub fn is_from_person(line: &Line) -> bool {
    line.kind != Kind::Service && !line.nick.contains('.')
}

/// What is possible with these messages of a chat.
pub fn deeds(lines: &[Line], chat: &Chat, has_link: bool) -> Vec<Deed> {
    let [line] = lines else { return vec![Deed::Copy] };
    let mut deeds = vec![Deed::Copy];
    if has_link {
        deeds.push(Deed::CopyLink);
    }
    // Notices of services and own messages never count as unread, and neither does a request.
    if line.id <= chat.seen && line.kind.is_text() && !line.is_own && chat.request.is_none() {
        deeds.push(Deed::Unsee);
    }
    // A message without the confirmation of the server has buttons of its own.
    if line.delivery == Delivery::Sent {
        deeds.push(Deed::Delete);
    }
    if is_from_person(line) && !line.is_own {
        deeds.push(Deed::Person);
        if chat.is_channel {
            deeds.push(Deed::Talk);
        }
    }
    deeds
}

/// The menu with these entries for a message of this person.
pub fn menu(deeds: &[Deed], nick: &str) -> gio::Menu {
    let menu = gio::Menu::new();
    for part in 0..=2 {
        let section = gio::Menu::new();
        for deed in deeds.iter().filter(|deed| deed.part() == part) {
            let entry =
                gio::MenuItem::new(Some(&deed.label()), Some(&format!("message.{}", deed.name())));
            entry.set_attribute_value("accel", deed.keys().map(ToVariant::to_variant).as_ref());
            section.append_item(&entry);
        }
        if section.n_items() > 0 {
            menu.append_section((part == 2).then_some(nick), &section);
        }
    }
    menu
}

/// The text for the clipboard. One message gives only its text, and several give a line for each of them.
pub fn to_text(lines: &[Line], clock: &Clock, format: CopyFormat) -> String {
    let visible = |line: &Line| text::copy(&line.text, 0, usize::MAX);
    if lines.len() == 1 || format == CopyFormat::Text {
        return lines.iter().map(visible).collect::<Vec<_>>().join("\n");
    }
    let day = |line: &Line| clock.day_and_minute(line.time).0;
    let is_one_day = lines.windows(2).all(|pair| day(&pair[0]) == day(&pair[1]));
    let row = |line: &Line| {
        let time = match format {
            CopyFormat::TimeNickAndText if is_one_day => clock.minute(line.time) + " ",
            CopyFormat::TimeNickAndText => clock.dated(line.time) + " ",
            _ => String::new(),
        };
        // Programs for IRC write their logs in this way.
        let nick = if line.kind == Kind::Action {
            format!("* {}", line.nick)
        } else {
            format!("<{}>", line.nick)
        };
        format!("{time}{nick} {}", visible(line))
    };
    lines.iter().map(row).collect::<Vec<_>>().join("\n")
}

/// The question before a message goes from the own history.
pub fn question(delete: impl Fn() + 'static) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(
        Some(&gettext("Delete This Message?")),
        Some(&gettext("Only your copy goes. Others keep theirs.")),
    );
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("delete", &gettext("_Delete"));
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    dialog.connect_response(Some("delete"), move |_, _| delete());
    dialog
}

#[cfg(test)]
mod tests {
    use gtk::glib;
    use halfop_link::Section;

    use super::*;

    /// 28 December 2026, 20:14 in UTC.
    const START: i64 = 1_798_488_840_000;
    const DAY: i64 = 24 * 60 * 60 * 1000;

    fn line(nick: &str, kind: Kind, text: &str) -> Line {
        Line {
            id: 1,
            time: START,
            nick: nick.to_owned(),
            kind,
            text: text.to_owned(),
            is_own: nick == "ada",
            is_mention: false,
            delivery: Delivery::Sent,
        }
    }

    fn chat(name: &str) -> Chat {
        Chat {
            name: name.to_owned(),
            is_channel: name.starts_with('#'),
            is_joined: true,
            topic: String::new(),
            unread: 0,
            mentions: 0,
            seen: 0,
            mute: None,
            section: Section::Network,
            outside: None,
            request: None,
        }
    }

    #[test]
    fn the_menu_has_only_what_is_possible() {
        let of = |line: Line, name: &str| deeds(&[line], &chat(name), false);
        let ben = line("ben", Kind::Message, "hello");
        let person = [Deed::Copy, Deed::Delete, Deed::Person];
        assert_eq!(of(ben.clone(), "#rust"), [&person[..], &[Deed::Talk]].concat());
        assert_eq!(of(ben.clone(), "ben"), person, "the chat is private");
        let link = deeds(std::slice::from_ref(&ben), &chat("ben"), true);
        assert_eq!(link, [Deed::Copy, Deed::CopyLink, Deed::Delete, Deed::Person]);
        let of_ben = ben.clone();
        assert_eq!(deeds(&[ben.clone(), ben], &chat("#rust"), false), [Deed::Copy]);
        let own = line("ada", Kind::Message, "hello");
        assert_eq!(of(own.clone(), "#rust"), [Deed::Copy, Deed::Delete]);
        for delivery in [Delivery::Waiting, Delivery::Failed { reason: "Muted".to_owned() }] {
            assert_eq!(of(Line { delivery, ..own.clone() }, "#rust"), [Deed::Copy]);
        }
        let read = Chat { seen: 1, ..chat("ben") };
        let unread = [Deed::Copy, Deed::Unsee, Deed::Delete, Deed::Person];
        assert_eq!(deeds(std::slice::from_ref(&of_ben), &read, false), unread);
        let request = Chat { request: Some(of_ben.clone()), ..read.clone() };
        assert_eq!(deeds(&[of_ben], &request, false), person, "nobody counts it");
        for never_new in [own, line("ChanServ", Kind::Service, "Welcome")] {
            assert_eq!(deeds(&[never_new], &read, false), [Deed::Copy, Deed::Delete]);
        }
        let service = line("ChanServ", Kind::Service, "Welcome");
        assert_eq!(of(service, "#rust"), [Deed::Copy, Deed::Delete]);
    }

    #[test]
    fn the_actions_for_the_person_stand_below_the_nick() {
        let menu = menu(&[Deed::Copy, Deed::Delete, Deed::Talk], "ben");
        assert_eq!(menu.n_items(), 3);
        let heading = menu.item_attribute_value(2, "label", None).unwrap();
        assert_eq!(heading.str(), Some("ben"));
        assert_eq!(super::menu(&[Deed::Copy], "ben").n_items(), 1);
    }

    #[test]
    fn several_messages_have_their_times_and_nicks() {
        let clock = Clock { zone: glib::TimeZone::utc(), has_24_hours: true };
        let full = CopyFormat::TimeNickAndText;
        let one = line("ben", Kind::Message, "see \u{2}https://a.test/b/\u{2}");
        assert_eq!(to_text(std::slice::from_ref(&one), &clock, full), "see https://a.test/b/");
        let waves = line("ada", Kind::Action, "waves");
        let text = to_text(&[one.clone(), waves.clone()], &clock, full);
        assert_eq!(text, "20:14 <ben> see https://a.test/b/\n20:14 * ada waves");
        let short = |format| to_text(&[one.clone(), waves.clone()], &clock, format);
        assert_eq!(short(CopyFormat::NickAndText), "<ben> see https://a.test/b/\n* ada waves");
        assert_eq!(short(CopyFormat::Text), "see https://a.test/b/\nwaves");
        let later = Line { time: START + DAY, ..waves };
        let text = to_text(&[one, later], &clock, full);
        let ends: Vec<_> = text.lines().map(|line| line.split_once(' ').unwrap().1).collect();
        assert_eq!(ends, ["20:14 <ben> see https://a.test/b/", "20:14 * ada waves"]);
        assert_ne!(text.lines().next(), text.lines().nth(1));
        assert!(text.contains("28") && text.contains("29"), "both days are there: {text}");
    }
}
