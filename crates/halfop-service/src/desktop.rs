//! What the background part learns from the system and asks of it.

use futures_util::StreamExt as _;
use tokio::sync::mpsc::UnboundedSender;
use zbus::{Connection, proxy};

use crate::run::Input;

const UNIT: &str = "halfop.service";
/// The state of `NetworkManager` with a connection to the internet.
const CONNECTED: u32 = 70;

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Login {
    #[zbus(signal)]
    fn prepare_for_sleep(&self, starts: bool) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.freedesktop.NetworkManager",
    default_service = "org.freedesktop.NetworkManager",
    default_path = "/org/freedesktop/NetworkManager"
)]
trait NetworkManager {
    #[zbus(signal)]
    fn state_changed(&self, state: u32) -> zbus::Result<()>;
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
}

/// Reports each time when the computer wakes up or its network returns.
pub async fn watch(inputs: UnboundedSender<Input>) {
    if let Err(error) = follow(&inputs).await {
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
    loop {
        let is_awake = tokio::select! {
            Some(sleep) = sleeps.next() => !sleep.args()?.starts,
            Some(state) = states.next() => state.args()?.state == CONNECTED,
            else => return Ok(()),
        };
        if is_awake && inputs.send(Input::Wake).is_err() {
            return Ok(());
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
