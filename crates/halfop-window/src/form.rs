//! The parts of each form, which are rows, what is wrong with them, and one button.

use std::cell::Cell;

use adw::prelude::*;
use gtk::glib;

use crate::{dialogs, steps};

/// The width of each form, in pixels.
pub const WIDTH: i32 = 420;

/// Rows that stand together, with a text below them that says what is wrong.
#[derive(Clone, Debug)]
pub struct Fields {
    group: adw::PreferencesGroup,
    rows: Vec<gtk::Widget>,
    reason: gtk::Label,
}

impl Fields {
    pub fn new(rows: &[&gtk::Widget]) -> Self {
        let group = adw::PreferencesGroup::new();
        for row in rows {
            group.add(*row);
        }
        let reason = problem_label();
        reason.set_xalign(0.0);
        reason.set_margin_top(6);
        reason.set_margin_start(12);
        reason.set_margin_end(12);
        group.add(&reason);
        Self { group, rows: rows.iter().map(|row| (*row).clone()).collect(), reason }
    }

    /// Marks the rows that have a reason, and shows the first reason.
    fn check(&self, wrong: &[(gtk::Widget, String)]) {
        for row in &self.rows {
            let is_wrong = wrong.iter().any(|(other, _)| other == row);
            if is_wrong == row.has_css_class("error") {
                continue;
            }
            // The keyboard is in the text of a row, so a screen reader needs the state there.
            let text = row.dynamic_cast_ref::<gtk::Editable>().and_then(EditableExt::delegate);
            let text = text.map_or_else(|| row.clone(), Cast::upcast);
            if is_wrong {
                row.add_css_class("error");
                let state = gtk::AccessibleInvalidState::True;
                text.update_state(&[gtk::accessible::State::Invalid(state)]);
                let reason = [self.reason.upcast_ref()];
                text.update_relation(&[gtk::accessible::Relation::ErrorMessage(&reason)]);
            } else {
                row.remove_css_class("error");
                text.reset_state(gtk::AccessibleState::Invalid);
                text.reset_relation(gtk::AccessibleRelation::ErrorMessage);
            }
        }
        let reason = wrong.iter().find(|(row, _)| self.rows.contains(row));
        // An invisible text that changes would still be announced.
        if let Some((_, reason)) = reason {
            self.reason.set_text(reason);
        }
        self.reason.set_visible(reason.is_some());
    }
}

/// The page of a form with its title above and its button below. The library decides the sizes and gaps of the rows.
#[derive(Clone, Debug)]
pub struct Form {
    pub view: adw::ToolbarView,
    pub bar: adw::HeaderBar,
    pub button: gtk::Button,
    page: adw::PreferencesPage,
    fields: Vec<Fields>,
    problem: gtk::Label,
}

impl Form {
    pub fn new(fields: &[Fields], action: &str) -> Self {
        let problem = problem_label();
        problem.set_justify(gtk::Justification::Center);
        // A long form scrolls, and its button stays visible with what did not work.
        let (end, button) = end(Some(&problem), action);
        let page = adw::PreferencesPage::new();
        for fields in fields {
            page.add(&fields.group);
        }
        let bar = adw::HeaderBar::new();
        let view = adw::ToolbarView::builder().content(&page).build();
        view.add_top_bar(&bar);
        view.add_bottom_bar(&end);
        Self { view, bar, button, page, fields: fields.to_vec(), problem }
    }

    /// The form as a page of a dialog.
    pub fn page(&self, title: &str) -> adw::NavigationPage {
        adw::NavigationPage::new(&self.view, title)
    }

    /// Shows the form as a further page of the open settings, or else in a dialog of its own. `left` runs once the user
    /// has left it.
    pub fn open(
        &self,
        title: &str,
        settings: Option<&adw::PreferencesDialog>,
        window: &adw::ApplicationWindow,
        left: impl FnOnce() + 'static,
    ) {
        if let Some(part) = settings.and_then(AdwDialogExt::child).and_then(|child| inside(&child))
        {
            steps::go_on(&part, &self.page(title), left);
            return;
        }
        let dialog = self.dialog(title);
        let left = Cell::new(Some(left));
        dialog.connect_closed(move |_| {
            if let Some(left) = left.take() {
                left();
            }
        });
        dialogs::open(&dialog, window);
    }

    /// A dialog with this form, which grows with it.
    pub fn dialog(&self, title: &str) -> adw::Dialog {
        let dialog = adw::Dialog::builder().title(title).content_width(WIDTH).build();
        self.fill(&dialog, title);
        dialog
    }

    /// Replaces the content of a dialog.
    pub fn fill(&self, dialog: &adw::Dialog, title: &str) {
        let pages = adw::NavigationView::new();
        pages.add(&self.page(title));
        dialog.set_child(Some(&pages));
        dialog.set_content_height(self.height());
        let (form, weak) = (self.clone(), dialog.downgrade());
        self.connect_resized(&move || {
            if let Some(dialog) = weak.upgrade() {
                dialog.set_content_height(form.height());
            }
        });
    }

    /// Explains the form above its first row.
    pub fn describe(&self, text: &str) {
        self.describer()(text);
    }

    /// Changes the explanation later, without holding the form.
    pub fn describer(&self) -> impl Fn(&str) + use<> {
        let group = self.fields.first().map(|fields| fields.group.downgrade());
        move |text| {
            if let Some(group) = group.as_ref().and_then(glib::WeakRef::upgrade) {
                group.set_description(Some(text));
            }
        }
    }

    /// Marks these rows as wrong and all others as right.
    pub fn check(&self, wrong: &[(gtk::Widget, String)]) {
        for fields in &self.fields {
            fields.check(wrong);
        }
    }

    /// Shows what did not work above the button, or nothing.
    pub fn show_problem(&self, problem: Option<&str>) {
        self.problem.set_text(problem.unwrap_or_default());
        self.problem.set_visible(problem.is_some());
    }

    /// `run` starts each time that the form gets another height.
    pub fn connect_resized(&self, run: &(impl Fn() + Clone + 'static)) {
        let rows = self.fields.iter().flat_map(|fields| &fields.rows).cloned();
        let labels = self.fields.iter().map(|fields| &fields.reason).chain([&self.problem]);
        for part in rows.chain(labels.map(|label| label.clone().upcast())) {
            let run = run.clone();
            part.connect_visible_notify(move |_| run());
        }
    }

    /// The height of the whole form. The library measures the page without its width, so it misses what a text of more
    /// than one line needs.
    pub fn height(&self) -> i32 {
        let height = |part: &gtk::Widget| part.measure(gtk::Orientation::Vertical, WIDTH).1;
        let page = height(self.page.upcast_ref());
        let scroll = self.page.first_child().and_downcast::<gtk::ScrolledWindow>();
        let content =
            scroll.and_then(|scroll| scroll.child()).map_or(page, |content| height(&content));
        height(self.view.upcast_ref()) - page + content
    }
}

/// A part inside the pages of a dialog.
fn inside(content: &gtk::Widget) -> Option<gtk::Widget> {
    if let Some(pages) = content.downcast_ref::<adw::NavigationView>() {
        return pages.visible_page().map(Cast::upcast);
    }
    let mut children = std::iter::successors(content.first_child(), WidgetExt::next_sibling);
    children.find_map(|child| inside(&child))
}

/// The end of a page with its only button, below what did not work.
pub fn end(problem: Option<&gtk::Label>, action: &str) -> (gtk::Box, gtk::Button) {
    let button = gtk::Button::builder()
        .label(action)
        .use_underline(true)
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    let end = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(12)
        .margin_end(12)
        .build();
    if let Some(problem) = problem {
        end.append(problem);
    }
    end.append(&button);
    (end, button)
}

/// Gives a button the color of an action that destroys something.
pub fn warn(button: &gtk::Button) {
    button.remove_css_class("suggested-action");
    button.add_css_class("destructive-action");
}

fn problem_label() -> gtk::Label {
    gtk::Label::builder()
        .wrap(true)
        .visible(false)
        .accessible_role(gtk::AccessibleRole::Alert)
        .css_classes(["error"])
        .build()
}

pub fn entry(name: &str) -> adw::EntryRow {
    adw::EntryRow::builder().title(name).use_underline(true).build()
}

pub fn password_entry(name: &str) -> adw::PasswordEntryRow {
    adw::PasswordEntryRow::builder().title(name).use_underline(true).build()
}

pub fn switch(name: &str) -> adw::SwitchRow {
    adw::SwitchRow::builder().title(name).use_underline(true).build()
}

/// The text of a field without the spaces around it.
pub fn text(field: &impl IsA<gtk::Editable>) -> String {
    field.text().trim().to_owned()
}
