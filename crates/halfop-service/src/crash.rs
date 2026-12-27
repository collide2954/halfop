//! The end of the background part after several crashes.
//!
//! systemd starts it again after a crash. After the last one, it starts `halfop-crashed.service` instead, and that unit
//! runs the program only for this.

use crate::desktop;
use crate::notification_server;
use crate::notifications::{Buttons, Click, Notification, Subject};
use crate::program::{Program, installed_window};

/// Tells the user that the background part stays off. A click starts it again with the window.
pub async fn report() -> zbus::Result<()> {
    let notification = Notification {
        title: "Halfop stopped".to_owned(),
        body: "It crashed five times in ten minutes and receives no more messages. Open it to start it again."
            .to_owned(),
        buttons: Buttons::None,
        has_sound: false,
    };
    if let Some(Click::Open { token }) = notification_server::ask(&notification).await? {
        // A window that is still open starts the background part after this. A new one does both by itself.
        if let Err(error) = desktop::forget_crashes().await {
            tracing::warn!(%error, "systemd may refuse the next start");
        }
        let window = Program::running().map_or_else(installed_window, |program| program.window());
        // The window comes to the front with the chat that it has.
        desktop::open_window(window, Subject::network(""), None, token).await;
    }
    Ok(())
}
