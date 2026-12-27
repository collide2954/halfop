//! Shows the notifications through the desktop.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt as _;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use zbus::{Message, Variant, connection, proxy};

use crate::notifications::{Buttons, Change, Click, Notification, Subject};
use crate::run::Input;

/// The name of the desktop file and of the icon.
const APP: &str = "io.github.collide2954.Halfop";
/// The time that the desktop has to answer.
const ANSWER_TIME: Duration = Duration::from_secs(10);
/// The standard names of the click on the notification itself and of the sound.
const OPEN: &str = "default";
const SOUND: &str = "message-new-instant";
const MARK_AS_READ: &str = "mark-as-read";
const MUTE: &str = "mute";
const JOIN_ANYWAY: &str = "join-anyway";

#[proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Server {
    #[expect(clippy::too_many_arguments, reason = "the standard of the desktop has them")]
    fn notify(
        &self,
        app: &str,
        replaces: u32,
        icon: &str,
        title: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        timeout: i32,
    ) -> zbus::Result<u32>;
    fn close_notification(&self, id: u32) -> zbus::Result<()>;
}

/// A notification that the desktop has.
struct Shown {
    subject: Subject,
    /// It comes just before the click that it belongs to.
    token: Option<String>,
}

/// Shows and removes notifications, and reports the clicks on them. Without a desktop, it ends.
pub async fn serve(changes: UnboundedReceiver<Change>, inputs: UnboundedSender<Input>) {
    if let Err(error) = follow(changes, &inputs).await {
        tracing::warn!(%error, "notifications are not possible");
    }
}

/// Shows one notification, and waits until the user clicks on it. Without a click, there is no result.
pub async fn ask(notification: &Notification) -> zbus::Result<Option<Click>> {
    let session = connection::Builder::session().method_timeout(ANSWER_TIME).build().await?;
    let server = ServerProxy::new(&session).await?;
    let mut signals = server.inner().receive_all_signals().await?;
    let mut owners = server.inner().receive_owner_changed().await?;
    let id = show(&server, 0, notification).await?;
    let mut shown = HashMap::from([(id, Shown { subject: Subject::network(""), token: None })]);
    while !shown.is_empty() {
        tokio::select! {
            Some(signal) = signals.next() => {
                if let Some((_, click)) = read(&mut shown, &signal) {
                    return Ok(Some(click));
                }
            }
            Some(None) = owners.next() => shown.clear(),
        }
    }
    Ok(None)
}

async fn follow(
    mut changes: UnboundedReceiver<Change>,
    inputs: &UnboundedSender<Input>,
) -> zbus::Result<()> {
    // GNOME removes the notifications when this connection ends.
    let session = connection::Builder::session().method_timeout(ANSWER_TIME).build().await?;
    let server = ServerProxy::new(&session).await?;
    // One stream for all signals keeps their order.
    let mut signals = server.inner().receive_all_signals().await?;
    let mut owners = server.inner().receive_owner_changed().await?;
    let mut shown: HashMap<u32, Shown> = HashMap::new();
    let mut works = true;
    loop {
        tokio::select! {
            change = changes.recv() => {
                let Some(change) = change else { return Ok(()) };
                let result = apply(&server, &mut shown, change).await;
                if let Err(error) = &result && works {
                    tracing::warn!(%error, "a notification cannot be shown");
                }
                works = result.is_ok();
            }
            Some(signal) = signals.next() => {
                if let Some((subject, click)) = read(&mut shown, &signal)
                    && inputs.send(Input::Clicked(subject, click)).is_err()
                {
                    return Ok(());
                }
            }
            // The next server starts its numbers again.
            Some(None) = owners.next() => shown.clear(),
        }
    }
}

async fn apply(
    server: &ServerProxy<'_>,
    shown: &mut HashMap<u32, Shown>,
    change: Change,
) -> zbus::Result<()> {
    let id_of = |subject: &Subject| {
        shown.iter().find(|(_, shown)| shown.subject == *subject).map(|(id, _)| *id)
    };
    match change {
        Change::Show(subject, notification) => {
            let old = id_of(&subject).unwrap_or_default();
            let id = show(server, old, &notification).await?;
            shown.remove(&old);
            shown.insert(id, Shown { subject, token: None });
        }
        Change::Remove(subject) => {
            if let Some(id) = id_of(&subject) {
                shown.remove(&id);
                // A click has already closed it on most desktops, which is an error on some of them.
                let _ = server.close_notification(id).await;
            }
        }
    }
    Ok(())
}

async fn show(
    server: &ServerProxy<'_>,
    replaces: u32,
    notification: &Notification,
) -> zbus::Result<u32> {
    let mut actions = vec![OPEN, "Open"];
    match notification.buttons {
        Buttons::None => {}
        Buttons::Chat => {
            actions.extend([MARK_AS_READ, "Mark as Read", MUTE, "Mute for an hour"]);
        }
        Buttons::Login => actions.extend([JOIN_ANYWAY, "Join Anyway"]),
    }
    let mut hints = HashMap::from([("desktop-entry", Variant::from(APP))]);
    if notification.has_sound {
        hints.insert("sound-name", Variant::from(SOUND));
    } else {
        hints.insert("suppress-sound", Variant::from(true));
    }
    let body = escape(&notification.body);
    // The desktop decides how long it shows the notification.
    server.notify("Halfop", replaces, APP, &notification.title, &body, &actions, hints, -1).await
}

/// Reads a signal, and returns what the user clicked.
fn read(shown: &mut HashMap<u32, Shown>, signal: &Message) -> Option<(Subject, Click)> {
    let header = signal.header();
    let body = signal.body();
    match header.member()?.as_str() {
        "ActivationToken" => {
            let (id, token): (u32, String) = body.deserialize().ok()?;
            shown.get_mut(&id)?.token = Some(token);
            None
        }
        "ActionInvoked" => {
            let (id, action): (u32, String) = body.deserialize().ok()?;
            let shown = shown.get_mut(&id)?;
            let click = match action.as_str() {
                OPEN => Click::Open { token: shown.token.take() },
                MARK_AS_READ => Click::MarkAsRead,
                MUTE => Click::Mute,
                JOIN_ANYWAY => Click::JoinAnyway,
                _ => return None,
            };
            Some((shown.subject.clone(), click))
        }
        "NotificationClosed" => {
            let (id, _reason): (u32, u32) = body.deserialize().ok()?;
            shown.remove(&id);
            None
        }
        _ => None,
    }
}

/// The desktop reads the body as markup, but not the title.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_cannot_have_markup() {
        assert_eq!(escape("<b>a</b> &lt; b"), "&lt;b&gt;a&lt;/b&gt; &amp;lt; b");
    }
}
