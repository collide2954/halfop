//! Joins one or more channels, and says at the end which of them did not let the user in.

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use halfop_link::{Refusal, Request};

use super::Window;
use crate::dialogs;
use crate::jump::Way;
use crate::model::Place;

/// The list of refusals scrolls above this height, so the buttons stay in a small window.
const MOST_HEIGHT: i32 = 320;

fn count_text(one: &str, many: &str, count: u32) -> String {
    ngettext(one, many, count).replace("%d", &count.to_string())
}

/// Says which channels did not let the user in, and why.
fn question(network: &str, count: u32, refusals: &[Refusal]) -> adw::AlertDialog {
    let refused = u32::try_from(refusals.len()).unwrap_or(u32::MAX);
    let heading = count_text("%d Channel Refused You", "%d Channels Refused You", refused);
    let body = match count {
        0 => gettext("Halfop joined no other channel on {network}."),
        _ => count_text(
            "Halfop joined %d other channel on {network}.",
            "Halfop joined %d other channels on {network}.",
            count,
        ),
    };
    let body = body.replace("{network}", network);
    let group = adw::PreferencesGroup::new();
    for refusal in refusals {
        let row = adw::ActionRow::builder().use_markup(false).title(&refusal.channel);
        let row = row.subtitle(&refusal.reason).subtitle_selectable(true);
        group.add(&row.build());
    }
    let list = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(MOST_HEIGHT)
        .child(&group)
        .build();
    let dialog = adw::AlertDialog::builder().heading(heading).body(body).extra_child(&list).build();
    dialog.add_response("close", &gettext("_Close"));
    dialog
}

impl Window {
    /// Joins channels that the user is not in. One alone opens at once.
    pub(super) fn join(&self, way: Way) {
        let Way { network, mut channels } = way;
        if let [_] = channels.as_slice()
            && let Some(chat) = channels.pop()
        {
            self.open_or_join(Place { network, chat });
        } else {
            self.link.send(Request::JoinAll { network, channels });
        }
    }

    /// Halfop has tried all channels of a list.
    pub(super) fn show_arrival(&self, network: &str, count: u32, refusals: &[Refusal]) {
        if !refusals.is_empty() {
            dialogs::ask_later(&question(network, count, refusals), &self.frame);
            return;
        }
        let text =
            count_text("Joined %d channel on {network}", "Joined %d channels on {network}", count);
        let toast = adw::Toast::builder().title(text.replace("{network}", network));
        self.notices().add_toast(toast.use_markup(false).build());
    }
}
