//! Forms and questions that belong to an open dialog. They are further pages of it, so that no dialog stands above
//! another one.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::form;

/// A question on a page of its own. The way back is the answer that changes nothing.
pub struct Question {
    pub page: adw::NavigationPage,
    /// Does what the question is about.
    pub button: gtk::Button,
}

/// `entry` is a field that the user fills in before the answer.
pub fn question(title: &str, text: &str, entry: Option<&adw::EntryRow>, action: &str) -> Question {
    // The library reads both texts as markup.
    let status = adw::StatusPage::builder()
        .title(glib::markup_escape_text(title))
        .description(glib::markup_escape_text(text))
        .vexpand(true)
        .build();
    if let Some(entry) = entry {
        let group = adw::PreferencesGroup::new();
        group.add(entry);
        // As wide as a form with a window of its own.
        let clamp = adw::Clamp::builder().child(&group).build();
        clamp.set_maximum_size(form::WIDTH);
        status.set_child(Some(&clamp));
    }
    let (end, button) = form::end(None, action);
    form::warn(&button);
    // The title stands in the page already.
    let bar = adw::HeaderBar::builder().show_title(false).build();
    let view = adw::ToolbarView::builder().content(&status).build();
    view.add_top_bar(&bar);
    view.add_bottom_bar(&end);
    Question { page: adw::NavigationPage::new(&view, title), button }
}

fn around<W: IsA<gtk::Widget>>(part: &impl IsA<gtk::Widget>) -> Option<W> {
    part.ancestor(W::static_type()).and_downcast()
}

/// Shows a page after the one that this part belongs to. `left` runs once the user has left the new page.
pub fn go_on(
    part: &impl IsA<gtk::Widget>,
    page: &adw::NavigationPage,
    left: impl FnOnce() + 'static,
) {
    let (Some(pages), Some(dialog)) =
        (around::<adw::NavigationView>(part), around::<adw::Dialog>(part))
    else {
        return;
    };
    let left = Rc::new(Cell::new(Some(left)));
    let (own, popped) = (page.downgrade(), Rc::clone(&left));
    pages.connect_popped(move |_, page| {
        if own.upgrade().as_ref() == Some(page)
            && let Some(left) = popped.take()
        {
            left();
        }
    });
    // The page also ends with its dialog.
    dialog.connect_closed(move |_| {
        if let Some(left) = left.take() {
            left();
        }
    });
    pages.push(page);
}

/// Leaves the page of this part and all pages after it. Without an earlier page, the dialog closes.
pub fn leave(part: &impl IsA<gtk::Widget>) {
    let (Some(page), Some(pages)) =
        (around::<adw::NavigationPage>(part), around::<adw::NavigationView>(part))
    else {
        return;
    };
    if let Some(earlier) = pages.previous_page(&page) {
        pages.pop_to_page(&earlier);
    } else if let Some(dialog) = around::<adw::Dialog>(&pages) {
        dialog.close();
    }
}
