//! The form for a new network, and the same form for the settings of one that is there.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use halfop_link::{NetworkSettings, Password, Request, is_nick};

use crate::form::{Fields, Form, entry, password_entry, switch, text};
use crate::irc_address::{Address, with_port};

/// The networks of the list. The last entry of the form is any other server.
const KNOWN: [(&str, &str); 6] = [
    ("Libera.Chat", "irc.libera.chat"),
    ("OFTC", "irc.oftc.net"),
    ("hackint", "irc.hackint.org"),
    ("EsperNet", "irc.esper.net"),
    ("Snoonet", "irc.snoonet.org"),
    ("Rizon", "irc.rizon.net"),
];
const TLS_PORT: u16 = 6697;
const PLAIN_PORT: u16 = 6667;

/// The form for a network. A new one needs as few fields as possible, so the others appear only afterwards.
#[derive(Clone, Debug)]
pub struct Setup {
    pub form: Form,
    network: adw::ComboRow,
    name: adw::EntryRow,
    server: adw::EntryRow,
    pub nick: adw::EntryRow,
    second_nick: adw::EntryRow,
    real_name: adw::EntryRow,
    channel: adw::EntryRow,
    is_registered: adw::SwitchRow,
    account: adw::EntryRow,
    password: adw::PasswordEntryRow,
    connects: adw::SwitchRow,
    /// The settings that the user changes. A new network has none.
    old: Option<Rc<NetworkSettings>>,
    /// The names of the other networks.
    others: Rc<[String]>,
    /// The account that the form suggests, which is the nick.
    suggested: Rc<RefCell<String>>,
    /// The settings that the form has sent, until their answer comes.
    sent: Rc<RefCell<Option<NetworkSettings>>>,
}

impl Setup {
    /// The form for a new network. `others` has the names of all networks.
    pub fn new(others: Vec<String>, send: impl Fn(Request) + 'static) -> Self {
        let setup = Self::build(None, others);
        // The next network is most likely one that is not there yet.
        let is_new = |(name, _): &(&str, &str)| !setup.others.iter().any(|other| other == name);
        let place = KNOWN.iter().position(is_new).unwrap_or(KNOWN.len());
        setup.network.set_selected(u32::try_from(place).unwrap_or_default());
        setup.connects.set_active(true);
        setup.connect(send);
        setup
    }

    /// Fills in the server and the channel of a link. The user still decides whether to connect.
    pub fn suggest(&self, address: &Address) {
        let place = KNOWN.iter().position(|(_, host)| address.is_on(host));
        let is_new =
            place.is_none_or(|place| !self.others.iter().any(|other| other == KNOWN[place].0));
        let place = place.filter(|_| is_new && address.port.is_none_or(|port| port == TLS_PORT));
        if place.is_none() {
            self.server.set_text(&address.server());
        }
        self.network.set_selected(u32::try_from(place.unwrap_or(KNOWN.len())).unwrap_or_default());
        self.channel.set_text(if address.is_channel() { &address.chat } else { "" });
    }

    /// The form for the settings of a network. `others` has the names of all other networks.
    pub fn edit(
        old: NetworkSettings,
        others: Vec<String>,
        send: impl Fn(Request) + 'static,
    ) -> Self {
        let setup = Self::build(Some(Rc::new(old.clone())), others);
        setup.name.set_text(&old.name);
        setup.server.set_text(&server(&old));
        setup.nick.set_text(&old.nick);
        setup.second_nick.set_text(&old.second_nick.unwrap_or_default());
        setup.real_name.set_text(&old.real_name.unwrap_or_default());
        setup.is_registered.set_active(old.account.is_some());
        setup.account.set_text(&old.account.unwrap_or_default());
        setup.connects.set_active(old.connect);
        setup.connect(send);
        setup
    }

    fn build(old: Option<Rc<NetworkSettings>>, others: Vec<String>) -> Self {
        let names = gtk::StringList::new(&KNOWN.map(|(name, _)| name));
        names.append(&gettext("Other server"));
        let network = adw::ComboRow::builder()
            .title(gettext("N_etwork"))
            .use_underline(true)
            .model(&names)
            .build();
        let name = entry(&gettext("Nam_e"));
        let server = entry(&gettext("_Server, such as irc.example.org:6697"));
        let nick = entry(&gettext("_Nick, which everyone sees"));
        let second_nick = entry(&gettext("Secon_d nick, if the first one is taken"));
        let real_name = entry(&gettext("Real na_me, which everyone sees"));
        let channel = entry(&gettext("C_hannel, such as #fedora"));
        let is_registered = switch(&gettext("This nick is _registered"));
        is_registered.set_subtitle(&gettext("Halfop then logs in with its password"));
        let account = entry(&gettext("_Account"));
        let has_password = old.as_ref().is_some_and(|old| old.account.is_some());
        let password = password_entry(&if has_password {
            gettext("Pass_word, empty to keep it")
        } else {
            gettext("Pass_word")
        });
        let connects = switch(&gettext("Connect when I _log in"));
        let form = if old.is_some() {
            let groups = [
                Fields::new(&[name.upcast_ref(), server.upcast_ref(), connects.upcast_ref()]),
                Fields::new(&[nick.upcast_ref(), second_nick.upcast_ref(), real_name.upcast_ref()]),
                Fields::new(&[
                    is_registered.upcast_ref(),
                    account.upcast_ref(),
                    password.upcast_ref(),
                ]),
            ];
            Form::new(&groups, &gettext("Sa_ve"))
        } else {
            let fields = Fields::new(&[
                network.upcast_ref(),
                server.upcast_ref(),
                nick.upcast_ref(),
                channel.upcast_ref(),
                is_registered.upcast_ref(),
                account.upcast_ref(),
                password.upcast_ref(),
                connects.upcast_ref(),
            ]);
            Form::new(&[fields], &gettext("_Connect"))
        };
        Self {
            form,
            network,
            name,
            server,
            nick,
            second_nick,
            real_name,
            channel,
            is_registered,
            account,
            password,
            connects,
            old,
            others: others.into(),
            suggested: Rc::default(),
            sent: Rc::default(),
        }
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
        let entries = [
            &self.name,
            &self.server,
            &self.nick,
            &self.second_nick,
            &self.real_name,
            &self.channel,
            &self.account,
            self.password.upcast_ref(),
        ];
        for row in entries {
            let changed = update.clone();
            row.connect_changed(move |_| changed());
        }
        update();

        let setup = self.clone();
        let send = Rc::new(move || {
            // Enter in a field does the same as the button.
            if !setup.form.button.is_sensitive() {
                return;
            }
            let (settings, password) = setup.entered().settings(setup.old.as_deref());
            setup.sent.replace(Some(settings.clone()));
            setup.form.show_problem(None);
            setup.update();
            send(match setup.old.as_deref() {
                None => Request::AddNetwork { settings, password },
                Some(old) => {
                    Request::ChangeNetwork { network: old.name.clone(), settings, password }
                }
            });
        });
        let press = Rc::clone(&send);
        self.form.button.connect_clicked(move |_| press());
        for row in entries {
            let send = Rc::clone(&send);
            row.connect_entry_activated(move |_| send());
        }
    }

    /// Shows the fields that the choices need, says what is wrong, and allows only a complete form.
    fn update(&self) {
        self.server.set_visible(self.old.is_some() || self.known().is_none());
        let is_registered = self.is_registered.is_active();
        self.account.set_visible(is_registered);
        self.password.set_visible(is_registered);
        self.suggest_account();
        let entered = self.entered();
        let wrong = self.wrong(&entered);
        let is_ready = wrong.is_empty() && entered.is_complete(self.old.as_deref());
        self.form.check(&wrong);
        self.form.button.set_sensitive(is_ready && !self.is_waiting());
    }

    /// The rows whose text is not possible, each with the reason.
    fn wrong(&self, entered: &Entered) -> Vec<(gtk::Widget, String)> {
        let is_taken = self.others.contains(&entered.name);
        // The row that decides the name of the network.
        let (name, reason): (&gtk::Widget, _) = if self.old.is_some() {
            (self.name.upcast_ref(), gettext("Another network has this name"))
        } else if self.known().is_some() {
            (self.network.upcast_ref(), gettext("You already have this network"))
        } else {
            (self.server.upcast_ref(), gettext("You already have this network"))
        };
        let checks: [(&gtk::Widget, Option<String>); 4] = [
            (name, is_taken.then_some(reason)),
            (self.server.upcast_ref(), server_problem(&entered.server)),
            (self.nick.upcast_ref(), nick_problem(&entered.nick)),
            (self.second_nick.upcast_ref(), nick_problem(&entered.second_nick)),
        ];
        let wrong = checks.into_iter().filter_map(|(row, reason)| Some((row.clone(), reason?)));
        wrong.collect()
    }

    /// The account of a new login is almost always the nick, so it follows the nick until the user changes it.
    fn suggest_account(&self) {
        if self.old.as_ref().is_some_and(|old| old.account.is_some()) {
            return;
        }
        let nick = text(&self.nick);
        let suggested = self.suggested.replace(nick.clone());
        if suggested != nick && text(&self.account) == suggested {
            self.account.set_text(&nick);
        }
    }

    fn known(&self) -> Option<(&'static str, &'static str)> {
        KNOWN.get(self.network.selected() as usize).copied()
    }

    fn entered(&self) -> Entered {
        let typed = text(&self.server);
        let (name, server) = match self.known() {
            _ if self.old.is_some() => (text(&self.name), typed),
            Some((name, host)) => (name.to_owned(), host.to_owned()),
            None => (address(&typed, TLS_PORT).0, typed),
        };
        Entered {
            name,
            server,
            nick: text(&self.nick),
            second_nick: text(&self.second_nick),
            real_name: text(&self.real_name),
            channels: channels(&text(&self.channel)),
            account: self.is_registered.is_active().then(|| text(&self.account)),
            password: self.password.text().into(),
            connects: self.connects.is_active(),
        }
    }

    /// Explains the words of the form to a person who uses IRC for the first time.
    pub fn explain(&self) {
        self.form.describe(&gettext(
            "A network has many channels, and a channel is a room for one topic. Your nick is your name there. \
             It does not have to be your real name.",
        ));
    }

    /// Whether the form has sent a network with this name.
    pub fn waits_for(&self, network: &str) -> bool {
        self.sent.borrow().as_ref().is_some_and(|sent| sent.name == network)
    }

    /// Whether the settings that the form has sent have no effect on the current connection.
    pub fn needs_connection(&self) -> bool {
        let sent = self.sent.borrow();
        self.old.as_deref().zip(sent.as_ref()).is_some_and(|(old, new)| needs_connection(old, new))
    }

    pub fn is_waiting(&self) -> bool {
        self.sent.borrow().is_some()
    }

    /// Lets the user send the form again, after a problem or without one.
    pub fn release(&self, problem: Option<&str>) {
        self.sent.take();
        self.form.show_problem(problem);
        self.update();
    }

    /// Makes the form ready for another network.
    pub fn reset(&self) {
        self.password.set_text("");
        self.channel.set_text("");
        self.release(None);
    }
}

/// What the user entered.
#[derive(Debug, Default)]
struct Entered {
    name: String,
    server: String,
    nick: String,
    second_nick: String,
    real_name: String,
    channels: Vec<String>,
    /// There is none without a login.
    account: Option<String>,
    password: String,
    connects: bool,
}

impl Entered {
    fn is_complete(&self, old: Option<&NetworkSettings>) -> bool {
        let has_stored = old.is_some_and(|old| old.account.is_some());
        ![&self.name, &self.server, &self.nick].iter().any(|text| text.is_empty())
            && (self.account.is_none() || has_stored || !self.password.is_empty())
    }

    /// The settings with the new password, if there is one. What the form does not have stays as it was.
    fn settings(self, old: Option<&NetworkSettings>) -> (NetworkSettings, Option<Password>) {
        let tls = old.is_none_or(|old| old.tls);
        let (host, port) = address(&self.server, usual_port(tls));
        let optional = |text: String| Some(text).filter(|text| !text.is_empty());
        let has_login = self.account.is_some();
        let account = self.account.map(|name| optional(name).unwrap_or_else(|| self.nick.clone()));
        let settings = NetworkSettings {
            name: self.name,
            host,
            port,
            tls,
            nick: self.nick,
            second_nick: optional(self.second_nick),
            real_name: optional(self.real_name),
            account,
            channels: old.map_or(self.channels, |old| old.channels.clone()),
            connect: self.connects,
        };
        (settings, optional(self.password).filter(|_| has_login).map(Password))
    }
}

/// A new nick has its effect at once, but a server and an account belong to a connection.
fn needs_connection(old: &NetworkSettings, new: &NetworkSettings) -> bool {
    (&old.host, old.port, old.tls, &old.account) != (&new.host, new.port, new.tls, &new.account)
}

/// Says why a nick is not possible. An empty one is only not complete.
fn nick_problem(nick: &str) -> Option<String> {
    // Without these joiners, a line could end between the signs.
    const SIGNS: &str =
        "[\u{2060}]\u{2060}\\\u{2060}`\u{2060}_\u{2060}^\u{2060}{\u{2060}|\u{2060}}\u{2060}-";
    if nick.is_empty() || is_nick(nick) {
        return None;
    }
    Some(if is_nick(&format!("a{nick}")) {
        gettext("A nick cannot start with a digit or -")
    } else {
        gettext("Only the letters a to z, digits and {signs}").replace("{signs}", SIGNS)
    })
}

/// Finds a text that is no address, such as a link or a port that is no number.
fn server_problem(server: &str) -> Option<String> {
    let (host, _) = address(server, TLS_PORT);
    let has_wrong_port = host.matches(':').count() == 1 && !host.ends_with(':');
    let has_other_sign =
        host.contains(|letter: char| letter.is_whitespace() || "/@,#".contains(letter));
    (has_wrong_port || has_other_sign)
        .then(|| gettext("A server looks like irc.example.org or irc.example.org:6697"))
}

/// The server of a network as the user would type it.
fn server(settings: &NetworkSettings) -> String {
    let NetworkSettings { host, port, tls, .. } = settings;
    if *port == usual_port(*tls) { host.clone() } else { with_port(host, *port) }
}

const fn usual_port(tls: bool) -> u16 {
    if tls { TLS_PORT } else { PLAIN_PORT }
}

/// The host and the port of a server, such as `irc.example.org:6697` or `[2001:db8::1]:6697`.
fn address(text: &str, usual_port: u16) -> (String, u16) {
    let (host, port) = match text.rsplit_once(':') {
        // More than one colon belongs to an address of IPv6, whose brackets divide it from the port.
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
            port.parse().map_or((text, usual_port), |port| (host, port))
        }
        _ => (text, usual_port),
    };
    (host.trim_start_matches('[').trim_end_matches(']').to_owned(), port)
}

/// The channels that a user types with or without their sign.
fn channels(text: &str) -> Vec<String> {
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
            assert_eq!(address(text, TLS_PORT), (host.to_owned(), port), "{text}");
        }
    }

    #[test]
    fn a_channel_needs_no_sign() {
        assert_eq!(channels("fedora, #gtk  &local"), ["#fedora", "#gtk", "&local"]);
        assert_eq!(channels(" "), [""; 0]);
    }

    fn settings() -> NetworkSettings {
        NetworkSettings {
            name: "Test".to_owned(),
            host: "irc.a.test".to_owned(),
            port: 6697,
            tls: true,
            nick: "ada".to_owned(),
            second_nick: Some("ada_".to_owned()),
            real_name: None,
            account: Some("ada".to_owned()),
            channels: vec!["#fedora".to_owned(), "#gtk secret".to_owned()],
            connect: true,
        }
    }

    /// What the form has before the user changes anything.
    fn entered(settings: &NetworkSettings) -> Entered {
        Entered {
            name: settings.name.clone(),
            server: server(settings),
            nick: settings.nick.clone(),
            second_nick: settings.second_nick.clone().unwrap_or_default(),
            real_name: settings.real_name.clone().unwrap_or_default(),
            channels: Vec::new(),
            account: settings.account.clone(),
            password: String::new(),
            connects: settings.connect,
        }
    }

    #[test]
    fn a_form_without_changes_keeps_everything() {
        let plain = NetworkSettings { tls: false, port: 6667, ..settings() };
        let home = NetworkSettings { host: "2001:db8::1".to_owned(), port: 7000, ..plain.clone() };
        for old in [settings(), plain, home, NetworkSettings { account: None, ..settings() }] {
            let entered = entered(&old);
            assert!(entered.is_complete(Some(&old)), "an empty password is the stored one");
            assert_eq!(entered.settings(Some(&old)), (old, None));
        }
    }

    #[test]
    fn a_change_keeps_the_channels() {
        let old = settings();
        let entered = Entered {
            name: "Work".to_owned(),
            server: "irc.b.test:7000".to_owned(),
            second_nick: String::new(),
            password: " new ".to_owned(),
            connects: false,
            ..entered(&old)
        };
        let settings = NetworkSettings {
            name: "Work".to_owned(),
            host: "irc.b.test".to_owned(),
            port: 7000,
            second_nick: None,
            connect: false,
            ..old.clone()
        };
        let password = Some(Password(" new ".to_owned()));
        assert_eq!(entered.settings(Some(&old)), (settings, password));
    }

    #[test]
    fn a_login_needs_a_password_only_the_first_time() {
        let old = NetworkSettings { account: None, ..settings() };
        let mut entered = Entered { account: Some(String::new()), ..entered(&old) };
        assert!(!entered.is_complete(Some(&old)) && !entered.is_complete(None));
        entered.password = "secret".to_owned();
        assert!(entered.is_complete(Some(&old)) && entered.is_complete(None));
        let (settings, password) = entered.settings(None);
        assert_eq!(settings.account.as_deref(), Some("ada"), "the account is the nick");
        assert_eq!(password, Some(Password("secret".to_owned())));
    }

    #[test]
    fn a_login_that_the_user_turns_off_sends_no_password() {
        let old = settings();
        let entered = Entered { account: None, password: "x".to_owned(), ..entered(&old) };
        let (settings, password) = entered.settings(Some(&old));
        assert_eq!((settings.account, password), (None, None));
    }

    #[test]
    fn only_a_server_or_an_account_needs_a_new_connection() {
        let old = settings();
        let same = NetworkSettings {
            name: "Work".to_owned(),
            nick: "beth".to_owned(),
            second_nick: None,
            real_name: Some("Beth".to_owned()),
            connect: false,
            ..old.clone()
        };
        assert!(!needs_connection(&old, &same));
        for new in [
            NetworkSettings { host: "irc.b.test".to_owned(), ..old.clone() },
            NetworkSettings { port: 7000, ..old.clone() },
            NetworkSettings { tls: false, ..old.clone() },
            NetworkSettings { account: None, ..old.clone() },
            NetworkSettings { account: Some("beth".to_owned()), ..old.clone() },
        ] {
            assert!(needs_connection(&old, &new), "{new:?}");
        }
    }

    #[test]
    fn the_form_says_why_a_nick_is_wrong() {
        for nick in ["", "ada", "[a]-9", "_"] {
            assert_eq!(nick_problem(nick), None, "{nick}");
        }
        for nick in ["José", "a b", "a.b", "9 a"] {
            assert!(nick_problem(nick).unwrap().contains("letters a to z"), "{nick}");
        }
        for nick in ["9ada", "-ada", "-"] {
            assert!(nick_problem(nick).unwrap().contains("start"), "{nick}");
        }
    }

    #[test]
    fn a_server_is_an_address() {
        for text in
            ["", "irc.a.test", "irc.a.test:", "irc.a.test:7000", "2001:db8::1", "[::1]:7000"]
        {
            assert_eq!(server_problem(text), None, "{text}");
        }
        for text in ["https://irc.a.test", "irc.a.test 6697", "irc.a.test/6697", "irc.a.test:70000"]
        {
            assert!(server_problem(text).is_some(), "{text}");
        }
    }
}
