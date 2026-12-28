//! The forms and the questions for the networks, in dialogs above the chats.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::glib;
use halfop_link::{MOST_COUNTED, Network, NetworkSettings, Request};

use crate::dialogs;
use crate::form;
use crate::irc_address::Address;
use crate::menu::Choice;
use crate::model::Place;
use crate::setup::Setup;
use crate::steps;

pub struct Networks {
    frame: adw::ApplicationWindow,
    send: Rc<dyn Fn(Request)>,
    /// The settings window, while it is open.
    settings: Box<dyn Fn() -> Option<adw::PreferencesDialog>>,
    /// The form, while it is open.
    form: Rc<RefCell<Option<Setup>>>,
    /// What the user wants to do once the settings of the network come.
    wish: Cell<Option<Wish>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Wish {
    Edit,
    EditNick,
    Remove,
    /// Copies the address of this channel.
    CopyAddress(String),
}

impl Networks {
    /// `send` passes a request to the background part.
    pub fn new(
        frame: &adw::ApplicationWindow,
        send: impl Fn(Request) + 'static,
        settings: impl Fn() -> Option<adw::PreferencesDialog> + 'static,
    ) -> Self {
        Self {
            frame: frame.clone(),
            send: Rc::new(send),
            settings: Box::new(settings),
            form: Rc::default(),
            wish: Cell::default(),
        }
    }

    /// Does what the user chose in the menu of a network.
    pub fn choose(&self, network: &str, choice: Choice) {
        let network = network.to_owned();
        match choice {
            Choice::Edit => self.ask(network, Wish::Edit),
            Choice::EditNick => self.ask(network, Wish::EditNick),
            Choice::Remove => self.ask(network, Wish::Remove),
            // The window has the list of channels.
            Choice::Browse => {}
            Choice::MarkAsRead => (self.send)(Request::SeeAll { network: Some(network) }),
            Choice::Connect => (self.send)(Request::Connect { network }),
            Choice::Disconnect(until) => (self.send)(Request::Disconnect { network, until }),
        }
    }

    pub fn copy_address(&self, Place { network, chat }: Place) {
        self.ask(network, Wish::CopyAddress(chat));
    }

    /// Asks for a new network with the server of a link.
    pub fn add_of(&self, networks: &[Network], address: &Address) {
        self.add(networks);
        if let Some(setup) = &*self.form.borrow() {
            setup.suggest(address);
        }
    }

    /// Only the background part knows all settings.
    fn ask(&self, network: String, wish: Wish) {
        self.wish.set(Some(wish));
        (self.send)(Request::Settings { network });
    }

    /// Continues with the settings that the user waits for.
    ///
    /// The result is the address that the user wants to copy.
    pub fn answer(
        &self,
        settings: NetworkSettings,
        messages: u64,
        networks: &[Network],
    ) -> Option<String> {
        let wish = self.wish.take()?;
        if let Wish::CopyAddress(channel) = wish {
            return Some(address(&settings, &channel));
        }
        let send = Rc::clone(&self.send);
        if wish == Wish::Remove {
            let question = question(&settings, messages, move |request| send(request));
            dialogs::ask(&question, &self.frame);
            return None;
        }
        let names = networks.iter().map(|network| network.name.clone());
        let others = names.filter(|name| *name != settings.name).collect();
        let title = gettext("Edit {network}").replace("{network}", &settings.name);
        let setup = Setup::edit(settings, others, move |request| send(request));
        let nick = (wish == Wish::EditNick).then(|| setup.nick.clone());
        self.open(&title, setup, nick.as_ref());
        None
    }

    /// Opens the form for a further network.
    pub fn add(&self, networks: &[Network]) {
        let send = Rc::clone(&self.send);
        let names = networks.iter().map(|network| network.name.clone()).collect();
        self.open(&gettext("Add a Network"), Setup::new(names, move |request| send(request)), None);
    }

    /// Without a focus, the user starts at the first row.
    fn open(&self, title: &str, setup: Setup, focus: Option<&adw::EntryRow>) {
        if self.form.borrow().is_some() {
            return;
        }
        let form = Rc::clone(&self.form);
        setup.form.open(title, (self.settings)().as_ref(), &self.frame, move || drop(form.take()));
        if let Some(focus) = focus {
            focus.grab_focus();
        }
        self.form.replace(Some(setup));
    }

    /// Closes the form that has sent this network. The result says whether the network needs a new connection for the
    /// change.
    pub fn finish(&self, network: &str) -> bool {
        let form = self.form.borrow_mut().take_if(|setup| setup.waits_for(network));
        let Some(setup) = form else { return false };
        steps::leave(&setup.form.view);
        setup.needs_connection()
    }

    /// Lets the user send a form again whose answer is lost, because the background part is a new one.
    pub fn release(&self) {
        if let Some(setup) = &*self.form.borrow()
            && setup.is_waiting()
        {
            setup.release(None);
        }
    }

    /// Shows a problem in the form that has caused it. Without such a form, the result is false.
    pub fn show_problem(&self, text: &str) -> bool {
        let form = self.form.borrow();
        let setup = form.as_ref().filter(|setup| setup.is_waiting());
        if let Some(setup) = setup {
            setup.release(Some(text));
        }
        setup.is_some()
    }
}

/// A link to a channel, as other programs know it. The usual port stays away.
fn address(settings: &NetworkSettings, channel: &str) -> String {
    let (scheme, usual) = if settings.tls { ("ircs", 6697) } else { ("irc", 6667) };
    let host = &settings.host;
    let host = if host.contains(':') { format!("[{host}]") } else { host.clone() };
    let port = Some(settings.port).filter(|port| *port != usual);
    let port = port.map_or_default(|port| format!(":{port}"));
    // The sign of the channel is not escaped in the links that people write.
    let channel = glib::Uri::escape_string(channel, Some("#&+!"), false);
    format!("{scheme}://{host}{port}/{channel}")
}

/// The question before a network goes away. Its password always goes too, and its history only if the user wants it.
fn question(
    settings: &NetworkSettings,
    messages: u64,
    send: impl Fn(Request) + 'static,
) -> adw::AlertDialog {
    let network = settings.name.clone();
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Remove {network}?").replace("{network}", &network))
        .body(consequences(settings.account.is_some(), messages))
        .close_response("cancel")
        .build();
    dialog.add_response("cancel", &gettext("_Cancel"));
    dialog.add_response("remove", &gettext("_Remove"));
    dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    let deletes_history = form::switch(&gettext("_Delete history too"));
    if messages > 0 {
        let group = adw::PreferencesGroup::new();
        group.add(&deletes_history);
        dialog.set_extra_child(Some(&group));
    }
    dialog.connect_response(Some("remove"), move |_, _| {
        let (network, deletes_history) = (network.clone(), deletes_history.is_active());
        send(Request::RemoveNetwork { network, deletes_history });
    });
    dialog
}

/// What stays and what goes when the user removes a network.
fn consequences(has_password: bool, messages: u64) -> String {
    let count = u32::try_from(messages).unwrap_or(u32::MAX);
    let history = match messages {
        0 => gettext("It has no stored messages."),
        1..MOST_COUNTED => ngettext(
            "Its %d stored message stays on this computer unless you delete the history too.",
            "Its %d stored messages stay on this computer unless you delete the history too.",
            count,
        )
        .replace("%d", &count.to_string()),
        _ => gettext(
            "More than 100,000 stored messages stay on this computer unless you delete the history too.",
        ),
    };
    if has_password {
        format!("{history} {}", gettext("Its password is always deleted."))
    } else {
        history
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_the_number_of_messages() {
        let text = consequences(true, 1);
        assert!(text.contains("1 stored message stays") && text.contains("password"), "{text}");
        let text = consequences(false, 99_999);
        assert!(text.contains("99999 stored messages") && !text.contains("password"), "{text}");
        let text = consequences(false, MOST_COUNTED);
        assert!(text.contains("More than 100,000 stored messages"), "{text}");
        assert!(consequences(true, 0).contains("no stored messages"));
    }
}
