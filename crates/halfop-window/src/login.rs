//! The dialog for another account or password after a refused login.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Password, Request};

use crate::setup::{self, Row};

/// `send` gets the new login when the user confirms it.
pub fn dialog(network: &str, account: &str, send: impl Fn(Request) + 'static) -> adw::Dialog {
    let grid = setup::grid();
    let name = Row::new(&grid, 0, &gettext("_Account"), gtk::Entry::new());
    name.field.set_text(account);
    let password = gtk::PasswordEntry::builder().show_peek_icon(true).build();
    let password = Row::new(&grid, 1, &gettext("Pass_word"), password);
    let button = setup::main_button(&gettext("_Connect"));
    grid.attach(&button, 1, 2, 1, 1);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&setup::page(&grid)));
    let title = gettext("Log In to {network}").replace("{network}", network);
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(setup::WIDTH)
        .focus_widget(&password.field)
        .child(&view)
        .build();

    let update = {
        let (name, password, button) = (name.clone(), password.clone(), button.clone());
        move || {
            button.set_sensitive(!name.text().is_empty() && !password.field.text().is_empty());
        }
    };
    update();
    let changed = update.clone();
    name.field.connect_changed(move |_| changed());
    password.field.connect_changed(move |_| update());

    let network = network.to_owned();
    let confirm = {
        let (name, field) = (name.clone(), password.field.clone());
        let (dialog, button) = (dialog.downgrade(), button.clone());
        Rc::new(move || {
            if !button.is_sensitive() {
                return;
            }
            send(Request::LogIn {
                network: network.clone(),
                account: name.text(),
                password: Password(field.text().to_string()),
            });
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
        })
    };
    let press = Rc::clone(&confirm);
    button.connect_clicked(move |_| press());
    let enter = Rc::clone(&confirm);
    name.field.connect_activate(move |_| enter());
    password.field.connect_activate(move |_| confirm());
    dialog
}
