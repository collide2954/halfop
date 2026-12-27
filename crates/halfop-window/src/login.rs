//! The dialog for another account or password after a refused login.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{Password, Request};

use crate::form::{self, Fields, Form};

/// `send` gets the new login when the user confirms it.
pub fn dialog(network: &str, account: &str, send: impl Fn(Request) + 'static) -> adw::Dialog {
    let name = form::entry(&gettext("_Account"));
    name.set_text(account);
    let password = form::password_entry(&gettext("Pass_word"));
    let fields = Fields::new(&[name.upcast_ref(), password.upcast_ref()]);
    let form = Form::new(&[fields], &gettext("_Connect"));
    let dialog = form.dialog(&gettext("Log In to {network}").replace("{network}", network));
    dialog.set_focus(Some(&password));
    let button = form.button;

    let update = {
        let (name, password, button) = (name.clone(), password.clone(), button.clone());
        move || {
            button.set_sensitive(!form::text(&name).is_empty() && !password.text().is_empty());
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
                account: form::text(&name),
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
