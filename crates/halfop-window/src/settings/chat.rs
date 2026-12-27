//! The settings that one chat has for itself.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{ChatSettings, Preferences, Reading};

use super::Rows;
use crate::model::Place;

pub(super) fn page(rows: &Rc<Rows>, place: &Place, is_channel: bool) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();
    if is_channel {
        let place = place.clone();
        group.add(&rows.switch(
            &gettext("_Notify me of each message"),
            &gettext("Also when nobody mentions you"),
            move |preferences: &mut Preferences| &mut own(preferences, &place).notify_always,
        ));
    }
    group.add(&exception(
        rows,
        place,
        (&gettext("_Monospace font"), &gettext("For code and tables")),
        |preferences| preferences.messages.monospace,
        |chat| &mut chat.monospace,
    ));
    group.add(&exception(
        rows,
        place,
        (&gettext("Show others when I _type"), &gettext("Only some networks pass it on")),
        |preferences| preferences.privacy.send_typing,
        |chat| &mut chat.send_typing,
    ));
    page.add(&group);

    let usual = if is_channel { gettext("Mentions") } else { gettext("All") };
    let mut values = vec![(Reading::ForUser, usual)];
    if is_channel {
        values.push((Reading::All, gettext("All")));
    }
    values.push((Reading::Nothing, gettext("None")));
    let own_place = place.clone();
    let read = rows.choice(
        // Translators: A screen reader says new messages, for people who do not see them.
        &gettext("_Read new messages aloud"),
        values,
        move |preferences: &mut Preferences| &mut own(preferences, &own_place).read_aloud,
    );
    read.set_subtitle(&gettext("With a screen reader"));
    let group = adw::PreferencesGroup::new();
    group.add(&read);
    page.add(&group);
    let group = adw::PreferencesGroup::new();
    for row in super::history(rows, Some(place)) {
        group.add(&row);
    }
    page.add(&group);
    page
}

fn own<'a>(preferences: &'a mut Preferences, place: &Place) -> &'a mut ChatSettings {
    preferences.chat_mut(&place.network, &place.chat)
}

/// A row that follows the general setting until the user selects something else. Its first value names that setting.
fn exception(
    rows: &Rc<Rows>,
    place: &Place,
    (title, subtitle): (&str, &str),
    general: fn(&Preferences) -> bool,
    way: fn(&mut ChatSettings) -> &mut Option<bool>,
) -> adw::ComboRow {
    let place = place.clone();
    let row = rows.choice(
        title,
        vec![(None, String::new()), (Some(true), gettext("On")), (Some(false), gettext("Off"))],
        move |preferences: &mut Preferences| way(own(preferences, &place)),
    );
    row.set_subtitle(subtitle);
    let shown = row.clone();
    rows.follow(move |preferences| {
        let is_on = general(preferences);
        let text = if is_on { gettext("Default (On)") } else { gettext("Default (Off)") };
        let list = shown.model().and_downcast::<gtk::StringList>();
        let Some(list) = list.filter(|list| list.string(0).is_none_or(|old| old != text)) else {
            return;
        };
        // The list can lose the selected value for a moment.
        let selected = shown.selected();
        list.splice(0, 1, &[&text]);
        shown.set_selected(selected);
    });
    row
}
