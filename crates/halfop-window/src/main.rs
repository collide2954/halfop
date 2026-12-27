//! The window of Halfop. It shows what the background part has, and can close at any time.

mod about;
mod address;
mod announce;
mod arguments;
mod color;
mod completion;
mod conversation;
#[cfg(test)]
mod design;
mod dialogs;
mod drafts;
mod field;
mod form;
mod header;
mod jump;
mod link;
mod lists;
mod login;
mod memory;
mod menu;
mod message;
mod mistake;
mod model;
mod networks;
mod peek;
mod people;
mod person;
mod popup;
mod results;
mod rows;
#[cfg(test)]
mod screen;
mod search;
mod search_page;
mod selection;
mod sending;
mod settings;
mod setup;
mod sidebar;
mod status;
mod suggestions;
mod text;
mod typing;
mod width;
mod window;
mod writers;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use halfop_crash::Part;
use halfop_link::Request;

use crate::arguments::Wish;
use crate::window::Window;

const ID: &str = "io.github.collide2954.Halfop";
/// The folder with the translations of an installed Halfop.
const TRANSLATIONS: &str = "/usr/share/locale";

fn main() -> glib::ExitCode {
    halfop_crash::watch(Part::Window, String::new());
    // Without translations, all texts stay in English.
    gettextrs::setlocale(gettextrs::LocaleCategory::LcAll, "");
    let _ = gettextrs::bindtextdomain("halfop", TRANSLATIONS);
    let _ = gettextrs::textdomain("halfop");

    // A second start passes its arguments on to the window that already runs, and ends.
    let app = adw::Application::builder()
        .application_id(ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(|app| {
        // The libraries tell their versions only after their start.
        halfop_crash::watch(Part::Window, about::libraries());
        load_style();
        // A topic or a message that gets the focus stays as it is.
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_label_select_on_focus(false);
        }
        // Both close the window, and the user has decided whether the connections stay.
        app.set_accels_for_action("win.close", &["<Control>w", "<Control>q"]);
        for (action, keys) in [
            ("win.next-chat", "<Alt>Down"),
            ("win.previous-chat", "<Alt>Up"),
            ("win.move-chat-up", "<Alt><Shift>Up"),
            ("win.move-chat-down", "<Alt><Shift>Down"),
            ("win.narrower-list", "<Alt><Shift>Left"),
            ("win.wider-list", "<Alt><Shift>Right"),
            ("win.mark-all-as-read", "<Shift>Escape"),
            ("win.members", "F9"),
            ("win.jump", "<Control>k"),
            ("win.search", "<Control>f"),
            ("win.settings", "<Control>comma"),
        ] {
            app.set_accels_for_action(action, &[keys]);
        }
        for number in 1..=9 {
            let keys = [format!("<Alt>{number}"), format!("<Alt>KP_{number}")];
            let action = format!("win.open-pin(uint32 {number})");
            app.set_accels_for_action(&action, &keys.each_ref().map(String::as_str));
        }
    });
    let current: Rc<RefCell<Option<Rc<Window>>>> = Rc::default();
    let known = Rc::clone(&current);
    let window = move |app: &adw::Application| {
        Rc::clone(known.borrow_mut().get_or_insert_with(|| Window::new(app)))
    };
    let start = window.clone();
    app.connect_activate(move |app| start(app).present());
    let known = Rc::clone(&current);
    app.connect_command_line(move |app, line| {
        let target = match arguments::read(&line.arguments()) {
            Wish::Show(target) => target,
            Wish::Quit if known.borrow().is_some() => {
                app.activate_action("quit", None);
                return glib::ExitCode::SUCCESS;
            }
            Wish::Quit => return tell(&Request::Quit),
            Wish::GoOffline => return tell(&Request::GoOffline),
        };
        let window = window(app);
        if let Some(target) = target {
            window.open_at(target);
        }
        window.present();
        glib::ExitCode::SUCCESS
    });
    let quit = gio::ActionEntry::builder("quit")
        .activate(move |app: &adw::Application, _, _| match &*current.borrow() {
            Some(window) => window.quit(),
            None => app.quit(),
        })
        .build();
    app.add_action_entries([quit]);
    #[cfg(debug_assertions)]
    glib::timeout_add_local_once(std::time::Duration::from_secs(1), halfop_crash::panic_for_test);
    app.run()
}

/// Sends a request to the background part. If it does not run, it has already done all of this.
fn tell(request: &Request) -> glib::ExitCode {
    let _ = link::tell(request);
    glib::ExitCode::SUCCESS
}

fn load_style() {
    let provider = gtk::CssProvider::new();
    // The desktop decides between light and dark, and the style sheet has colors for both.
    let follow = {
        let provider = provider.clone();
        move |style: &adw::StyleManager| {
            provider.set_prefers_color_scheme(if style.is_dark() {
                gtk::InterfaceColorScheme::Dark
            } else {
                gtk::InterfaceColorScheme::Light
            });
            provider.set_prefers_contrast(if style.is_high_contrast() {
                gtk::InterfaceContrast::More
            } else {
                gtk::InterfaceContrast::NoPreference
            });
        }
    };
    let style = adw::StyleManager::default();
    follow(&style);
    style.connect_dark_notify(follow.clone());
    style.connect_high_contrast_notify(follow);
    provider.load_from_string(include_str!("style.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}
