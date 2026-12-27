use std::io::{self, IsTerminal as _};
use std::process::ExitCode;

use halfop_crash::Part;
use halfop_service::run::{Paths, run};
use halfop_service::secrets::Secrets;
use halfop_service::{crash, desktop};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

fn main() -> ExitCode {
    halfop_crash::watch(Part::Background, String::new());
    start_log();
    // `halfop-crashed.service` starts the program with this argument.
    let is_report = std::env::args_os().nth(1).is_some_and(|argument| argument == "--crashed");
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let result = runtime.and_then(|runtime| {
        if is_report { runtime.block_on(report()) } else { runtime.block_on(keep_connected()) }
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        // Two windows can start the background part at the same moment.
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(%error, "Halfop cannot run in the background");
            ExitCode::FAILURE
        }
    }
}

async fn keep_connected() -> io::Result<()> {
    #[cfg(debug_assertions)]
    tokio::spawn(async { halfop_crash::panic_for_test() });
    tokio::spawn(async {
        if let Err(error) = desktop::start_counting_crashes().await {
            tracing::warn!(%error, "systemd counts this start as a crash");
        }
    });
    run(&Paths::of_user()?, Secrets::Keyring, true).await
}

async fn report() -> io::Result<()> {
    tracing::error!("Halfop crashed several times and stays off");
    crash::report().await.map_err(io::Error::other)
}

/// Writes to the journal of the system, or to the terminal. No entry has the text of a message.
fn start_log() {
    let registry =
        tracing_subscriber::registry().with(tracing_subscriber::filter::LevelFilter::INFO);
    match tracing_journald::layer() {
        Ok(journal) if !io::stderr().is_terminal() => registry.with(journal).init(),
        _ => registry.with(tracing_subscriber::fmt::layer().with_writer(io::stderr)).init(),
    }
}
