//! Real panics in a process of their own.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use halfop_crash::{Part, Reports};

const SIGABRT: i32 = 6;
const PRIVATE: &str = "ada wrote hunter2 in #fedora on irc.example.org";

/// The other tests start this as a program that crashes.
#[test]
#[ignore = "it ends the process"]
fn program() {
    let Ok(way) = std::env::var("HALFOP_TEST_CRASH") else { return };
    halfop_crash::watch(Part::Window, "GTK 1.2.3".to_owned());
    a_function_with_a_mistake(&way);
}

#[inline(never)]
fn a_function_with_a_mistake(way: &str) {
    match way {
        "fixed" => panic!("a text from the code"),
        "option" => drop(std::env::var_os("HALFOP_TEST_NOTHING").unwrap()),
        "text" => panic!("cannot show {PRIVATE:?}, {}", std::process::id()),
        "error" => drop(PRIVATE.parse::<u8>().map_err(|_| PRIVATE).unwrap()),
        "slice" => println!("{}", &PRIVATE[..way.len() * 100]),
        // Without a report, the rest of the program would go on with a part missing.
        "thread" => std::thread::spawn(|| panic!("in a thread")).join().unwrap(),
        _ => {}
    }
}

fn crash(way: &str, state: &Path) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "program", "--ignored", "--nocapture"])
        .env("HALFOP_TEST_CRASH", way)
        .env("XDG_STATE_HOME", state)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// The only report after a crash, and what the program wrote to the journal.
fn report(way: &str) -> (String, String) {
    let state = tempfile::tempdir().unwrap();
    let output = crash(way, state.path());
    assert_eq!(output.status.signal(), Some(SIGABRT), "{way}: {output:?}");
    let reports = Reports::in_folder(state.path().join("halfop/crashes")).read();
    assert_eq!(reports.len(), 1, "{way}");
    (reports[0].clone(), String::from_utf8(output.stderr).unwrap())
}

#[test]
fn a_report_says_where_the_mistake_is() {
    let (report, journal) = report("fixed");
    let lines: Vec<_> = report.lines().collect();
    assert!(lines[0].starts_with("The window crashed on 20"), "{report}");
    assert!(lines[0].ends_with(" UTC"), "{report}");
    let version = env!("CARGO_PKG_VERSION");
    assert!(lines[1].starts_with(&format!("Halfop {version} on ")), "{report}");
    assert_eq!(lines[2], "GTK 1.2.3");
    assert!(lines[3].starts_with("Place: crates/halfop-crash/tests/panic.rs:"), "{report}");
    assert_eq!(lines[4], "Reason: a text from the code");
    assert_eq!(lines[5], "Functions:");
    // The functions of the panic itself say nothing.
    assert!(lines[6].ends_with("a_function_with_a_mistake"), "{report}");
    assert!(lines[7].ends_with("panic::program"), "{report}");
    assert!(!report.contains("__rust_begin_short_backtrace"), "{report}");
    assert!(journal.contains(&report), "the journal of the system has it too: {journal}");
}

#[test]
fn a_fixed_text_of_the_library_is_in_the_report() {
    let (report, _) = report("option");
    assert!(report.contains("Reason: called `Option::unwrap()` on a `None` value\n"), "{report}");
    assert!(report.contains("a_function_with_a_mistake\n"), "{report}");
}

#[test]
fn a_text_with_data_stays_out_of_the_report_and_of_the_journal() {
    for way in ["text", "error", "slice"] {
        let (report, journal) = report(way);
        assert!(
            report.contains("Reason: not here, because it can have private data\n"),
            "{report}"
        );
        assert!(report.contains("a_function_with_a_mistake"), "{report}");
        for word in PRIVATE.split(' ').filter(|word| word.len() > 3) {
            assert!(!report.contains(word) && !journal.contains(word), "{way}: {word}: {journal}");
        }
    }
}

#[test]
fn a_panic_in_a_thread_ends_the_program_too() {
    let (report, _) = report("thread");
    assert!(report.contains("Reason: in a thread\n"), "{report}");
}

#[test]
fn only_the_user_reads_the_last_reports() {
    let state = tempfile::tempdir().unwrap();
    let folder = state.path().join("halfop/crashes");
    fs::create_dir_all(&folder).unwrap();
    for day in 1..=6 {
        fs::write(folder.join(format!("2026120{day}T000000Z-window-1.txt")), format!("{day}"))
            .unwrap();
    }
    crash("fixed", state.path());
    let reports = Reports::in_folder(folder.clone()).read();
    assert!(reports[0].starts_with("The window crashed"), "the newest comes first");
    assert_eq!(reports[1..], ["6", "5", "4", "3"]);
    let files: Vec<_> = fs::read_dir(&folder).unwrap().map(|file| file.unwrap().path()).collect();
    assert_eq!(files.len(), 5, "older ones are gone");
    let newest = files.iter().max().unwrap();
    assert_eq!(fs::metadata(newest).unwrap().permissions().mode() & 0o777, 0o600);
}

#[test]
fn the_folder_is_private_from_the_start() {
    let state = tempfile::tempdir().unwrap();
    crash("fixed", state.path());
    let folder = state.path().join("halfop/crashes");
    assert_eq!(fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_crash_without_a_panic_has_its_signal() {
    let state = tempfile::tempdir().unwrap();
    let reports = Reports::in_folder(state.path().join("crashes"));
    reports.add_signal(Part::Window, 42, "SIGSEGV").unwrap();
    let report = &reports.read()[0];
    assert!(report.starts_with("The window crashed on 20"), "{report}");
    assert!(report.ends_with("Reason: the signal SIGSEGV\n"), "{report}");
    // The program itself has more to say.
    reports.add_signal(Part::Window, 42, "SIGABRT").unwrap();
    assert_eq!(reports.read().len(), 1, "a process crashes once");
}
