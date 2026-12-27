//! A desktop and a systemd that the test plays, on a bus of their own, and the real background part on it.

#![expect(
    clippy::unused_self,
    clippy::used_underscore_binding,
    reason = "zbus gives the interfaces this shape"
)]

use std::fs;
use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::symlink;
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process};
use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{sleep, timeout};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, connection, interface};

/// Longer than anything should take.
pub const LIMIT: Duration = Duration::from_secs(20);
const SYSTEMD_PATH: &str = "/org/freedesktop/systemd1";
const UNIT_PATH: &str = "/org/freedesktop/systemd1/unit/halfop_2eservice";
const DESKTOP_PATH: &str = "/org/freedesktop/Notifications";
/// The number of each new notification.
pub const NUMBER: u32 = 7;

/// What a program asked of the desktop or of systemd.
#[derive(Debug, PartialEq, Eq)]
pub enum Call {
    Notify { replaces: u32, title: String, body: String, actions: Vec<String> },
    Close(u32),
    Restarts,
    Enable(String),
    Disable(String),
    Reset(String),
    Stop(String),
    Release(String),
}

pub struct Desktop(UnboundedSender<Call>);

#[interface(name = "org.freedesktop.Notifications")]
impl Desktop {
    #[expect(clippy::too_many_arguments, reason = "the standard of the desktop has them")]
    fn notify(
        &self,
        _app: &str,
        replaces: u32,
        _icon: &str,
        title: String,
        body: String,
        actions: Vec<String>,
        _hints: std::collections::HashMap<String, OwnedVariant>,
        _timeout: i32,
    ) -> u32 {
        self.0.send(Call::Notify { replaces, title, body, actions }).unwrap();
        NUMBER
    }

    fn close_notification(&self, id: u32) {
        self.0.send(Call::Close(id)).unwrap();
    }

    #[zbus(signal)]
    pub async fn activation_token(to: &SignalEmitter<'_>, id: u32, token: &str)
    -> zbus::Result<()>;
    #[zbus(signal)]
    pub async fn action_invoked(to: &SignalEmitter<'_>, id: u32, action: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    pub async fn notification_closed(
        to: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;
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

    fn enable_unit_files(
        &self,
        files: Vec<String>,
        runtime: bool,
        force: bool,
    ) -> (bool, Vec<(String, String, String)>) {
        assert!(!runtime && !force);
        self.0.send(Call::Enable(files.concat())).unwrap();
        (true, Vec::new())
    }

    fn disable_unit_files(
        &self,
        files: Vec<String>,
        runtime: bool,
    ) -> Vec<(String, String, String)> {
        assert!(!runtime);
        self.0.send(Call::Disable(files.concat())).unwrap();
        Vec::new()
    }

    fn reload(&self) {}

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
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Stage {
    pub folder: TempDir,
    address: String,
    pub session: Connection,
    pub calls: UnboundedReceiver<Call>,
    _bus: Running,
}

impl Stage {
    /// systemd has started the background part again this many times.
    pub async fn new(restarts: u32) -> Self {
        Self::with(restarts, true).await
    }

    pub async fn with(restarts: u32, knows_unit: bool) -> Self {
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

    pub fn start(&self, arguments: &str) -> Running {
        Running(self.command(arguments).spawn().unwrap())
    }

    /// Runs the program as systemd does.
    pub fn command(&self, arguments: &str) -> Command {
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
        // The measurement of the tested lines needs this in each program.
        let profile = std::env::var_os("LLVM_PROFILE_FILE");
        command.envs(profile.map(|file| ("LLVM_PROFILE_FILE", file)));
        command.stdin(Stdio::null());
        command
    }

    /// Starts a program that greets the background part as the window does, and ends it.
    pub fn open_window_and_end_it(&self, signal: Signal) {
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
    pub async fn news(&mut self) -> Option<(String, String)> {
        let news = async {
            loop {
                if let Call::Notify { title, body, .. } = self.calls.recv().await.unwrap() {
                    return (title, body);
                }
            }
        };
        timeout(Duration::from_secs(2), news).await.ok()
    }

    pub async fn call(&mut self) -> Call {
        timeout(LIMIT, self.calls.recv()).await.unwrap().unwrap()
    }

    /// Waits for the notification, and checks that nothing else happens before a click.
    pub async fn notification(&mut self) {
        let Call::Notify { title, body, actions, .. } = self.call().await else {
            panic!("the notification comes first")
        };
        assert_eq!(title, "Halfop stopped");
        assert!(body.contains("five times in ten minutes"), "{body}");
        assert_eq!(actions, ["default", "Open"]);
        sleep(Duration::from_millis(200)).await;
        assert!(self.calls.is_empty());
    }

    pub async fn end_of(program: &mut Running) {
        let end = async {
            while program.0.try_wait().unwrap().is_none() {
                sleep(Duration::from_millis(10)).await;
            }
        };
        timeout(LIMIT, end).await.unwrap();
        assert!(program.0.wait().unwrap().success());
    }

    /// Waits until the window has started.
    pub async fn open_window(&self) -> String {
        let opened = async {
            loop {
                match self.opened() {
                    // The script writes the line after it made the file.
                    Some(text) if !text.is_empty() => return text,
                    _ => sleep(Duration::from_millis(10)).await,
                }
            }
        };
        timeout(LIMIT, opened).await.unwrap()
    }

    pub fn opened(&self) -> Option<String> {
        fs::read_to_string(self.folder.path().join("opened")).ok()
    }

    pub async fn desktop(&self) -> SignalEmitter<'static> {
        let server = self.session.object_server();
        let desktop = server.interface::<_, Desktop>(DESKTOP_PATH).await.unwrap();
        desktop.signal_emitter().to_owned()
    }
}
