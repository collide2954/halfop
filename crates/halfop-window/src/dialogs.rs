//! Opens questions, and closes all dialogs of a window before its layout changes.
//!
//! A closed dialog fades out for a moment. When the window gets a size with another layout in that time, `libadwaita` uses
//! the dialog after it is freed.

use std::cell::Cell;
use std::iter::successors;

use adw::prelude::*;
use gtk::glib;

use crate::lists::after_layout;

/// Shows a question. Enter gives its default answer, and without one it closes the question. The focus is on the button of
/// this answer, unless the question has a field for it.
///
/// In a narrow window, `libadwaita` puts the buttons below each other after it has set the focus. The focus then goes to
/// the second button, which can be the one that destroys something.
pub fn ask(question: &adw::AlertDialog, parent: &impl IsA<gtk::Widget>) {
    show(question, None, parent);
}

/// Shows a question that the user answers in a field, which gets the focus.
pub fn ask_for(
    question: &adw::AlertDialog,
    field: &impl IsA<gtk::Widget>,
    parent: &impl IsA<gtk::Widget>,
) {
    show(question, Some(field.upcast_ref()), parent);
}

fn show(question: &adw::AlertDialog, field: Option<&gtk::Widget>, parent: &impl IsA<gtk::Widget>) {
    if question.default_response().is_none() {
        question.set_default_response(Some(&question.close_response()));
    }
    let field = field.map(ObjectExt::downgrade);
    question.connect_map(move |question| {
        let (weak, field) = (question.downgrade(), field.clone());
        after_layout(question, move || {
            let field = field.and_then(|field| field.upgrade());
            let button = || weak.upgrade().and_then(|question| question.default_widget());
            if let Some(widget) = field.or_else(button) {
                widget.grab_focus();
            }
        });
    });
    question.present(Some(parent));
}

/// Closes all dialogs above the content of a window, and runs something once the last one is gone.
pub fn close_all(content: &gtk::Widget, run: impl FnOnce() + 'static) {
    let dialogs = visible(content);
    if dialogs.is_empty() {
        run();
        return;
    }
    // A dialog that fades out already ignores this.
    for dialog in dialogs {
        dialog.force_close();
    }
    wait(content, Box::new(run));
}

fn wait(content: &gtk::Widget, run: Box<dyn FnOnce()>) {
    let Some(dialog) = visible(content).pop() else {
        run();
        return;
    };
    let (content, run) = (content.downgrade(), Cell::new(Some(run)));
    dialog.connect_unmap(move |_| {
        let (Some(content), Some(run)) = (content.upgrade(), run.take()) else { return };
        // The library still works with the dialog here.
        glib::idle_add_local_once(move || wait(&content, run));
    });
}

/// The window says only which dialogs are open, and not which ones fade out. Both stand beside its content.
fn visible(content: &gtk::Widget) -> Vec<adw::Dialog> {
    let parents = successors(content.parent(), WidgetExt::parent);
    let parts =
        parents.flat_map(|parent| successors(parent.first_child(), WidgetExt::next_sibling));
    parts
        .filter_map(|part| part.downcast().ok())
        .filter(|dialog: &adw::Dialog| dialog.is_mapped())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;
    use crate::screen::{self, frames};

    #[gtk::test]
    #[ignore = "needs a display"]
    fn the_layout_waits_for_each_dialog_that_is_visible() {
        screen::start();
        for has_animations in [false, true] {
            gtk::Settings::default().unwrap().set_gtk_enable_animations(has_animations);
            let content: gtk::Widget = gtk::Box::new(gtk::Orientation::Vertical, 0).upcast();
            let window = adw::ApplicationWindow::builder().content(&content).build();
            window.set_default_size(500, 400);
            window.present();
            let is_done = Rc::new(Cell::new(false));
            let close = || {
                is_done.set(false);
                let done = Rc::clone(&is_done);
                close_all(&content, move || done.set(true));
            };
            close();
            assert!(is_done.get(), "without a dialog, there is nothing to wait for");

            let dialogs = [(); 2].map(|()| {
                let dialog = adw::Dialog::builder().title("Test").content_width(300).build();
                dialog.present(Some(&window));
                dialog
            });
            frames(&window, 40);
            assert!(dialogs.iter().all(WidgetExt::is_mapped));
            // The user has just closed the upper one.
            dialogs[1].close();
            assert_eq!(dialogs[1].is_mapped(), has_animations, "it fades out");
            close();
            assert_eq!(!is_done.get(), has_animations);
            for _ in 0..200 {
                assert!(!is_done.get() || !dialogs.iter().any(WidgetExt::is_mapped));
                frames(&window, 1);
            }
            assert!(is_done.get(), "the layout can change now");
            window.destroy();
        }
    }

    #[gtk::test]
    #[ignore = "needs a display"]
    fn a_question_starts_at_its_default_answer_in_each_width() {
        screen::start();
        let cases = [(Some("stay"), "Stay Connected"), (None, "Cancel")];
        for (width, (default, expected)) in
            [360, 1000].into_iter().flat_map(|width| cases.map(|case| (width, case)))
        {
            let window = adw::ApplicationWindow::builder().content(&gtk::Label::new(None)).build();
            window.set_default_size(width, 600);
            window.present();
            frames(&window, 20);
            let dialog = adw::AlertDialog::new(Some("Stay Connected?"), Some("Halfop can stay."));
            for (name, label) in [("no", "Cancel"), ("quit", "Quit"), ("stay", "Stay Connected")] {
                dialog.add_response(name, label);
            }
            dialog.set_close_response("no");
            let focus = || {
                frames(&window, 40);
                let button = GtkWindowExt::focus(&window).and_downcast::<gtk::Button>();
                button.and_then(|button| button.label()).unwrap()
            };
            dialog.set_default_response(default);
            ask(&dialog, &window);
            assert_eq!(focus(), expected, "{width}");
            window.destroy();
        }
    }
}
