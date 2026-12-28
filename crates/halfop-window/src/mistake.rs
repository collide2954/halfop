//! Says what is wrong in the settings file, until the user repairs it.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};
use halfop_link::Mistake;

use crate::dialogs;
use crate::form::{Fields, Form};

/// The dialog with all that is known about the mistake.
pub struct Details {
    window: adw::ApplicationWindow,
    dialog: Rc<RefCell<Option<adw::Dialog>>>,
}

impl Details {
    pub fn new(window: &adw::ApplicationWindow) -> Self {
        Self { window: window.clone(), dialog: Rc::default() }
    }

    pub fn open(&self, mistake: &Mistake) {
        if self.dialog.borrow().is_some() {
            return;
        }
        let form = self.form(mistake);
        let dialog = form.dialog(&gettext("Mistake in the Settings"));
        dialog.set_focus(Some(&form.button));
        let open = Rc::clone(&self.dialog);
        dialog.connect_closed(move |_| drop(open.take()));
        dialogs::open(&dialog, &self.window);
        self.dialog.replace(Some(dialog));
    }

    /// Follows the file while the user repairs it. Without a mistake, the dialog has nothing more to say.
    pub fn update(&self, mistake: Option<&Mistake>) {
        let Some(dialog) = self.dialog.borrow().clone() else { return };
        if let Some(mistake) = mistake {
            let form = self.form(mistake);
            form.fill(&dialog, &dialog.title());
            dialog.set_focus(Some(&form.button));
        } else {
            dialog.close();
        }
    }

    fn form(&self, mistake: &Mistake) -> Form {
        let mut rows = vec![fact(&gettext("File"), &mistake.path)];
        rows.extend(mistake.line.map(|line| fact(&gettext("Line"), &line.to_string())));
        rows.push(fact(&gettext("Mistake"), &mistake.text));
        let rows: Vec<&gtk::Widget> = rows.iter().map(Cast::upcast_ref).collect();
        let form = Form::new(&[Fields::new(&rows)], &gettext("_Open File"));
        form.describe(&gettext(
            "Halfop uses the last good settings. It does not write to the file until it is repaired.",
        ));
        let file = gio::File::for_path(&mistake.path);
        let (window, problem) = (self.window.clone(), form.clone());
        form.button.connect_clicked(move |_| {
            let problem = problem.clone();
            let done = move |result: Result<(), glib::Error>| {
                let error =
                    result.err().filter(|error| !error.matches(gtk::DialogError::Dismissed));
                problem.show_problem(error.as_ref().map(glib::Error::message));
            };
            gtk::FileLauncher::new(Some(&file)).launch(Some(&window), gio::Cancellable::NONE, done);
        });
        form
    }
}

/// A row that only says something.
fn fact(name: &str, value: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(name)
        .subtitle(value)
        .use_markup(false)
        .subtitle_selectable(true)
        .css_classes(["property"])
        .build()
}

/// The mistake in one line, such as "settings.toml has a mistake in line 12".
pub fn summary(mistake: &Mistake) -> String {
    let name = Path::new(&mistake.path).file_name().unwrap_or_default().to_string_lossy();
    match mistake.line {
        Some(line) => gettext("{file} has a mistake in line {line}")
            .replace("{line}", &line.to_string())
            .replace("{file}", &name),
        None => gettext("{file} has a mistake").replace("{file}", &name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mistake_names_the_file_and_the_line() {
        let path = "/home/ada/.config/halfop/settings.toml".to_owned();
        let mistake = Mistake { path, line: Some(12), text: "invalid string".to_owned() };
        assert_eq!(summary(&mistake), "settings.toml has a mistake in line 12");
        let mistake = Mistake { line: None, ..mistake };
        assert_eq!(summary(&mistake), "settings.toml has a mistake");
    }
}
