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
    /// Keeps messages in the list of saved ones.
    Save,
    /// Changes the note of a saved message.
    Note,
    /// Takes messages from the list of saved ones.
    Unsave,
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
    pub const ALL: [Self; 9] = [
        Self::Copy,
        Self::CopyLink,
        Self::Save,
        Self::Note,
        Self::Unsave,
        Self::Unsee,
        Self::Delete,
        Self::Person,
        Self::Talk,
    ];

    /// The name of its action.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::CopyLink => "copy-link",
            Self::Save => "save",
            Self::Note => "note",
            Self::Unsave => "unsave",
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
            Self::Save => gettext("_Save"),
            Self::Note => gettext("Edit _Note…"),
            Self::Unsave => gettext("_Remove from Saved"),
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
            Self::Save | Self::Note => Some("<Control>s"),
            Self::Person => Some("Return"),
            _ => None,
        }
    }

    /// The part of the menu that has the entry. The last one is about the person.
    const fn part(self) -> usize {
        match self {
            Self::Copy | Self::CopyLink => 0,
            Self::Save | Self::Note | Self::Unsave | Self::Unsee | Self::Delete => 1,
            Self::Person | Self::Talk => 2,
        }
    }
}

/// Whether a person sent the message. Only the name of a server has a dot.
pub fn is_from_person(line: &Line) -> bool {
    line.kind != Kind::Service && !line.nick.contains('.')
}

/// What is possible with the list of saved messages. One without the confirmation of the server cannot be there.
fn saving(lines: &[Line]) -> &'static [Deed] {
    if lines.iter().any(|line| line.delivery != Delivery::Sent) {
        &[]
    } else if lines.iter().any(|line| line.note.is_none()) {
        &[Deed::Save]
    } else if lines.len() == 1 {
        &[Deed::Note, Deed::Unsave]
    } else {
        &[Deed::Unsave]
    }
}

/// What Ctrl+S does. A saved message gets a note, and never disappears from the list by accident.
pub fn deed_of_save_key(lines: &[Line]) -> Option<Deed> {
    saving(lines).first().copied().filter(|deed| *deed != Deed::Unsave)
}

/// What is possible with a message in a list outside of its chat.
pub fn deeds_outside(line: &Line) -> Vec<Deed> {
    let has_text = !matches!(line.kind, Kind::Deleted { .. });
    let mut deeds = Vec::new();
    if has_text {
        deeds.push(Deed::Copy);
    }
    deeds.extend(saving(std::slice::from_ref(line)));
    if has_text && line.delivery == Delivery::Sent {
        deeds.push(Deed::Delete);
    }
    if is_from_person(line) && !line.is_own {
        deeds.push(Deed::Person);
    }
    deeds
}

/// What is possible with these messages of a chat.
pub fn deeds(lines: &[Line], chat: &Chat, has_link: bool) -> Vec<Deed> {
    let mut deeds = vec![Deed::Copy];
    let [line] = lines else {
        deeds.extend(saving(lines));
        return deeds;
    };
    if has_link {
        deeds.push(Deed::CopyLink);
    }
    deeds.extend(saving(lines));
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

/// The menu with these entries for a message of this person. Outside of its chat, Enter opens the message there.
pub fn menu(deeds: &[Deed], nick: &str, is_in_chat: bool) -> gio::Menu {
    let menu = gio::Menu::new();
    for part in 0..=2 {
        let section = gio::Menu::new();
        for deed in deeds.iter().filter(|deed| deed.part() == part) {
            let entry =
                gio::MenuItem::new(Some(&deed.label()), Some(&format!("message.{}", deed.name())));
            let keys = deed.keys().filter(|keys| is_in_chat || *keys != "Return");
            entry.set_attribute_value("accel", keys.map(ToVariant::to_variant).as_ref());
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

/// The question before a message goes from the own history, and from the saved messages.
pub fn question(line: &Line, delete: impl Fn() + 'static) -> adw::AlertDialog {
    let mut text = gettext("Only your copy goes. Others keep theirs.");
    if line.note.is_some() {
        text.push(' ');
        text.push_str(&gettext("The message also goes from your saved messages."));
    }
    let dialog = adw::AlertDialog::new(Some(&gettext("Delete This Message?")), Some(&text));
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("delete", &gettext("_Delete"));
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_close_response("cancel");
    dialog.connect_response(Some("delete"), move |_, _| delete());
    dialog
}

/// Asks for the note of a saved message, with its field.
pub fn note_question(
    note: &str,
    save: impl Fn(String) + 'static,
) -> (adw::AlertDialog, adw::EntryRow) {
    let dialog = adw::AlertDialog::new(
        Some(&gettext("Note for This Message")),
        Some(&gettext("Only you see the note.")),
    );
    let entry =
        adw::EntryRow::builder().title(gettext("Note")).text(note).activates_default(true).build();
    let group = adw::PreferencesGroup::new();
    group.add(&entry);
    dialog.set_extra_child(Some(&group));
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("save", &gettext("_Save"));
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    let field = entry.clone();
    dialog.connect_response(Some("save"), move |_, _| save(field.text().into()));
    (dialog, entry)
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
            note: None,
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
            notifies_always: false,
            is_offline: false,
        }
    }

    #[test]
    fn the_menu_has_only_what_is_possible() {
        let of = |line: &Line, name: &str| deeds(std::slice::from_ref(line), &chat(name), false);
        let ben = line("ben", Kind::Message, "hello");
        let person = [Deed::Copy, Deed::Save, Deed::Delete, Deed::Person];
        assert_eq!(of(&ben, "#rust"), [&person[..], &[Deed::Talk]].concat());
        assert_eq!(of(&ben, "ben"), person, "the chat is private");
        let link = deeds(std::slice::from_ref(&ben), &chat("ben"), true);
        assert_eq!(link[..3], [Deed::Copy, Deed::CopyLink, Deed::Save]);
        let own = line("ada", Kind::Message, "hello");
        assert_eq!(of(&own, "#rust"), [Deed::Copy, Deed::Save, Deed::Delete]);
        for delivery in [Delivery::Waiting, Delivery::Failed { reason: "Muted".to_owned() }] {
            assert_eq!(of(&Line { delivery, ..own.clone() }, "#rust"), [Deed::Copy]);
        }
        let read = Chat { seen: 1, ..chat("ben") };
        let unread = [Deed::Copy, Deed::Save, Deed::Unsee, Deed::Delete, Deed::Person];
        assert_eq!(deeds(std::slice::from_ref(&ben), &read, false), unread);
        let request = Chat { request: Some(ben.clone()), ..read.clone() };
        assert_eq!(deeds(&[ben], &request, false), person, "nobody counts it");
        let service = line("ChanServ", Kind::Service, "Welcome");
        for never_new in [own, service] {
            let possible = deeds(&[never_new], &read, false);
            assert_eq!(possible, [Deed::Copy, Deed::Save, Deed::Delete]);
        }
    }

    #[test]
    fn a_saved_message_has_a_note_and_can_go_from_the_list() {
        let new = line("ben", Kind::Message, "hello");
        let saved = Line { note: Some(String::new()), ..new.clone() };
        let of = |lines: &[&Line]| {
            let lines: Vec<_> = lines.iter().copied().cloned().collect();
            (deeds(&lines, &chat("ben"), false), deed_of_save_key(&lines))
        };
        let (deeds, key) = of(&[&saved]);
        assert_eq!(deeds[..3], [Deed::Copy, Deed::Note, Deed::Unsave]);
        assert_eq!(key, Some(Deed::Note));
        assert_eq!(of(&[&new, &saved]), (vec![Deed::Copy, Deed::Save], Some(Deed::Save)));
        assert_eq!(of(&[&saved, &saved]), (vec![Deed::Copy, Deed::Unsave], None));
        // Its text is gone, but the note is still there.
        let deleted = Line { kind: Kind::Deleted { by: "ben".to_owned() }, ..saved };
        assert_eq!(deeds_outside(&deleted), [Deed::Note, Deed::Unsave, Deed::Person]);
        let outside = [Deed::Copy, Deed::Save, Deed::Delete, Deed::Person];
        assert_eq!(deeds_outside(&new), outside);
    }

    #[test]
    fn the_actions_for_the_person_stand_below_the_nick() {
        let menu = menu(&[Deed::Copy, Deed::Delete, Deed::Talk], "ben", true);
        assert_eq!(menu.n_items(), 3);
        let heading = menu.item_attribute_value(2, "label", None).unwrap();
        assert_eq!(heading.str(), Some("ben"));
        assert_eq!(super::menu(&[Deed::Copy], "ben", true).n_items(), 1);
    }

    #[test]
    fn a_page_does_not_name_enter_for_the_card() {
        // There, Enter opens the message in its chat.
        let keys = |is_in_chat| {
            let section = menu(&[Deed::Person], "ben", is_in_chat).item_link(0, "section").unwrap();
            let keys = section.item_attribute_value(0, "accel", None);
            keys.and_then(|keys| keys.str().map(str::to_owned))
        };
        assert_eq!(keys(true).as_deref(), Some("Return"));
        assert_eq!(keys(false), None);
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
