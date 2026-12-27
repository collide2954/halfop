//! The form for a new network.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{NetworkSettings, Password, Request};

/// The networks of the list. The last entry of the form is any other server.
const KNOWN: [(&str, &str); 2] = [("Libera.Chat", "irc.libera.chat"), ("OFTC", "irc.oftc.net")];
const TLS_PORT: u16 = 6697;
/// The width of each form, in pixels.
pub const WIDTH: i32 = 420;

/// The rows, the main button and the problem of a form. The library decides each size and each gap.
#[derive(Clone, Debug)]
pub struct Form {
    pub page: adw::PreferencesPage,
    fields: adw::PreferencesGroup,
    pub button: gtk::Button,
    problem: gtk::Label,
}

impl Form {
    pub fn new(rows: &[&gtk::Widget], action: &str) -> Self {
        let fields = adw::PreferencesGroup::new();
        for row in rows {
            fields.add(*row);
        }
        let problem = gtk::Label::builder()
            .wrap(true)
            .margin_bottom(6)
            .visible(false)
            .accessible_role(gtk::AccessibleRole::Alert)
            .css_classes(["error"])
            .build();
        let button = gtk::Button::builder()
            .label(action)
            .use_underline(true)
            .halign(gtk::Align::Center)
            .css_classes(["pill", "suggested-action"])
            .build();
        let end = adw::PreferencesGroup::new();
        end.add(&problem);
        end.add(&button);
        let page = adw::PreferencesPage::new();
        page.add(&fields);
        page.add(&end);
        Self { page, fields, button, problem }
    }

    /// The height that the library misses for a text of more than one line. It measures a page without its width.
    pub fn missing_height(&self) -> i32 {
        let scroll = self.page.first_child().and_downcast::<gtk::ScrolledWindow>();
        scroll.and_then(|scroll| scroll.child()).map_or(0, |content| {
            let height = |width| content.measure(gtk::Orientation::Vertical, width).1;
            (height(WIDTH) - height(-1)).max(0)
        })
    }
}

pub fn entry(name: &str) -> adw::EntryRow {
    adw::EntryRow::builder().title(name).use_underline(true).build()
}

pub fn password_entry(name: &str) -> adw::PasswordEntryRow {
    adw::PasswordEntryRow::builder().title(name).use_underline(true).build()
}

/// The text of a field without the spaces around it.
pub fn text(field: &impl IsA<gtk::Editable>) -> String {
    field.text().trim().to_owned()
}

/// The form for a network, with as few fields as possible.
#[derive(Clone, Debug)]
pub struct Setup {
    pub form: Form,
    network: adw::ComboRow,
    server: adw::EntryRow,
    nick: adw::EntryRow,
    channel: adw::EntryRow,
    is_registered: adw::SwitchRow,
    account: adw::EntryRow,
    password: adw::PasswordEntryRow,
    /// The account that the form suggests, which is the nick.
    suggested: Rc<RefCell<String>>,
    /// The name of the network that the form has sent.
    sent: Rc<RefCell<Option<String>>>,
}

impl Setup {
    pub fn new(send: impl Fn(Request) + 'static) -> Self {
        let names = gtk::StringList::new(&KNOWN.map(|(name, _)| name));
        names.append(&gettext("Other server"));
        let network = adw::ComboRow::builder()
            .title(gettext("N_etwork"))
            .use_underline(true)
            .model(&names)
            .build();
        let server = entry(&gettext("_Server, such as irc.example.org:6697"));
        let nick = entry(&gettext("_Nick, which everyone sees"));
        let channel = entry(&gettext("C_hannel, such as #fedora"));
        let is_registered = adw::SwitchRow::builder()
            .title(gettext("This nick is _registered"))
            .subtitle(gettext("Halfop then logs in with its password"))
            .use_underline(true)
            .build();
        let account = entry(&gettext("_Account"));
        let password = password_entry(&gettext("Pass_word"));
        let form = Form::new(
            &[
                network.upcast_ref(),
                server.upcast_ref(),
                nick.upcast_ref(),
                channel.upcast_ref(),
                is_registered.upcast_ref(),
                account.upcast_ref(),
                password.upcast_ref(),
            ],
            &gettext("_Connect"),
        );
        let setup = Self {
            form,
            network,
            server,
            nick,
            channel,
            is_registered,
            account,
            password,
            suggested: Rc::default(),
            sent: Rc::default(),
        };
        setup.connect(send);
        setup
    }

    fn connect(&self, send: impl Fn(Request) + 'static) {
        let update = {
            let setup = self.clone();
            move || setup.update()
        };
        let changed = update.clone();
        self.network.connect_selected_notify(move |_| changed());
        let changed = update.clone();
        self.is_registered.connect_active_notify(move |_| changed());
        let entries = [&self.server, &self.nick, &self.channel, &self.account];
        for row in entries {
            let changed = update.clone();
            row.connect_changed(move |_| changed());
        }
        let changed = update.clone();
        self.password.connect_changed(move |_| changed());
        update();

        let setup = self.clone();
        let send = Rc::new(move || {
            if !setup.is_complete() || setup.sent.borrow().is_some() {
                return;
            }
            let request = setup.request();
            if let Request::AddNetwork { settings, .. } = &request {
                setup.sent.replace(Some(settings.name.clone()));
            }
            setup.form.problem.set_visible(false);
            setup.update();
            send(request);
        });
        let press = Rc::clone(&send);
        self.form.button.connect_clicked(move |_| press());
        for row in entries {
            let send = Rc::clone(&send);
            row.connect_entry_activated(move |_| send());
        }
        self.password.connect_entry_activated(move |_| send());
    }

    /// Shows the fields that the choices need, and allows only a complete form.
    fn update(&self) {
        let is_other = self.known().is_none();
        self.server.set_visible(is_other);
        let is_registered = self.is_registered.is_active();
        self.account.set_visible(is_registered);
        self.password.set_visible(is_registered);
        self.suggest_account();
        self.form.button.set_sensitive(self.is_complete() && self.sent.borrow().is_none());
    }

    /// The account is almost always the nick, so it follows the nick until the user changes it.
    fn suggest_account(&self) {
        let nick = text(&self.nick);
        let suggested = self.suggested.replace(nick.clone());
        if suggested != nick && text(&self.account) == suggested {
            self.account.set_text(&nick);
        }
    }

    fn known(&self) -> Option<(&'static str, &'static str)> {
        KNOWN.get(self.network.selected() as usize).copied()
    }

    fn is_complete(&self) -> bool {
        !text(&self.nick).is_empty()
            && (self.known().is_some() || !text(&self.server).is_empty())
            && (!self.is_registered.is_active() || !self.password.text().is_empty())
    }

    fn request(&self) -> Request {
        let nick = text(&self.nick);
        let (name, host, port) = self.known().map_or_else(
            || {
                let (host, port) = address(&text(&self.server));
                (host.clone(), host, port)
            },
            |(name, host)| (name.to_owned(), host.to_owned(), TLS_PORT),
        );
        let is_registered = self.is_registered.is_active();
        let account = is_registered
            .then(|| Some(text(&self.account)).filter(|account| !account.is_empty()))
            .map(|account| account.unwrap_or_else(|| nick.clone()));
        let password = is_registered.then(|| Password(self.password.text().to_string()));
        Request::AddNetwork {
            settings: NetworkSettings {
                name,
                host,
                port,
                tls: true,
                nick,
                second_nick: None,
                real_name: None,
                account,
                channels: channels(&text(&self.channel)),
                connect: true,
            },
            password,
        }
    }

    /// Explains the words of the form to a person who uses IRC for the first time.
    pub fn explain(&self) {
        self.form.fields.set_description(Some(&gettext(
            "A network has many channels, and a channel is a room for one topic. Your nick is your name there. \
             It does not have to be your real name.",
        )));
    }

    /// `run` starts each time that the form gets another height.
    pub fn connect_resized(&self, run: impl Fn() + Clone + 'static) {
        let other = run.clone();
        self.network.connect_selected_notify(move |_| run());
        self.is_registered.connect_active_notify(move |_| other());
    }

    /// The name of the network that the form waits for.
    pub fn sent(&self) -> Option<String> {
        self.sent.borrow().clone()
    }

    pub fn show_problem(&self, problem: &str) {
        self.sent.take();
        self.form.problem.set_text(problem);
        self.form.problem.set_visible(true);
        self.update();
    }

    /// Makes the form ready for another network.
    pub fn reset(&self) {
        self.sent.take();
        self.password.set_text("");
        self.channel.set_text("");
        self.form.problem.set_visible(false);
        self.update();
    }
}

/// The host and the port of a server, such as `irc.example.org:6697` or `[2001:db8::1]:6697`.
fn address(text: &str) -> (String, u16) {
    let (host, port) = match text.rsplit_once(':') {
        // More than one colon belongs to an address of IPv6, whose brackets divide it from the port.
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
            port.parse().map_or((text, TLS_PORT), |port| (host, port))
        }
        _ => (text, TLS_PORT),
    };
    (host.trim_start_matches('[').trim_end_matches(']').to_owned(), port)
}

/// The channels that a user types with or without their sign.
pub fn channels(text: &str) -> Vec<String> {
    text.split([' ', ','])
        .filter(|channel| !channel.is_empty())
        .map(|channel| {
            if channel.starts_with(['#', '&']) { channel.to_owned() } else { format!("#{channel}") }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_can_have_a_port() {
        for (text, host, port) in [
            ("irc.a.test", "irc.a.test", 6697),
            ("irc.a.test:7000", "irc.a.test", 7000),
            ("2001:db8::1", "2001:db8::1", 6697),
            ("[2001:db8::1]", "2001:db8::1", 6697),
            ("[2001:db8::1]:7000", "2001:db8::1", 7000),
            ("irc.a.test:", "irc.a.test:", 6697),
        ] {
            assert_eq!(address(text), (host.to_owned(), port), "{text}");
        }
    }

    #[test]
    fn a_channel_needs_no_sign() {
        assert_eq!(channels("fedora, #gtk  &local"), ["#fedora", "#gtk", "&local"]);
        assert_eq!(channels(" "), [""; 0]);
    }
}
