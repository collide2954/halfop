//! Tests of the whole window, which play the background part.

use std::path::PathBuf;

use halfop_link::{Chat, Member, Network};
use tempfile::TempDir;

use super::*;
use crate::screen::{self, frames};

const LIMIT: Duration = Duration::from_secs(30);

struct Stage {
    window: Rc<Window>,
    folder: TempDir,
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.window.frame.destroy();
    }
}

fn chat(name: &str) -> Chat {
    Chat {
        name: name.to_owned(),
        is_channel: name.starts_with('#'),
        is_joined: true,
        topic: String::new(),
        unread: 0,
        mentions: 0,
        seen: 0,
    }
}

impl Stage {
    /// A window with two channels. The first one is open, and nobody is in it yet.
    fn new() -> Self {
        screen::start();
        let app = adw::Application::builder().flags(gio::ApplicationFlags::NON_UNIQUE).build();
        app.register(gio::Cancellable::NONE).unwrap();
        let (link, _) = Link::to_test();
        let folder = tempfile::tempdir().unwrap();
        let window = Window::with(&app, link, Memory::load(folder.path().join("window.json")));
        window.present();
        let stage = Self { window, folder };
        let network = Network {
            name: "Test".to_owned(),
            nick: "ada".to_owned(),
            account: None,
            state: State::Online,
            offline_until: None,
            chats: vec![chat(""), chat("#fedora"), chat("#gtk")],
        };
        stage.tell(Notice::Networks { networks: vec![network] });
        stage.resize(1000);
        stage
    }

    fn tell(&self, notice: Notice) {
        self.window.handle(Event::Notice(notice));
    }

    fn wait(&self, what: &str, is_done: impl Fn(&Window) -> bool) {
        let end = Instant::now() + LIMIT;
        while !is_done(&self.window) {
            assert!(
                Instant::now() < end,
                "{what}, the window is {} wide",
                self.window.frame.width()
            );
            frames(&self.window.frame, 1);
        }
    }

    fn resize(&self, width: i32) {
        self.window.frame.set_default_size(width, 680);
        // The display of the test has no shadows, so the frame needs a few pixels.
        self.wait("the size", |window| (width - 12..=width).contains(&window.frame.width()));
        frames(&self.window.frame, 5);
    }

    fn memory(&self) -> Memory {
        Memory::load(PathBuf::from(self.folder.path()).join("window.json"))
    }
}

#[gtk::test]
#[ignore = "needs a display"]
fn the_members_of_a_wide_window_are_as_the_user_left_them() {
    let stage = Stage::new();
    let member = |nick: &str| Member { nick: nick.to_owned(), sign: String::new(), is_away: false };
    let members = vec![member("ada"), member("ben")];
    stage.tell(Notice::Members { network: "Test".to_owned(), chat: "#fedora".to_owned(), members });
    let (side, people) = (&stage.window.side, &stage.window.header.people);
    for shows in [false, true, false] {
        people.set_active(shows);
        for narrow in [700, 500] {
            for opens in [false, true] {
                stage.resize(narrow);
                assert!(side.is_collapsed() && !side.shows_sidebar() && !people.is_active());
                people.set_active(opens);
                assert_eq!(side.shows_sidebar(), opens);
                stage.resize(1000);
                let case = format!("{narrow} wide, opened there: {opens}");
                assert!(!side.is_collapsed(), "{case}");
                assert_eq!((side.shows_sidebar(), people.is_active()), (shows, shows), "{case}");
                assert_eq!(stage.memory().shows_members, shows, "{case}");
            }
        }
        // The window can become wide again before the list has finished its movement.
        for wait in 0..12 {
            stage.window.frame.set_default_size(500, 680);
            frames(&stage.window.frame, wait);
            stage.resize(1000);
            let case = format!("wide again after {wait} frames");
            assert_eq!((side.shows_sidebar(), people.is_active()), (shows, shows), "{case}");
            assert_eq!(stage.memory().shows_members, shows, "{case}");
        }
    }
}
