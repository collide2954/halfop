//! The passwords in the real keyring of GNOME, on a bus of its own.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Child, Command, Stdio};

use halfop_link::Password;
use halfop_service::secrets::{Owner, Secrets};

const FOLDER: &str = "HALFOP_TEST_KEYRING";

/// A process that ends with the test.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The keyring finds its files and its bus only in the environment, so the test itself is another process.
#[test]
#[ignore = "needs oo7-daemon"]
fn passwords_are_in_the_keyring() {
    let folder = tempfile::tempdir().unwrap();
    let settings = r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen>
        <policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>"#;
    fs::write(folder.path().join("bus.conf"), settings).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .arg("--config-file")
        .arg(folder.path().join("bus.conf"))
        .args(["--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
    let _bus = Running(bus);
    let command = |program: &mut Command| {
        program.env("DBUS_SESSION_BUS_ADDRESS", address.trim()).env("HOME", folder.path());
        for name in ["XDG_RUNTIME_DIR", "XDG_DATA_HOME", "XDG_CONFIG_HOME"] {
            program.env(name, folder.path());
        }
        program.env(FOLDER, folder.path()).spawn().unwrap()
    };
    // A login opens the keyring with the password of the user.
    let mut daemon = Command::new("/usr/libexec/oo7-daemon");
    let mut daemon = Running(command(daemon.arg("--login").stdin(Stdio::piped())));
    daemon.0.stdin.take().unwrap().write_all(b"password").unwrap();
    let mut user = Command::new(std::env::current_exe().unwrap());
    let mut user = command(user.args(["--exact", "a_played_user", "--ignored", "--nocapture"]));
    assert!(user.wait().unwrap().success());
}

/// The program for [`passwords_are_in_the_keyring`].
#[tokio::test]
#[ignore = "another test starts it"]
async fn a_played_user() {
    if std::env::var_os(FOLDER).is_none() {
        return;
    }
    let secrets = Secrets::Keyring;
    let password = |text: &str| Password(text.to_owned());
    let login = Owner::login("Test");
    // The keyring needs a moment to start.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while let Err(error) = secrets.store(&login, password("first")).await {
        assert!(std::time::Instant::now() < end, "{error}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    secrets.store(&login, password("second")).await.unwrap();
    assert_eq!(secrets.load(&login).await.unwrap(), Some(password("second")), "it replaces");

    let key = Owner::channel("Test", "#Rust");
    assert_eq!(secrets.load(&key).await.unwrap(), None, "a login is no password of a channel");
    secrets.store(&key, password("key")).await.unwrap();
    secrets.store(&Owner::channel("Other", "#rust"), password("other")).await.unwrap();
    let same = Owner::channel("Test", "#rust");
    assert_eq!(secrets.load(&same).await.unwrap(), Some(password("key")));
    assert_eq!(secrets.channels("Test").await.unwrap(), [same.clone()]);
    assert_eq!(secrets.load(&login).await.unwrap(), Some(password("second")));

    secrets.delete(&same).await.unwrap();
    assert_eq!(secrets.load(&key).await.unwrap(), None);
    assert_eq!(secrets.channels("Test").await.unwrap(), []);
    secrets.delete_all().await.unwrap();
    assert_eq!(secrets.load(&login).await.unwrap(), None);
    assert_eq!(secrets.channels("Other").await.unwrap(), []);
    secrets.delete_all().await.unwrap();
}
