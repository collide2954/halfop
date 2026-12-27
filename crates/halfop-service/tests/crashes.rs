//! The program after a crash, with a played desktop and a played systemd on a bus of their own.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]
#![expect(
    clippy::unused_self,
    clippy::used_underscore_binding,
    reason = "zbus gives the interfaces this shape"
)]

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use halfop_crash::Reports;
use halfop_link::{Request, VERSION};
use rustix::process::{Pid, Signal, kill_process};
use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{sleep, timeout};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, connection, interface};

const LIMIT: Duration = Duration::from_secs(20);
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const UNIT_PATH: &str = "/org/freedesktop/systemd1/unit/halfop_2eservice";
const DESKTOP_PATH: &str = "/org/freedesktop/Notifications";
const NUMBER: u32 = 7;
const SIGABRT: i32 = 6;

/// What a program asked of the desktop or of systemd.
#[derive(Debug, PartialEq, Eq)]
enum Call {
    Notify { title: String, body: String, actions: Vec<String> },
    Restarts,
    Reset(String),
    Stop(String),
    Release(String),
}

struct Desktop(UnboundedSender<Call>);

#[interface(name = "org.freedesktop.Notifications")]
impl Desktop {
    #[expect(clippy::too_many_arguments, reason = "the standard of the desktop has them")]
    fn notify(
        &self,
        _app: &str,
        _replaces: u32,
        _icon: &str,
        title: String,
        body: String,
        actions: Vec<String>,
        _hints: std::collections::HashMap<String, OwnedVariant>,
        _timeout: i32,
    ) -> u32 {
        self.0.send(Call::Notify { title, body, actions }).unwrap();
        NUMBER
    }

    #[zbus(signal)]
    async fn activation_token(to: &SignalEmitter<'_>, id: u32, token: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn action_invoked(to: &SignalEmitter<'_>, id: u32, action: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn notification_closed(to: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;
}

/// With `true`, it knows the unit.
struct Systemd(UnboundedSender<Call>, bool);

#[interface(name = "org.freedesktop.systemd1.Manager")]
impl Systemd {
    fn get_unit(&self, name: &str) -> OwnedObjectPath {
        assert_eq!(name, "halfop.service");
        OwnedObjectPath::try_from(UNIT_PATH).unwrap()
    }

    fn reset_failed_unit(&self, name: String) -> zbus::fdo::Result<()> {
        self.0.send(Call::Reset(name)).unwrap();
        // systemd forgets a unit that has not failed.
        if self.1 { Ok(()) } else { Err(zbus::fdo::Error::Failed("Unit not loaded".to_owned())) }
    }

    fn stop_unit(&self, name: String, mode: &str) -> OwnedObjectPath {
        assert_eq!(mode, "replace");
        self.0.send(Call::Stop(name)).unwrap();
        OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/1").unwrap()
    }

    fn start_transient_unit(
        &self,
        name: String,
        _mode: &str,
        _properties: Vec<(String, OwnedVariant)>,
        _others: Vec<(String, Vec<(String, OwnedVariant)>)>,
    ) -> OwnedObjectPath {
        self.0.send(Call::Release(name)).unwrap();
        OwnedObjectPath::try_from("/org/freedesktop/systemd1/job/2").unwrap()
    }
}

struct Unit(UnboundedSender<Call>, u32);

#[interface(name = "org.freedesktop.systemd1.Service")]
impl Unit {
    #[zbus(property, name = "NRestarts")]
    fn restarts(&self) -> u32 {
        self.0.send(Call::Restarts).unwrap();
        self.1
    }
}

/// A process that ends with the test.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Stage {
    folder: TempDir,
    address: String,
    session: Connection,
    calls: UnboundedReceiver<Call>,
    _bus: Running,
}

impl Stage {
    /// systemd has started the background part again this many times.
    async fn new(restarts: u32) -> Self {
        Self::with(restarts, true).await
    }

    async fn with(restarts: u32, knows_unit: bool) -> Self {
        // The program can only have a second name in its own file system.
        let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let settings = r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
            <policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#;
        fs::write(folder.path().join("bus.conf"), settings).unwrap();
        let mut bus = Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(folder.path().join("bus.conf"))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
        let address = address.trim().to_owned();
        let (sender, calls) = unbounded_channel();
        let session = connection::Builder::address(address.as_str())
            .name("org.freedesktop.Notifications")
            .name("org.freedesktop.systemd1")
            .serve_at(DESKTOP_PATH, Desktop(sender.clone()))
            .serve_at(SYSTEMD_PATH, Systemd(sender.clone(), knows_unit))
            .serve_at(UNIT_PATH, Unit(sender, restarts))
            .build()
            .await
            .unwrap();
        // Links, because a program cannot start while somebody writes it. Another test that starts a program at the same
        // moment would keep a new file open for a while.
        let part = |name: &str| folder.path().join(name);
        fs::hard_link(env!("CARGO_BIN_EXE_halfop-service"), part("halfop-service")).unwrap();
        let window = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/window.sh");
        symlink(window, part("halfop")).unwrap();
        Self { folder, address, session, calls, _bus: Running(bus) }
    }

    fn start(&self, arguments: &str) -> Running {
        Running(self.command(arguments).spawn().unwrap())
    }

    /// Runs the program as systemd does.
    fn command(&self, arguments: &str) -> Command {
        let folder = self.folder.path();
        let part = |name: &str| folder.join(name);
        fs::create_dir_all(part("run")).unwrap();
        let mut command = Command::new("sh");
        command.arg("-c").arg(format!("SYSTEMD_EXEC_PID=$$ exec ./halfop-service {arguments}"));
        command.current_dir(folder).env_clear();
        command.env("PATH", std::env::var_os("PATH").unwrap());
        command.env("DBUS_SESSION_BUS_ADDRESS", &self.address);
        command.env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nowhere").env("HOME", folder);
        for (name, value) in [
            ("XDG_RUNTIME_DIR", "run"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_STATE_HOME", "state"),
        ] {
            command.env(name, part(value));
        }
        command.stdin(Stdio::null());
        command
    }

    /// Starts a program that greets the background part as the window does, and ends it.
    fn open_window_and_end_it(&self, signal: Signal) {
        let mut window = Command::new(std::env::current_exe().unwrap());
        window.args(["--exact", "a_played_window", "--ignored", "--nocapture"]);
        window.env("HALFOP_TEST_SOCKET", self.folder.path().join("run/halfop/socket"));
        let mut window = Running(window.stdout(Stdio::piped()).spawn().unwrap());
        let output = BufReader::new(window.0.stdout.take().unwrap());
        assert!(output.lines().any(|line| line.unwrap().contains(r#""version""#)), "no greeting");
        kill_process(Pid::from_child(&window.0), signal).unwrap();
        assert_eq!(window.0.wait().unwrap().signal(), Some(signal.as_raw()));
    }

    /// The next notification, or nothing after a pause that is long enough for it.
    async fn news(&mut self) -> Option<(String, String)> {
        let news = async {
            loop {
                if let Call::Notify { title, body, .. } = self.calls.recv().await.unwrap() {
                    return (title, body);
                }
            }
        };
        timeout(Duration::from_secs(2), news).await.ok()
    }

    async fn call(&mut self) -> Call {
        timeout(LIMIT, self.calls.recv()).await.unwrap().unwrap()
    }

    /// Waits for the notification, and checks that nothing else happens before a click.
    async fn notification(&mut self) {
        let Call::Notify { title, body, actions } = self.call().await else {
            panic!("the notification comes first")
        };
        assert_eq!(title, "Halfop stopped");
        assert!(body.contains("five times in ten minutes"), "{body}");
        assert_eq!(actions, ["default", "Open"]);
        sleep(Duration::from_millis(200)).await;
        assert!(self.calls.is_empty());
    }

    async fn end_of(program: &mut Running) {
        let end = async {
            while program.0.try_wait().unwrap().is_none() {
                sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(LIMIT, end).await.unwrap();
        assert!(program.0.wait().unwrap().success());
    }

    fn opened(&self) -> Option<String> {
        fs::read_to_string(self.folder.path().join("opened")).ok()
    }

    async fn desktop(&self) -> SignalEmitter<'static> {
        let server = self.session.object_server();
        let desktop = server.interface::<_, Desktop>(DESKTOP_PATH).await.unwrap();
        desktop.signal_emitter().to_owned()
    }
}

#[tokio::test]
async fn a_click_on_the_notification_starts_it_again_with_the_window() {
    let mut stage = Stage::new(0).await;
    let mut program = stage.start("--crashed");
    stage.notification().await;
    let desktop = stage.desktop().await;
    Desktop::activation_token(&desktop, NUMBER, "token-1").await.unwrap();
    Desktop::action_invoked(&desktop, NUMBER, "default").await.unwrap();
    // Without this, systemd refuses the start that the window asks for.
    assert_eq!(stage.call().await, Call::Reset("halfop.service".to_owned()));
    // The window lives longer than the program that opened it.
    assert!(
        matches!(stage.call().await, Call::Release(name) if name.starts_with("app-io.github.collide2954.Halfop-"))
    );
    Stage::end_of(&mut program).await;
    assert_eq!(stage.opened().as_deref(), Some("|token-1\n"));
}

#[tokio::test]
async fn a_click_opens_the_window_also_when_systemd_has_forgotten_the_crashes() {
    let mut stage = Stage::with(0, false).await;
    let mut program = stage.start("--crashed");
    stage.notification().await;
    Desktop::action_invoked(&stage.desktop().await, NUMBER, "default").await.unwrap();
    Stage::end_of(&mut program).await;
    assert_eq!(stage.opened().as_deref(), Some("|\n"));
}

#[tokio::test]
async fn a_removed_notification_changes_nothing() {
    let mut stage = Stage::new(0).await;
    let mut program = stage.start("--crashed");
    stage.notification().await;
    Desktop::notification_closed(&stage.desktop().await, NUMBER, 2).await.unwrap();
    Stage::end_of(&mut program).await;
    assert!(stage.calls.is_empty(), "it stays off");
    assert_eq!(stage.opened(), None);
}

#[tokio::test]
async fn a_panic_leaves_a_report_without_private_data() {
    let stage = Stage::new(0).await;
    let private = "hunter2 from Ada to #fedora";
    let output = stage.command("").env("HALFOP_PANIC", private).stderr(Stdio::piped()).output();
    let output = output.unwrap();
    assert_eq!(output.status.signal(), Some(SIGABRT), "{output:?}");
    let reports = Reports::in_folder(stage.folder.path().join("state/halfop/crashes")).read();
    let [report] = &reports[..] else { panic!("{reports:?}") };
    let journal = String::from_utf8_lossy(&output.stderr);
    assert!(report.starts_with("The background part crashed on "), "{report}");
    assert!(report.contains("panic_for_test\n") && journal.contains(report), "{report}");
    for word in ["hunter2", "Ada", "#fedora"] {
        assert!(!report.contains(word) && !journal.contains(word), "{word}: {journal}");
    }
}

/// The program for [`Stage::open_window_and_end_it`].
#[test]
#[ignore = "another test starts it"]
fn a_played_window() {
    let Some(path) = std::env::var_os("HALFOP_TEST_SOCKET") else { return };
    let mut socket = loop {
        match UnixStream::connect(&path) {
            Ok(socket) => break socket,
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let hello = halfop_link::encode(&Request::Hello { version: VERSION }).unwrap();
    socket.write_all(hello.as_bytes()).unwrap();
    for line in BufReader::new(socket).lines() {
        println!("{}", line.unwrap());
    }
}

#[tokio::test]
async fn only_a_crash_of_the_window_notifies_and_leaves_a_report() {
    let mut stage = Stage::new(0).await;
    let _background = stage.start("");
    let reports = Reports::in_folder(stage.folder.path().join("state/halfop/crashes"));
    for signal in [Signal::TERM, Signal::KILL, Signal::HUP] {
        stage.open_window_and_end_it(signal);
        assert_eq!(stage.news().await, None, "{signal:?} is no mistake of the window");
    }
    assert_eq!(reports.read(), [""; 0]);

    stage.open_window_and_end_it(Signal::ABORT);
    let (title, body) = stage.news().await.unwrap();
    assert_eq!(title, "The Halfop window crashed");
    assert_eq!(body, "Open it to continue where you were.");
    let reports = reports.read();
    let [report] = &reports[..] else { panic!("{reports:?}") };
    assert!(report.starts_with("The window crashed on "), "{report}");
    assert!(report.ends_with("Reason: the signal SIGABRT\n"), "{report}");

    let desktop = stage.desktop().await;
    Desktop::activation_token(&desktop, NUMBER, "token-1").await.unwrap();
    Desktop::action_invoked(&desktop, NUMBER, "default").await.unwrap();
    let opened = async {
        while stage.opened().is_none() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    timeout(LIMIT, opened).await.unwrap();
    assert_eq!(stage.opened().as_deref(), Some("|token-1\n"), "without a chat of its own");
}

#[tokio::test]
async fn a_start_by_the_user_does_not_count_as_a_crash() {
    let mut stage = Stage::new(0).await;
    let _program = stage.start("");
    assert_eq!(stage.call().await, Call::Restarts);
    assert_eq!(stage.call().await, Call::Reset("halfop.service".to_owned()));
    assert_eq!(stage.call().await, Call::Stop("halfop-crashed.service".to_owned()));
}

#[tokio::test]
async fn a_start_after_a_crash_counts() {
    let mut stage = Stage::new(2).await;
    let _program = stage.start("");
    assert_eq!(stage.call().await, Call::Restarts);
    assert!(Path::new(&stage.folder.path().join("run")).exists());
    sleep(Duration::from_millis(500)).await;
    assert!(stage.calls.is_empty(), "systemd keeps its count");
}
