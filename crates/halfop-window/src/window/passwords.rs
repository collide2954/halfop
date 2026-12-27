//! Asks for the password of a channel.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Password, Request};

use super::Window;
use crate::model::Place;
use crate::{dialogs, form};

const JOIN: &str = "join";

fn question(channel: &str, is_wrong: bool) -> (adw::AlertDialog, adw::PasswordEntryRow) {
    let heading = gettext("Password of {channel}").replace("{channel}", channel);
    let text = if is_wrong {
        gettext("The channel did not take this password. An operator can tell you the right one.")
    } else {
        gettext(
            "The channel lets you in only with its password. Halfop then keeps it in your keyring.",
        )
    };
    let question = adw::AlertDialog::builder()
        .heading(heading)
        .body(text)
        .close_response("cancel")
        .default_response(JOIN)
        .build();
    question.add_responses(&[("cancel", &gettext("_Cancel")), (JOIN, &gettext("_Join"))]);
    question.set_response_appearance(JOIN, adw::ResponseAppearance::Suggested);
    question.set_response_enabled(JOIN, false);
    let entry = form::password_entry(&gettext("_Password"));
    entry.set_activates_default(true);
    let weak = question.downgrade();
    entry.connect_changed(move |entry| {
        if let Some(question) = weak.upgrade() {
            // A server would take the text after a space or a comma for something else.
            let text = entry.text();
            question.set_response_enabled(JOIN, !text.is_empty() && !text.contains([' ', ',']));
        }
    });
    let group = adw::PreferencesGroup::new();
    group.add(&entry);
    question.set_extra_child(Some(&group));
    (question, entry)
}

impl Window {
    /// The channel wants a password. `is_wrong` says that it did not take the last one.
    pub(super) fn ask_for_password(self: &Rc<Self>, place: Place, is_wrong: bool) {
        let (question, entry) = question(&place.chat, is_wrong);
        let (link, field) = (self.link.clone(), entry.clone());
        question.connect_response(Some(JOIN), move |_, _| {
            let (network, channel) = (place.network.clone(), place.chat.clone());
            let password = Some(Password(field.text().into()));
            link.send(Request::Join { network, channel, password });
        });
        dialogs::ask_for(&question, &entry, &self.frame);
    }
}
