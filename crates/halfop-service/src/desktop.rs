//! The signals from the system, and the requests to it.

use std::path::PathBuf;
use std::process::Stdio;

use futures_util::StreamExt as _;
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;
use zbus::{Connection, OwnedFd, OwnedObjectPath, Variant, proxy};

use crate::notifications::Subject;
use crate::run::Input;

const UNIT: &str = "halfop.service";
/// systemd starts this unit when the background part crashed several times.
const CRASHED_UNIT: &str = "halfop-crashed.service";
/// With this token, the desktop lets a program come to the front.
const TOKEN: &str = "XDG_ACTIVATION_TOKEN";
/// The state of `NetworkManager` with a connection to the internet.
const CONNECTED: u32 = 70;

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login {
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd>;
    #[zbus(signal)]
    fn prepare_for_sleep(&self, starts: bool) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.login1.User",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1/user/self"
)]
trait User {
    /// The graphical session with its name.
    #[zbus(property)]
    fn display(&self) -> zbus::Result<(String, OwnedObjectPath)>;
}

#[proxy(interface = "org.freedesktop.login1.Session", default_service = "org.freedesktop.login1")]
trait Session {
    #[zbus(property)]
    fn locked_hint(&self) -> zbus::Result<bool>;
    /// Nobody has used the computer for as long as the desktop waits with the screen.
    #[zbus(property)]
    fn idle_hint(&self) -> zbus::Result<bool>;
}

#[proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait NetworkManager {
    #[zbus(name = "state")]
    fn state(&self) -> zbus::Result<u32>;
    #[zbus(signal)]
    fn state_changed(&self, state: u32) -> zbus::Result<()>;
    #[zbus(property)]
    fn metered(&self) -> zbus::Result<u32>;
}

#[proxy(
    interface = "org.freedesktop.systemd1.Manager",
    default_service = "org.freedesktop.systemd1",
    default_path = "/org/freedesktop/systemd1"
)]
trait Systemd {
    fn enable_unit_files(
        &self,
        files: &[&str],
        runtime: bool,
        force: bool,
    ) -> zbus::Result<(bool, Vec<(String, String, String)>)>;
    fn disable_unit_files(
        &self,
        files: &[&str],
        runtime: bool,
    ) -> zbus::Result<Vec<(String, String, String)>>;
    fn reload(&self) -> zbus::Result<()>;
    fn get_unit(&self, name: &str) -> zbus::Result<OwnedObjectPath>;
    fn reset_failed_unit(&self, name: &str) -> zbus::Result<()>;
    fn stop_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    fn start_transient_unit(
        &self,
        name: &str,
        mode: &str,
        properties: &[(&str, Variant<'_>)],
        others: &[(&str, &[(&str, Variant<'_>)])],
    ) -> zbus::Result<OwnedObjectPath>;
}

#[proxy(
    interface = "org.freedesktop.systemd1.Service",
    default_service = "org.freedesktop.systemd1"
)]
trait Service {
    /// How often systemd started the unit again by itself since the last start by somebody else.
    #[zbus(property, name = "NRestarts")]
    fn restarts(&self) -> zbus::Result<u32>;
}

/// The system waits a few seconds with its sleep until each of these is gone.
#[derive(Debug)]
pub struct SleepLock(#[expect(dead_code, reason = "the system sees that it is open")] OwnedFd);

impl SleepLock {
    async fn take(login: &LoginProxy<'_>) -> Option<Self> {
        let lock = login.inhibit("sleep", "Halfop", "Leaves the networks", "delay").await;
        lock.map(Self)
            .inspect_err(|error| tracing::warn!(%error, "the computer will not wait for a goodbye"))
            .ok()
    }
}

/// Whether the connection costs money for its data. Without a connection, `NetworkManager` does not know it.
const fn is_metered(value: u32) -> Option<bool> {
    match value {
        // The user or the other side says so, or `NetworkManager` takes the device for a phone.
        1 | 3 => Some(true),
        2 | 4 => Some(false),
        _ => None,
    }
}

/// Reports when the computer goes to sleep or wakes up, when its network goes away or returns, and whether that is
/// metered.
pub async fn watch(inputs: UnboundedSender<Input>) {
    if let Err(error) = follow(&inputs).await {
        let _ = inputs.send(Input::Metered(false));
        // Without these signals, a dead connection is found by its silence.
        tracing::warn!(%error, "the signals of the system cannot be read");
    }
}

async fn follow(inputs: &UnboundedSender<Input>) -> zbus::Result<()> {
    let system = Connection::system().await?;
    let login = LoginProxy::new(&system).await?;
    let network = NetworkManagerProxy::new(&system).await?;
    let mut sleeps = login.receive_prepare_for_sleep().await?;
    let mut states = network.receive_state_changed().await?;
    let mut lock = SleepLock::take(&login).await;
    // Without NetworkManager, the computer counts as online.
    if network.state().await.is_ok_and(|state| state != CONNECTED) {
        let _ = inputs.send(Input::Online(false));
    }
    let mut meters = network.receive_metered_changed().await;
    let mut was_metered = None;
    loop {
        // An older system without this property has no metered connections.
        let metered = is_metered(network.metered().await.unwrap_or(2)).or(was_metered);
        if metered != was_metered && inputs.send(Input::Metered(metered == Some(true))).is_err() {
            return Ok(());
        }
        was_metered = metered;
        let input = tokio::select! {
            Some(sleep) = sleeps.next() => {
                if sleep.args()?.starts {
                    Input::Sleep(lock.take())
                } else {
                    lock = SleepLock::take(&login).await;
                    Input::Wake
                }
            }
            Some(state) = states.next() => Input::Online(state.args()?.state == CONNECTED),
            Some(_) = meters.next() => continue,
            else => return Ok(()),
        };
        if inputs.send(input).is_err() {
            return Ok(());
        }
    }
}

/// Reports when the user leaves the computer or comes back.
pub async fn watch_user(inputs: UnboundedSender<Input>) {
    if let Err(error) = follow_user(&inputs).await {
        tracing::warn!(%error, "nobody tells whether the screen is locked");
    }
}

async fn follow_user(inputs: &UnboundedSender<Input>) -> zbus::Result<()> {
    let system = Connection::system().await?;
    let (_, path) = UserProxy::new(&system).await?.display().await?;
    let session = SessionProxy::builder(&system).path(path).build().await?;
    let mut locks = session.receive_locked_hint_changed().await;
    let mut idles = session.receive_idle_hint_changed().await;
    let mut was_present = true;
    loop {
        let is_present = !session.locked_hint().await? && !session.idle_hint().await?;
        if is_present != was_present && inputs.send(Input::Present(is_present)).is_err() {
            return Ok(());
        }
        was_present = is_present;
        tokio::select! {
            Some(_) = locks.next() => {}
            Some(_) = idles.next() => {}
            else => return Ok(()),
        }
    }
}

/// Starts the background part with each graphical session, or no longer.
pub async fn start_at_login(is_on: bool) -> zbus::Result<()> {
    let session = Connection::session().await?;
    let systemd = SystemdProxy::new(&session).await?;
    if is_on {
        systemd.enable_unit_files(&[UNIT], false, false).await?;
    } else {
        systemd.disable_unit_files(&[UNIT], false).await?;
    }
    systemd.reload().await
}

/// Takes the current start out of the count of systemd, unless it follows a crash. systemd counts each start, and would
/// take several starts by the user for crashes.
pub async fn start_counting_crashes() -> zbus::Result<()> {
    if !is_unit() {
        return Ok(());
    }
    let session = Connection::session().await?;
    let systemd = SystemdProxy::new(&session).await?;
    let unit = systemd.get_unit(UNIT).await?;
    let service = ServiceProxy::builder(&session).path(unit).build().await?;
    if service.restarts().await? == 0 {
        systemd.reset_failed_unit(UNIT).await?;
        // Its notification is no longer right. Without one, there is no such unit.
        let _ = systemd.stop_unit(CRASHED_UNIT, "replace").await;
    }
    Ok(())
}

/// Lets the background part start again. systemd refuses that for a while after several crashes.
pub async fn forget_crashes() -> zbus::Result<()> {
    let session = Connection::session().await?;
    SystemdProxy::new(&session).await?.reset_failed_unit(UNIT).await
}

/// Whether systemd started this program, and not a person.
fn is_unit() -> bool {
    let own = std::process::id().to_string();
    std::env::var("SYSTEMD_EXEC_PID").is_ok_and(|main| main == own)
}

/// Opens the window at a chat, and there at a line. A window that already runs takes the request over.
pub async fn open_window(
    program: PathBuf,
    subject: Subject,
    line: Option<i64>,
    token: Option<String>,
) {
    let mut command = Command::new(program);
    if !subject.network.is_empty() {
        command.arg("--open").args([&subject.network, &subject.chat]);
        command.args(line.map(|line| line.to_string()));
    }
    command.stdin(Stdio::null()).stdout(Stdio::null());
    match token {
        Some(token) => command.env(TOKEN, token),
        None => command.env_remove(TOKEN),
    };
    let mut window = match command.spawn() {
        Ok(window) => window,
        Err(error) => {
            tracing::warn!(%error, "the window cannot be opened");
            return;
        }
    };
    if let Some(process) = window.id()
        && let Err(error) = release(process).await
    {
        // This is normal if the program only passed the request on, because it has already ended.
        tracing::debug!(%error, "the window belongs to the unit of the background part");
    }
    let _ = window.wait().await;
}

/// Moves the window out of the unit of the background part. A restart of the unit would end it otherwise.
async fn release(process: u32) -> zbus::Result<()> {
    if is_unit() {
        let session = Connection::session().await?;
        let systemd = SystemdProxy::new(&session).await?;
        let name = format!("app-io.github.collide2954.Halfop-{process}.scope");
        let properties =
            [("PIDs", Variant::from(vec![process])), ("CollectMode", "inactive-or-failed".into())];
        systemd.start_transient_unit(&name, "fail", &properties, &[]).await?;
    }
    Ok(())
}
