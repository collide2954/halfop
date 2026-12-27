//! The program after a crash, with a played desktop and a played systemd on a bus of their own.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

#[expect(dead_code, reason = "the test of the desktop uses the rest")]
mod stage;

use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use halfop_crash::Reports;
use halfop_link::{Request, VERSION};
use rustix::process::Signal;
use stage::{Call, Desktop, NUMBER, Stage};
use tokio::time::sleep;

const SIGABRT: i32 = 6;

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
    assert_eq!(stage.open_window().await, "|token-1\n", "without a chat of its own");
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
