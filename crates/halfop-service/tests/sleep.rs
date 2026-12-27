//! The real background part on a computer that goes to sleep or locks its screen. The test plays the system and a server.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use zbus::object_server::SignalEmitter;
use zbus::{OwnedFd, OwnedObjectPath, connection, interface};

const LIMIT: Duration = Duration::from_secs(10);
const LOGIN: &str = "/org/freedesktop/login1";

/// Ends a program when the test is over.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The part of the system that knows about sleep.
struct Login {
    /// Gets the other end of each lock.
    locks: Sender<UnixStream>,
}

#[interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> OwnedFd {
        assert_eq!((what, who, mode), ("sleep", "Halfop", "delay"));
        assert_ne!(why, "");
        let (theirs, own) = UnixStream::pair().unwrap();
        own.set_read_timeout(Some(LIMIT)).unwrap();
        self.locks.send(own).unwrap();
        std::os::fd::OwnedFd::from(theirs).into()
    }

    #[zbus(signal)]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, starts: bool) -> zbus::Result<()>;
}

const NETWORK: &str = "/org/freedesktop/NetworkManager";
const USER: &str = "/org/freedesktop/login1/user/self";
const SESSION: &str = "/org/freedesktop/login1/session/_32";

struct User;

#[expect(clippy::unused_self, reason = "the library calls it on the object")]
#[interface(name = "org.freedesktop.login1.User")]
impl User {
    #[zbus(property)]
    fn display(&self) -> (String, OwnedObjectPath) {
        ("2".to_owned(), SESSION.try_into().unwrap())
    }
}

/// The session of the user at the screen.
struct Session {
    is_locked: bool,
}

#[expect(clippy::unused_self, reason = "the library calls it on the object")]
#[interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        self.is_locked
    }

    #[zbus(property)]
    fn idle_hint(&self) -> bool {
        false
    }
}

/// What the system announces.
enum Signal {
    Sleep(bool),
    Lock(bool),
    /// The number that `NetworkManager` has for a metered connection, or for another one.
    Metered(u32),
}

/// Without a network, the background part would not wait for the signals of the system.
struct Network {
    state: u32,
    metered: u32,
}

#[interface(name = "org.freedesktop.NetworkManager")]
impl Network {
    #[zbus(name = "state")]
    fn state(&self) -> u32 {
        self.state
    }

    #[zbus(property)]
    fn metered(&self) -> u32 {
        self.metered
    }
}

fn start_bus(folder: &TempDir) -> (Program, String) {
    let settings = folder.path().join("bus.conf");
    let text = format!(
        "<busconfig><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>\
         <policy context='default'><allow send_destination='*'/><allow receive_sender='*'/>\
         <allow own='*'/></policy></busconfig>",
        folder.path().display(),
    );
    std::fs::write(&settings, text).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", settings.display()))
        .arg("--print-address")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(bus.stdout.take().unwrap()).read_line(&mut address).unwrap();
    (Program(bus), address.trim().to_owned())
}

struct Server {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Server {
    fn accept(listener: &TcpListener) -> Self {
        let end = Instant::now() + LIMIT;
        listener.set_nonblocking(true).unwrap();
        let writer = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) => assert!(Instant::now() < end, "no connection: {error}"),
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        writer.set_nonblocking(false).unwrap();
        writer.set_read_timeout(Some(LIMIT)).unwrap();
        let mut server = Self { reader: BufReader::new(writer.try_clone().unwrap()), writer };
        server.expect("USER ada 0 * ada");
        server.writer.write_all(b":irc.test 001 ada :Welcome\r\n").unwrap();
        server
    }

    fn expect(&mut self, wanted: &str) {
        let mut line = String::new();
        while line.trim_end() != wanted {
            line.clear();
            assert_ne!(self.reader.read_line(&mut line).unwrap(), 0, "no {wanted}");
        }
    }
}

/// Runs the system in a thread of its own, and returns what announces a signal.
fn start_system(address: String, locks: Sender<UnixStream>) -> UnboundedSender<Signal> {
    let (signals, mut announced) = unbounded_channel();
    let run = async move {
        let system = connection::Builder::address(address.as_str())
            .serve_at(LOGIN, Login { locks })
            .serve_at(USER, User)
            .serve_at(SESSION, Session { is_locked: false })
            .serve_at(NETWORK, Network { state: 70, metered: 4 })
            .name("org.freedesktop.login1")
            .name("org.freedesktop.NetworkManager")
            .build()
            .await
            .unwrap();
        let emitter = SignalEmitter::new(&system, LOGIN).unwrap();
        let session = system.object_server().interface::<_, Session>(SESSION).await.unwrap();
        let network = system.object_server().interface::<_, Network>(NETWORK).await.unwrap();
        while let Some(signal) = announced.recv().await {
            match signal {
                Signal::Metered(metered) => {
                    let mut manager = network.get_mut().await;
                    manager.metered = metered;
                    manager.metered_changed(network.signal_emitter()).await.unwrap();
                }
                Signal::Sleep(starts) => Login::prepare_for_sleep(&emitter, starts).await.unwrap(),
                Signal::Lock(is_locked) => {
                    let mut screen = session.get_mut().await;
                    screen.is_locked = is_locked;
                    screen.locked_hint_changed(session.signal_emitter()).await.unwrap();
                }
            }
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    std::thread::spawn(move || runtime.block_on(run));
    signals
}

/// The background part with one network, on a system that the test plays.
struct Computer {
    signals: UnboundedSender<Signal>,
    /// The other end of each lock that the background part takes against the sleep.
    locks: Receiver<UnixStream>,
    listener: TcpListener,
    _program: Program,
    _bus: Program,
    _folder: TempDir,
}

impl Computer {
    fn start() -> Self {
        Self::with("")
    }

    /// The same with more settings.
    fn with(settings: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let (bus, address) = start_bus(&folder);
        let (locks, taken) = channel();
        let signals = start_system(address.clone(), locks);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = folder.path().join("config/halfop");
        std::fs::create_dir_all(&config).unwrap();
        let network = format!(
            "{settings}[[network]]\nname = \"Test\"\nhost = \"127.0.0.1\"\nport = {port}\ntls = false\nnick = \"ada\"\n"
        );
        std::fs::write(config.join("settings.toml"), network).unwrap();
        let program = Command::new(env!("CARGO_BIN_EXE_halfop-service"))
            .env("DBUS_SYSTEM_BUS_ADDRESS", &address)
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .env("HOME", folder.path())
            .env("XDG_RUNTIME_DIR", folder.path().join("run"))
            .env("XDG_DATA_HOME", folder.path().join("data"))
            .env("XDG_CONFIG_HOME", folder.path().join("config"))
            .env("XDG_STATE_HOME", folder.path().join("state"))
            .spawn()
            .unwrap();
        let program = Program(program);
        Self { signals, locks: taken, listener, _program: program, _bus: bus, _folder: folder }
    }

    fn announce(&self, signal: Signal) {
        self.signals.send(signal).unwrap_or_else(|_| panic!("the system has stopped"));
    }
}

#[test]
fn others_see_the_user_as_away_behind_a_locked_screen() {
    let computer = Computer::start();
    let mut server = Server::accept(&computer.listener);
    computer.announce(Signal::Lock(true));
    server.expect("AWAY Away");
    computer.announce(Signal::Lock(false));
    server.expect("AWAY");
}

#[test]
fn the_computer_sleeps_only_after_the_goodbye() {
    let computer = Computer::start();
    let mut server = Server::accept(&computer.listener);
    let mut lock = computer.locks.recv_timeout(LIMIT).unwrap();
    computer.announce(Signal::Sleep(true));
    server.expect("QUIT");
    lock.set_nonblocking(true).unwrap();
    let is_held = lock.read(&mut [0]).is_err();
    assert!(is_held, "the server has not answered to the goodbye yet");
    drop(server);
    lock.set_nonblocking(false).unwrap();
    assert_eq!(lock.read(&mut [0]).unwrap(), 0, "the system can sleep now");

    computer.announce(Signal::Sleep(false));
    let mut server = Server::accept(&computer.listener);
    let mut lock = computer.locks.recv_timeout(LIMIT).unwrap();

    // A server that never answers does not keep the computer awake.
    computer.announce(Signal::Sleep(true));
    server.expect("QUIT");
    assert_eq!(lock.read(&mut [0]).unwrap(), 0);
}

#[test]
fn a_metered_connection_can_disconnect() {
    let computer = Computer::with("[connections]\nwhen-metered = \"disconnect\"\n\n");
    let mut server = Server::accept(&computer.listener);
    computer.announce(Signal::Metered(3));
    server.expect("QUIT");
    drop(server);
    // A computer without a connection does not know whether the next one is metered.
    computer.announce(Signal::Metered(0));
    computer.announce(Signal::Metered(4));
    Server::accept(&computer.listener);
}
