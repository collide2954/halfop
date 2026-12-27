//! A menu at a place in a part of the window.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

pub struct Popup {
    menu: gtk::PopoverMenu,
    /// What had the focus before the menu.
    before: Rc<RefCell<Option<glib::WeakRef<gtk::Widget>>>>,
}

impl Popup {
    /// The parent has to stay while the menu is open, so it is not a row of a list.
    pub fn new(parent: &impl IsA<gtk::Widget>) -> Self {
        let menu = gtk::PopoverMenu::builder().has_arrow(false).halign(gtk::Align::Start).build();
        menu.set_parent(parent);
        let weak = menu.downgrade();
        parent.connect_destroy(move |_| {
            if let Some(menu) = weak.upgrade() {
                menu.unparent();
            }
        });
        let before = Rc::new(RefCell::new(None::<glib::WeakRef<gtk::Widget>>));
        let focus = Rc::clone(&before);
        menu.connect_closed(move |_| {
            if let Some(widget) = focus.take().and_then(|widget| widget.upgrade()) {
                widget.grab_focus();
            }
        });
        Self { menu, before }
    }

    /// Opens a menu beside an area of the parent.
    pub fn open(&self, menu: &gio::Menu, area: &gdk::Rectangle) {
        let focus = self.menu.root().and_then(|root| root.focus());
        self.before.replace(focus.map(|focus| focus.downgrade()));
        self.menu.set_menu_model(Some(menu));
        self.menu.set_pointing_to(Some(area));
        self.menu.popup();
    }

    #[cfg(test)]
    pub fn close(&self) {
        self.menu.popdown();
    }

    pub fn connect_closed(&self, run: impl Fn() + 'static) {
        self.menu.connect_closed(move |_| run());
    }
}
