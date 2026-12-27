use std::iter::successors;
use std::time::Duration;

use halfop_link::{Chat, Keyword, State};

use super::*;
use crate::screen::{self, frames};

/// An open settings window with all requests that it sends.
struct Stage {
    frame: gtk::Window,
    settings: Settings,
    requests: Rc<RefCell<Vec<Request>>>,
}

impl Stage {
    fn new() -> Self {
        screen::start();
        let requests = Rc::new(RefCell::default());
        let sent: Rc<RefCell<Vec<Request>>> = Rc::clone(&requests);
        let settings = Settings::new(Handlers {
            send: Box::new(move |request| sent.borrow_mut().push(request)),
            add_network: Box::new(|| {}),
            pause_shortcuts: Box::new(|_| {}),
            delete_all: Box::new(|| {}),
            edit: Box::new(|_| {}),
        });
        let frame = adw::Window::builder().default_width(700).default_height(700).build();
        frame.set_content(Some(&gtk::Label::new(None)));
        frame.present();
        settings.open(&frame, &Preferences::default(), &[network()]);
        frames(&frame, 5);
        Self { frame: frame.upcast(), settings, requests }
    }

    fn row<T: IsA<gtk::Widget>>(&self, title: &str) -> T {
        let open = self.settings.open.borrow();
        let dialog = open.as_ref().unwrap().dialog.upcast_ref::<gtk::Widget>();
        let row = widgets(dialog).into_iter().find(|widget| {
            widget
                .downcast_ref::<adw::PreferencesRow>()
                .is_some_and(|row| row.title().replace('_', "") == title && row.is::<T>())
        });
        row.unwrap_or_else(|| panic!("no row {title}")).downcast().unwrap()
    }

    fn preferences(&self) -> Preferences {
        let requests = self.requests.take();
        let [Request::ChangePreferences { preferences }] = &requests[..] else {
            panic!("{requests:?}")
        };
        preferences.clone()
    }
}

fn widgets(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    let children = successors(widget.first_child(), WidgetExt::next_sibling);
    std::iter::once(widget.clone()).chain(children.flat_map(|child| widgets(&child))).collect()
}

fn network() -> Network {
    let channel = Chat { name: "#gtk".to_owned(), is_channel: true, ..Chat::default() };
    Network {
        name: "Libera.Chat".to_owned(),
        nick: "ada".to_owned(),
        account: None,
        state: State::Online,
        offline_until: None,
        saves_data: false,
        misses_login: false,
        host: "irc.example.org".to_owned(),
        chats: vec![channel],
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn each_change_goes_to_the_background_part_once() {
    let stage = Stage::new();
    assert_eq!(*stage.requests.borrow(), [], "nothing changes by itself");
    stage.row::<adw::SwitchRow>("Monospace font").set_active(true);
    let mut changed = stage.preferences();
    assert!(changed.messages.monospace);
    stage.row::<adw::ComboRow>("When the window closes").set_selected(1);
    changed.window.when_closed = Some(WhenClosed::StayConnected);
    assert_eq!(stage.preferences(), changed);
    // Another window, or the user in the settings file, changes something.
    changed.connections.start_at_login = false;
    changed.privacy.quit_text = Some("off to lunch".to_owned());
    stage.settings.show(&changed);
    assert!(!stage.row::<adw::SwitchRow>("Start when I log in").is_active());
    assert_eq!(stage.row::<adw::EntryRow>("Message when I leave a network").text(), "off to lunch");
    assert_eq!(*stage.requests.borrow(), [], "the window only follows");
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_search_finds_an_advanced_setting_and_opens_it() {
    let stage = Stage::new();
    let row = stage.row::<adw::ComboRow>("Copy of several messages");
    assert!(!row.is_mapped());
    let dialog = stage.settings.open.borrow().as_ref().unwrap().dialog.clone();
    let all = widgets(dialog.upcast_ref());
    // A row with a choice has a search of its own.
    let entry = all.iter().find_map(|widget| {
        let entry = widget.downcast_ref::<gtk::SearchEntry>()?;
        entry.ancestor(adw::ComboRow::static_type()).is_none().then_some(entry)
    });
    let button = all.iter().find_map(|widget| {
        let button = widget.downcast_ref::<gtk::ToggleButton>()?;
        (button.icon_name().as_deref() == Some("edit-find-symbolic")).then_some(button)
    });
    button.unwrap().set_active(true);
    entry.unwrap().set_text("copy");
    let is_result = |widget: &gtk::Widget| {
        widget.is_mapped()
            && widget
                .downcast_ref::<adw::ActionRow>()
                .is_some_and(|found| found.title() == row.title() && !found.is::<adw::ComboRow>())
    };
    // The search waits for a pause in the typing.
    let find = || widgets(dialog.upcast_ref()).into_iter().find(is_result);
    let result = (0..100).find_map(|_| {
        frames(&stage.frame, 3);
        std::thread::sleep(Duration::from_millis(20));
        find()
    });
    let titles = || {
        let rows = widgets(dialog.upcast_ref()).into_iter().filter(WidgetExt::is_mapped);
        rows.filter_map(|row| row.downcast::<adw::PreferencesRow>().ok())
            .map(|row| row.title().to_string())
            .collect::<Vec<_>>()
    };
    let result = result.unwrap_or_else(|| panic!("the search shows {:?}", titles()));
    let list = result.parent().and_downcast::<gtk::ListBox>().unwrap();
    list.emit_by_name::<()>("row-activated", &[&result]);
    frames(&stage.frame, 30);
    assert!(row.is_mapped(), "the user sees the setting");
    assert!(row.focus_child().is_some() || row.has_focus());
}

#[gtk::test]
#[ignore = "needs a display"]
fn a_removed_keyword_can_come_back() {
    let stage = Stage::new();
    let keyword = Keyword { text: "mesa".to_owned(), ..Keyword::default() };
    let mut preferences = Preferences::default();
    preferences.notifications.keywords = vec![keyword.clone()];
    stage.settings.show(&preferences);
    let row = stage.row::<adw::ActionRow>("mesa");
    assert_eq!(row.subtitle().unwrap(), "Everywhere");
    let remove = widgets(row.upcast_ref())
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk::Button>().ok());
    remove.unwrap().emit_clicked();
    assert_eq!(stage.preferences().notifications.keywords, []);
    frames(&stage.frame, 30);
    let dialog = stage.settings.open.borrow().as_ref().unwrap().dialog.clone();
    let undo = widgets(dialog.upcast_ref()).into_iter().find_map(|widget| {
        let button = widget.downcast::<gtk::Button>().ok()?;
        (button.label().as_deref() == Some("_Undo")).then_some(button)
    });
    undo.unwrap().emit_clicked();
    assert_eq!(stage.preferences().notifications.keywords, [keyword]);
}
