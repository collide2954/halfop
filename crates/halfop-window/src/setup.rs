//! The form for a new network.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use halfop_link::{NetworkSettings, Password, Request};

/// The networks of the list. The last entry of the form is any other server.
const KNOWN: [(&str, &str); 2] = [("Libera.Chat", "irc.libera.chat"), ("OFTC", "irc.oftc.net")];
const TLS_PORT: u16 = 6697;
/// The width of each form, in pixels.
pub const WIDTH: i32 = 420;

/// The form, with as few fields as possible.
#[derive(Clone, Debug)]
pub struct Setup {
    pub page: gtk::Widget,
    network: gtk::DropDown,
    server: Row<gtk::Entry>,
    nick: Row<gtk::Entry>,
    channel: Row<gtk::Entry>,
    is_registered: gtk::CheckButton,
    account: Row<gtk::Entry>,
    password: Row<gtk::PasswordEntry>,
    problem: gtk::Label,
    button: gtk::Button,
    /// The name of the network that the form has sent.
    sent: Rc<RefCell<Option<String>>>,
}

/// A field with its name on the left.
#[derive(Clone, Debug)]
pub struct Row<W> {
    label: gtk::Label,
    pub field: W,
}

impl<W: IsA<gtk::Widget>> Row<W> {
    pub fn new(grid: &gtk::Grid, row: i32, name: &str, field: W) -> Self {
        let label = gtk::Label::builder()
            .label(name)
            .use_underline(true)
            .mnemonic_widget(&field)
            .xalign(1.0)
            .css_classes(["quiet"])
            .build();
        field.set_hexpand(true);
        grid.attach(&label, 0, row, 1, 1);
        grid.attach(&field, 1, row, 1, 1);
        Self { label, field }
    }

    fn set_visible(&self, is_visible: bool) {
        self.label.set_visible(is_visible);
        self.field.set_visible(is_visible);
    }
}

impl<W: IsA<gtk::Editable>> Row<W> {
    pub fn text(&self) -> String {
        self.field.text().trim().to_owned()
    }
}

impl Setup {
    pub fn new(send: impl Fn(Request) + 'static) -> Self {
        let grid =
            gtk::Grid::builder().row_spacing(6).column_spacing(12).css_classes(["form"]).build();
        let names = gtk::StringList::new(&KNOWN.map(|(name, _)| name));
        names.append(&gettext("Other server"));
        let network = gtk::DropDown::builder().model(&names).build();
        let first = Row::new(&grid, 0, &gettext("N_etwork"), network.clone());
        let server = Row::new(&grid, 1, &gettext("_Server"), gtk::Entry::new());
        server.field.set_placeholder_text(Some("irc.example.org:6697"));
        let nick = Row::new(&grid, 2, &gettext("_Nick"), gtk::Entry::new());
        nick.field.set_text(&default_nick());
        let channel = Row::new(&grid, 3, &gettext("C_hannel"), gtk::Entry::new());
        channel.field.set_placeholder_text(Some("#fedora"));
        let is_registered = gtk::CheckButton::builder()
            .label(gettext("This nick is _registered"))
            .use_underline(true)
            .build();
        grid.attach(&is_registered, 1, 4, 1, 1);
        let account = Row::new(&grid, 5, &gettext("_Account"), gtk::Entry::new());
        let password = gtk::PasswordEntry::builder().show_peek_icon(true).build();
        let password = Row::new(&grid, 6, &gettext("Pass_word"), password);
        align(&[
            &first.label,
            &server.label,
            &nick.label,
            &channel.label,
            &account.label,
            &password.label,
        ]);
        let problem = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .accessible_role(gtk::AccessibleRole::Alert)
            .css_classes(["error"])
            .build();
        grid.attach(&problem, 1, 7, 1, 1);
        let button = main_button(&gettext("_Connect"));
        grid.attach(&button, 1, 8, 1, 1);
        let page = page(&grid);

        let setup = Self {
            page,
            network,
            server,
            nick,
            channel,
            is_registered,
            account,
            password,
            problem,
            button,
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
        self.is_registered.connect_toggled(move |_| changed());
        let entries = [&self.server, &self.nick, &self.channel, &self.account];
        for row in entries {
            let changed = update.clone();
            row.field.connect_changed(move |_| changed());
        }
        let changed = update.clone();
        self.password.field.connect_changed(move |_| changed());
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
            setup.problem.set_visible(false);
            setup.update();
            send(request);
        });
        let press = Rc::clone(&send);
        self.button.connect_clicked(move |_| press());
        for row in entries {
            let send = Rc::clone(&send);
            row.field.connect_activate(move |_| send());
        }
        self.password.field.connect_activate(move |_| send());
    }

    /// Shows the fields that the choices need, and allows only a complete form.
    fn update(&self) {
        let is_other = self.known().is_none();
        self.server.set_visible(is_other);
        let is_registered = self.is_registered.is_active();
        self.account.set_visible(is_registered);
        self.password.set_visible(is_registered);
        // The account is almost always the nick.
        self.account.field.set_placeholder_text(Some(&self.nick.text()));
        self.button.set_sensitive(self.is_complete() && self.sent.borrow().is_none());
    }

    fn known(&self) -> Option<(&'static str, &'static str)> {
        KNOWN.get(self.network.selected() as usize).copied()
    }

    fn is_complete(&self) -> bool {
        !self.nick.text().is_empty()
            && (self.known().is_some() || !self.server.text().is_empty())
            && (!self.is_registered.is_active() || !self.password.field.text().is_empty())
    }

    fn request(&self) -> Request {
        let nick = self.nick.text();
        let (name, host, port) = self.known().map_or_else(
            || {
                let (host, port) = address(&self.server.text());
                (host.clone(), host, port)
            },
            |(name, host)| (name.to_owned(), host.to_owned(), TLS_PORT),
        );
        let is_registered = self.is_registered.is_active();
        let account = is_registered
            .then(|| Some(self.account.text()).filter(|account| !account.is_empty()))
            .map(|account| account.unwrap_or_else(|| nick.clone()));
        let password = is_registered.then(|| Password(self.password.field.text().to_string()));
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
                channels: channels(&self.channel.text()),
                connect: true,
            },
            password,
        }
    }

    /// `run` starts each time that the form gets another height.
    pub fn connect_resized(&self, run: impl Fn() + Clone + 'static) {
        let other = run.clone();
        self.network.connect_selected_notify(move |_| run());
        self.is_registered.connect_toggled(move |_| other());
    }

    /// The name of the network that the form waits for.
    pub fn sent(&self) -> Option<String> {
        self.sent.borrow().clone()
    }

    pub fn show_problem(&self, text: &str) {
        self.sent.take();
        self.problem.set_text(text);
        self.problem.set_visible(true);
        self.update();
    }

    /// Makes the form ready for another network.
    pub fn reset(&self) {
        self.sent.take();
        self.password.field.set_text("");
        self.channel.field.set_text("");
        self.problem.set_visible(false);
        self.update();
    }
}

/// The fields of a form, below each other.
pub fn grid() -> gtk::Grid {
    gtk::Grid::builder().row_spacing(6).column_spacing(12).css_classes(["form"]).build()
}

/// The button that finishes a form.
pub fn main_button(name: &str) -> gtk::Button {
    gtk::Button::builder()
        .label(name)
        .use_underline(true)
        .halign(gtk::Align::End)
        .margin_top(12)
        .css_classes(["suggested-action"])
        .build()
}

/// A form with the space around it.
pub fn page(grid: &gtk::Grid) -> gtk::Widget {
    let clamp = adw::Clamp::builder()
        .maximum_size(WIDTH)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .child(grid)
        .build();
    let page = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&clamp)
        .build();
    page.upcast()
}

/// Sets one width for the names of all fields, so that nothing moves when a hidden field appears.
fn align(labels: &[&gtk::Label]) {
    let longest = labels.iter().map(|label| label.text().chars().count()).max();
    let width = longest.and_then(|longest| i32::try_from(longest).ok()).unwrap_or(-1);
    for label in labels {
        label.set_width_chars(width);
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
fn channels(text: &str) -> Vec<String> {
    text.split([' ', ','])
        .filter(|channel| !channel.is_empty())
        .map(|channel| {
            if channel.starts_with(['#', '&']) { channel.to_owned() } else { format!("#{channel}") }
        })
        .collect()
}

/// The name of the user at this computer, as far as a nick allows it.
fn default_nick() -> String {
    let name = glib::user_name();
    let letters = name.to_string_lossy();
    letters.chars().filter(char::is_ascii_alphanumeric).take(16).collect()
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
