//! Checks that the files of the package fit the program and each other.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::fs;
use std::path::Path;

const ID: &str = "io.github.collide2954.Halfop";

fn read(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(name)).unwrap()
}

/// The first text between two others.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    text.split_once(start).unwrap().1.split_once(end).unwrap().0
}

#[test]
fn each_file_has_the_same_version() {
    let version = env!("CARGO_PKG_VERSION");
    let spec = read("packaging/halfop.spec");
    assert_eq!(between(&spec, "Version:", "\n").trim(), version);
    let changes = spec.split_once("%changelog").unwrap().1;
    assert_eq!(between(changes, "> - ", "-1\n"), version);
    let metainfo = read(&format!("data/{ID}.metainfo.xml"));
    assert_eq!(between(&metainfo, "<release version=\"", "\""), version);
}

#[test]
fn the_desktop_finds_the_window_by_its_name() {
    let source = read("crates/halfop-window/src/main.rs");
    assert_eq!(between(&source, "const ID: &str = \"", "\""), ID);
    let entry = read(&format!("data/{ID}.desktop"));
    assert_eq!(between(&entry, "Icon=", "\n"), ID);
    assert_eq!(between(&entry, "Exec=", "\n"), "halfop %u");
    let metainfo = read(&format!("data/{ID}.metainfo.xml"));
    assert_eq!(between(&metainfo, "<id>", "</id>"), ID);
    assert_eq!(
        between(&metainfo, "<launchable type=\"desktop-id\">", "<"),
        format!("{ID}.desktop")
    );
}

#[test]
fn the_unit_starts_the_installed_program() {
    let unit = read("data/halfop.service");
    assert_eq!(between(&unit, "ExecStart=", "\n"), "/usr/libexec/halfop-service");
    let spec = read("packaging/halfop.spec");
    assert!(spec.contains("%{buildroot}%{_libexecdir}/halfop-service"));
    for file in ["crates/halfop-window/src/link.rs", "crates/halfop-service/src/desktop.rs"] {
        assert_eq!(between(&read(file), "const UNIT: &str = \"", "\""), "halfop.service", "{file}");
    }
}

#[test]
fn a_notification_comes_only_after_the_last_crash() {
    let unit = read("data/halfop.service");
    let report = between(&unit, "OnFailure=", "\n");
    let source = read("crates/halfop-service/src/desktop.rs");
    assert_eq!(between(&source, "const CRASHED_UNIT: &str = \"", "\""), report);
    let report = read(&format!("data/{report}"));
    assert_eq!(between(&report, "ExecStart=", "\n"), "/usr/libexec/halfop-service --crashed");
    // Otherwise systemd reports each crash as a failure of the unit.
    assert_eq!(between(&unit, "RestartMode=", "\n"), "direct");
    // The fifth crash needs the fifth start, which is one too many.
    assert_eq!(between(&unit, "StartLimitBurst=", "\n"), "4");
    assert_eq!(between(&unit, "StartLimitIntervalSec=", "\n"), "10min");
}
