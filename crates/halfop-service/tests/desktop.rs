//! The notifications and the start with the session, with a played desktop, a played systemd and a played server.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the test of the crashes uses the rest")]
mod stage;

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use halfop_link::{Notice, Preferences, Request, VERSION};
use stage::{Call, Desktop, NUMBER, Running, Stage};
use tokio::time::sleep;

/// The background part with one network, whose server the test plays.
struct Program {
    stage: Stage,
    listener: TcpListener,
    _running: Running,
}

impl Program {
    async fn start() -> Self {
        let stage = Stage::new(1).await;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = stage.folder.path().join("config/halfop");
        fs::create_dir_all(&config).unwrap();
        let settings = format!(
            "[[network]]\nname = \"Test\"\nhost = \"127.0.0.1\"\nport = {port}\ntls = false\nnick = \"ada\"\n\
             channels = [\"#rust\"]\n"
        );
        fs::write(config.join("settings.toml"), settings).unwrap();
        let running = stage.start("");
        let mut program = Self { stage, listener, _running: running };
        assert_eq!(program.stage.call().await, Call::Restarts);
        program
    }

    /// Lets the user into the channel.
    fn accept(&self) -> TcpStream {
        let (mut server, _) = self.listener.accept().unwrap();
        server.set_read_timeout(Some(stage::LIMIT)).unwrap();
        let mut lines = BufReader::new(server.try_clone().unwrap()).lines().map(Result::unwrap);
        assert!(lines.any(|line| line.starts_with("USER ")));
        server.write_all(b":irc.test 001 ada :Welcome\r\n:irc.test 422 ada :No\r\n").unwrap();
        assert!(lines.any(|line| line == "JOIN #rust"));
        server.write_all(b":ada!a@test JOIN #rust\r\n").unwrap();
        server
    }

    /// The next notification must have this text. Returns the one that it replaces.
    async fn notified(&mut self, text: &str) -> u32 {
        match self.stage.call().await {
            Call::Notify { replaces, title, body, actions } => {
                assert!(title.contains("ben") && title.contains("#rust"), "{title}");
                assert_eq!(body, text);
                let names: Vec<_> = actions.iter().step_by(2).map(String::as_str).collect();
                assert_eq!(names, ["default", "mark-as-read", "mute"]);
                replaces
            }
            call => panic!("{call:?}"),
        }
    }

    async fn click(&self, action: &str) {
        Desktop::action_invoked(&self.stage.desktop().await, NUMBER, action).await.unwrap();
    }

    /// Connects as the window does.
    async fn window(&self) -> UnixStream {
        let path = self.stage.folder.path().join("run/halfop/socket");
        loop {
            if let Ok(mut window) = UnixStream::connect(&path) {
                send(&mut window, &Request::Hello { version: VERSION });
                return window;
            }
            sleep(Duration::from_millis(10)).await;
        }
    }
}

fn send(window: &mut UnixStream, request: &Request) {
    window.write_all(halfop_link::encode(request).unwrap().as_bytes()).unwrap();
}

fn mention(server: &mut TcpStream, text: &str) {
    server.write_all(format!(":ben!b@test PRIVMSG #rust :{text}\r\n").as_bytes()).unwrap();
}

#[tokio::test]
async fn a_chat_has_one_notification_and_its_buttons_work() {
    let mut program = Program::start().await;
    let mut server = program.accept();
    mention(&mut server, "ada: is <b> bold & new?");
    assert_eq!(program.notified("ada: is &lt;b&gt; bold &amp; new?").await, 0);
    mention(&mut server, "ada, are you there?");
    assert_eq!(program.notified("ada, are you there?").await, NUMBER, "it takes the same place");

    program.click("mark-as-read").await;
    assert_eq!(program.stage.call().await, Call::Close(NUMBER));
    mention(&mut server, "ada: one more");
    assert_eq!(program.notified("ada: one more").await, 0);
    // Nothing has such a button.
    program.click("explode").await;
    let desktop = program.stage.desktop().await;
    Desktop::activation_token(&desktop, NUMBER, "token-1").await.unwrap();
    program.click("default").await;
    // The window lives longer than the background part.
    assert!(matches!(program.stage.call().await, Call::Release(_)));
    let opened = program.stage.open_window().await;
    assert!(opened.starts_with("--open Test #rust ") && opened.ends_with("|token-1\n"), "{opened}");

    program.click("mute").await;
    assert_eq!(program.stage.call().await, Call::Close(NUMBER));
    mention(&mut server, "ada: a last one");
    sleep(Duration::from_millis(500)).await;
    assert!(program.stage.calls.is_empty(), "the chat is silent for an hour");
}

#[tokio::test]
async fn a_notification_that_is_gone_is_not_replaced() {
    let mut program = Program::start().await;
    let mut server = program.accept();
    mention(&mut server, "ada: one");
    assert_eq!(program.notified("ada: one").await, 0);
    Desktop::notification_closed(&program.stage.desktop().await, NUMBER, 2).await.unwrap();
    sleep(Duration::from_millis(300)).await;
    mention(&mut server, "ada: two");
    assert_eq!(program.notified("ada: two").await, 0, "the user closed the first one");

    // The desktop starts again, for example after a crash, and has none of the old ones.
    let name = "org.freedesktop.Notifications";
    program.stage.session.release_name(name).await.unwrap();
    program.stage.session.request_name(name).await.unwrap();
    sleep(Duration::from_millis(300)).await;
    mention(&mut server, "ada: three");
    assert_eq!(program.notified("ada: three").await, 0);
}

#[tokio::test]
async fn the_user_decides_whether_it_starts_with_the_session() {
    let mut program = Program::start().await;
    let mut window = program.window().await;
    let lines = BufReader::new(window.try_clone().unwrap()).lines();
    let mut notices = lines.map(|line| halfop_link::decode::<Notice>(&line.unwrap()).unwrap());
    let is_settings = |notice| match notice {
        Notice::Preferences { preferences } => Some(preferences),
        _ => None,
    };
    let mut preferences: Preferences = notices.find_map(is_settings).unwrap();
    assert!(preferences.connections.start_at_login);
    for is_on in [false, true] {
        preferences.connections.start_at_login = is_on;
        send(&mut window, &Request::ChangePreferences { preferences: preferences.clone() });
        let unit = "halfop.service".to_owned();
        let call = if is_on { Call::Enable(unit) } else { Call::Disable(unit) };
        assert_eq!(program.stage.call().await, call);
    }
}
