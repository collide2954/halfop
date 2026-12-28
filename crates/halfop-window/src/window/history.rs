//! Exports and deletes parts of the history for the user, and says what came of it.

use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};
use halfop_link::{Notice, Request};

use super::Window;
use crate::history::{Deed, HistoryForm, counted};
use crate::model::Place;

/// The open form, and the chat that the user came from.
pub(super) type OpenForm = Option<(Rc<HistoryForm>, Option<Place>)>;

impl Window {
    pub(super) fn open_history(self: &Rc<Self>, deed: Deed, place: Option<Place>) {
        let Ok(today) = glib::DateTime::now_local() else { return };
        if self.history.borrow().is_some() {
            return;
        }
        let link = self.link.clone();
        let form = HistoryForm::new(deed, today, move |request| link.send(request));
        let weak = Rc::downgrade(self);
        form.open(self.settings.dialog().as_ref(), &self.frame, move || {
            if let Some(window) = weak.upgrade() {
                window.history.take();
            }
        });
        self.history.replace(Some((form, place)));
        self.link.send(Request::Stored);
    }

    pub(super) fn hear_history(self: &Rc<Self>, notice: Notice) {
        let form = self.history.borrow().clone();
        match notice {
            Notice::Stored { chats, bytes } => {
                self.settings.show_size(bytes);
                if let Some((form, place)) = form {
                    form.show_chats(chats, place.as_ref());
                }
            }
            Notice::Counted { extent, messages, saved } => {
                if let Some((form, _)) = form {
                    form.show_count(&extent, messages, saved);
                }
            }
            Notice::Exported { path, messages, problem } => {
                let form = form.map(|(form, _)| form).filter(|form| form.is_busy());
                if let Some(problem) = problem {
                    let text = gettext("The file could not be written: {problem}");
                    let text = text.replace("{problem}", &problem);
                    match form {
                        Some(form) => form.show_problem(&text),
                        None => self.show_problem(&text),
                    }
                    return;
                }
                if let Some(form) = form {
                    form.leave();
                }
                let text = counted(
                    "%d message exported to {folder}",
                    "%d messages exported to {folder}",
                    messages,
                );
                let folder = Path::new(&path).parent().and_then(Path::file_name);
                let folder = folder.unwrap_or_default().to_string_lossy();
                let text = text.replace("{folder}", &folder);
                let toast = adw::Toast::builder().title(text).use_markup(false).build();
                toast.set_button_label(Some(&gettext("_Show File")));
                let frame = self.frame.downgrade();
                toast.connect_button_clicked(move |_| {
                    let file = gio::File::for_path(Path::new(&path));
                    let launcher = gtk::FileLauncher::new(Some(&file));
                    let frame = frame.upgrade();
                    launcher.open_containing_folder(
                        frame.as_ref(),
                        None::<&gio::Cancellable>,
                        |_| {},
                    );
                });
                self.tell(toast);
            }
            Notice::Erased { messages: Some(messages), .. } => {
                if let Some((form, _)) = form.filter(|(form, _)| form.is_busy()) {
                    form.leave();
                }
                let text = counted("%d message deleted", "%d messages deleted", messages);
                self.tell(adw::Toast::new(&text));
                self.link.send(Request::Stored);
            }
            _ => {}
        }
    }

    /// Shows a notice where the user looks, which can be the settings window.
    fn tell(&self, toast: adw::Toast) {
        if let Some(toast) = self.settings.add_toast(toast) {
            self.notices().add_toast(toast);
        }
    }
}
