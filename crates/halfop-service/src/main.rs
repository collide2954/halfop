use std::io::{self, IsTerminal as _};
use std::process::ExitCode;

use halfop_service::run::{Paths, run};
use halfop_service::secrets::Secrets;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

fn main() -> ExitCode {
    start_log();
    let result = Paths::of_user().and_then(|paths| {
        tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(run(
            &paths,
            Secrets::Keyring,
            true,
        ))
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

/// Writes to the journal of the system, or to the terminal. No entry has the text of a message.
fn start_log() {
    let registry =
        tracing_subscriber::registry().with(tracing_subscriber::filter::LevelFilter::INFO);
    match tracing_journald::layer() {
        Ok(journal) if !io::stderr().is_terminal() => registry.with(journal).init(),
        _ => registry.with(tracing_subscriber::fmt::layer().with_writer(io::stderr)).init(),
    }
}
