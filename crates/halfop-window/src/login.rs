//! The dialog for another account or password after a refused login.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Password, Request};

use crate::setup::{self, Form};

/// `send` gets the new login when the user confirms it.
pub fn dialog(network: &str, account: &str, send: impl Fn(Request) + 'static) -> adw::Dialog {
    let name = setup::entry(&gettext("_Account"));
    name.set_text(account);
    let password = setup::password_entry(&gettext("Pass_word"));
    let rows = [name.upcast_ref(), password.upcast_ref()];
    let Form { page, button, .. } = Form::new(&rows, &gettext("_Connect"));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    let title = gettext("Log In to {network}").replace("{network}", network);
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(setup::WIDTH)
        .focus_widget(&password)
        .child(&view)
        .build();

    let update = {
        let (name, password, button) = (name.clone(), password.clone(), button.clone());
        move || {
            button.set_sensitive(!setup::text(&name).is_empty() && !password.text().is_empty());
        }
    };
    update();
    let changed = update.clone();
    name.connect_changed(move |_| changed());
    password.connect_changed(move |_| update());

    let network = network.to_owned();
    let confirm = {
        let (name, field) = (name.clone(), password.clone());
        let (dialog, button) = (dialog.downgrade(), button.clone());
        Rc::new(move || {
            if !button.is_sensitive() {
                return;
            }
            send(Request::LogIn {
                network: network.clone(),
                account: setup::text(&name),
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
    name.connect_entry_activated(move |_| enter());
    password.connect_entry_activated(move |_| confirm());
    dialog
}
