//! The people whom the user ignores, in the settings window.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Ignored, PersonChange, Request};

use super::Handlers;

/// The group is visible only while the user ignores someone.
pub struct IgnoredPeople {
    pub group: adw::PreferencesGroup,
    dialog: adw::PreferencesDialog,
    handlers: Rc<Handlers>,
    rows: RefCell<Vec<(Ignored, adw::ActionRow)>>,
    this: Weak<Self>,
}

impl IgnoredPeople {
    pub(super) fn new(dialog: &adw::PreferencesDialog, handlers: &Rc<Handlers>) -> Rc<Self> {
        let group = adw::PreferencesGroup::builder()
            .title(gettext("Ignored People"))
            .description(gettext("Halfop stores their messages, but does not show them"))
            .visible(false)
            .build();
        Rc::new_cyclic(|this| Self {
            group,
            dialog: dialog.clone(),
            handlers: Rc::clone(handlers),
            rows: RefCell::default(),
            this: this.clone(),
        })
    }

    pub fn show(&self, people: &[Ignored]) {
        // A row that comes again would lose the focus.
        if self.rows.borrow().iter().map(|(person, _)| person).eq(people) {
            return;
        }
        for (_, row) in self.rows.take() {
            self.group.remove(&row);
        }
        for person in people {
            let row = self.row(person);
            self.group.add(&row);
            self.rows.borrow_mut().push((person.clone(), row));
        }
        self.group.set_visible(!people.is_empty());
    }

    fn row(&self, person: &Ignored) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title(&person.name)
            .subtitle(&person.network)
            .use_markup(false)
            .build();
        let button = gtk::Button::builder()
            .label(gettext("Stop Ignoring"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let name = gettext("Stop ignoring {nick}").replace("{nick}", &person.name);
        button.update_property(&[gtk::accessible::Property::Label(&name)]);
        let (weak, person) = (self.this.clone(), person.clone());
        button.connect_clicked(move |_| {
            if let Some(people) = weak.upgrade() {
                people.stop(&person);
            }
        });
        row.add_suffix(&button);
        row
    }

    /// Shows the messages of someone again, and offers the way back.
    fn stop(&self, person: &Ignored) {
        self.ignore(person, false);
        let title = gettext("You no longer ignore {nick}").replace("{nick}", &person.name);
        let toast = adw::Toast::builder()
            .title(title)
            .use_markup(false)
            .button_label(gettext("_Undo"))
            .build();
        let (weak, person) = (self.this.clone(), person.clone());
        toast.connect_button_clicked(move |_| {
            if let Some(people) = weak.upgrade() {
                people.ignore(&person, true);
            }
        });
        self.dialog.add_toast(toast);
    }

    fn ignore(&self, person: &Ignored, is_ignored: bool) {
        (self.handlers.send)(Request::ChangePerson {
            network: person.network.clone(),
            nick: person.name.clone(),
            account: person.is_account.then(|| person.name.clone()),
            change: PersonChange::Ignore(is_ignored),
        });
    }
}
