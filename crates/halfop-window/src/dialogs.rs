//! Closes the dialogs of a window before its layout changes.
//!
//! A closed dialog fades out for a moment. When the window gets a size with another layout in that time, `libadwaita` uses
//! the dialog after it is freed.

use std::cell::Cell;
use std::iter::successors;

use adw::prelude::*;
use gtk::glib;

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
}
