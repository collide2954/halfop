//! A real panic in the real window.

use std::fs;
use std::os::unix::process::ExitStatusExt as _;
use std::process::{Command, Stdio};

const SIGABRT: i32 = 6;

#[test]
#[ignore = "needs a display"]
fn a_panic_leaves_a_report_without_private_data() {
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    // Without the background part beside it, the window starts nothing.
    fs::create_dir(folder.path().join("bin")).unwrap();
    let program = folder.path().join("bin/halfop");
    fs::hard_link(env!("CARGO_BIN_EXE_halfop"), &program).unwrap();
    let private = "hunter2 from Ada to #fedora";
    let mut command = Command::new(program);
    for name in ["XDG_RUNTIME_DIR", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME"] {
        command.env(name, folder.path());
    }
    let output = command
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere")
        .env("HALFOP_PANIC", private)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(output.status.signal(), Some(SIGABRT), "{output:?}");
    let reports = fs::read_dir(folder.path().join("halfop/crashes")).unwrap();
    let reports: Vec<_> = reports.map(|file| file.unwrap().path()).collect();
    assert_eq!(reports.len(), 1);
    let report = fs::read_to_string(&reports[0]).unwrap();
    let journal = String::from_utf8_lossy(&output.stderr);
    for expected in ["The window crashed on ", "\nGTK 4.", ", libadwaita 1.", "  halfop::main\n"] {
        assert!(report.contains(expected), "{expected}: {report}");
    }
    assert!(report.contains("panic_for_test\n") && journal.contains(&report), "{report}");
    for word in ["hunter2", "Ada", "#fedora"] {
        assert!(!report.contains(word) && !journal.contains(word), "{word}: {journal}");
    }
}
