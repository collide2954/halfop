//! The connection to the background part.

use std::io::{self, BufRead as _, BufReader, ErrorKind, Write as _};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Sender as EventSender;
use gtk::prelude::*;
use gtk::{gio, glib};
use halfop_link::{Notice, Request, VERSION};

const UNIT: &str = "halfop.service";
/// The time that the background part has to answer after its start.
const START_LIMIT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(100);
/// The states of a unit after its last crash, and in the pause before systemd starts it again.
const FAILED: &str = "failed";
const ACTIVATING: &str = "activating";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Debug)]
pub enum Event {
    Notice(Box<Notice>),
    /// The background part does not answer. The link tries again.
    Lost(String),
    /// The background part crashed several times. It stays off until the user starts it.
    Stopped,
    /// The background part has deleted all data and ended. Nothing starts it again.
    Deleted,
}

/// Why there is no connection.
#[derive(Debug)]
enum Failure {
    Lost(io::Error),
    Stopped,
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Lost(error)
    }
}

impl From<Failure> for Event {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Lost(error) => Self::Lost(error.to_string()),
            Failure::Stopped => Self::Stopped,
        }
    }
}

/// Sends requests to the background part.
#[derive(Clone, Debug)]
pub struct Link {
    requests: Sender<Request>,
    is_open: Arc<AtomicBool>,
}

impl Link {
    /// Connects in threads of its own and starts the background part when it does not run.
    pub fn open(events: EventSender<Event>) -> Self {
        let (requests, receiver) = channel();
        let is_open = Arc::<AtomicBool>::default();
        let state = Arc::clone(&is_open);
        thread::spawn(move || run(&receiver, &events, &state));
        Self { requests, is_open }
    }

    /// Whether the background part gets the next request.
    pub fn is_open(&self) -> bool {
        self.is_open.load(Ordering::Relaxed)
    }

    /// A link without a background part. The test reads the requests.
    #[cfg(test)]
    pub fn to_test() -> (Self, Receiver<Request>) {
        let (requests, receiver) = channel();
        (Self { requests, is_open: Arc::new(AtomicBool::new(true)) }, receiver)
    }

    pub fn send(&self, request: Request) {
        // The thread ends only with the window.
        let _ = self.requests.send(request);
    }
}

fn run(requests: &Receiver<Request>, events: &EventSender<Event>, is_open: &AtomicBool) {
    // The user opened the window, and with it the background part. Later, only the button in the window starts it again.
    let mut is_wanted = true;
    loop {
        let result = open(&Systemd, std::mem::take(&mut is_wanted)).and_then(|stream| {
            is_open.store(true, Ordering::Relaxed);
            Ok(talk(&stream, requests, events)?)
        });
        is_open.store(false, Ordering::Relaxed);
        let Err(failure) = result else { return };
        if events.send_blocking(failure.into()).is_err() {
            return;
        }
        thread::sleep(Duration::from_secs(1));
        // An old request belongs to a state that no longer exists.
        while requests.try_recv().is_ok() {}
    }
}

fn open(unit: &impl Unit, is_wanted: bool) -> Result<UnixStream, Failure> {
    let path = halfop_link::socket_path()
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
    connect(&path, unit, is_wanted)
}

/// Connects, and starts the background part when it does not run. After several crashes, it needs the wish of the user.
fn connect(path: &Path, unit: &impl Unit, is_wanted: bool) -> Result<UnixStream, Failure> {
    if let Ok(stream) = UnixStream::connect(path) {
        return Ok(stream);
    }
    if is_wanted {
        // systemd refuses a start soon after several crashes. Without a unit, there is nothing to forget.
        let _ = unit.forget_crashes();
    }
    match unit.state().as_str() {
        FAILED => return Err(Failure::Stopped),
        // After a crash, systemd starts it by itself in a moment, and counts another start as one more crash.
        ACTIVATING => {}
        _ => unit.start()?,
    }
    let end = Instant::now() + START_LIMIT;
    loop {
        match UnixStream::connect(path) {
            Ok(stream) => return Ok(stream),
            Err(_) if unit.state() == FAILED => return Err(Failure::Stopped),
            Err(error) if Instant::now() > end => return Err(error.into()),
            Err(_) => thread::sleep(RETRY),
        }
    }
}

/// The background part as a unit of systemd, which lives longer than the window.
trait Unit {
    /// The state in the words of systemd, or nothing if there is no such unit.
    fn state(&self) -> String;
    fn forget_crashes(&self) -> Result<(), glib::Error>;
    fn start(&self) -> io::Result<()>;
}

struct Systemd;

impl Unit for Systemd {
    fn state(&self) -> String {
        let state = || {
            let (unit,) = systemd("LoadUnit", &(UNIT,).to_variant())
                .ok()?
                .get::<(glib::variant::ObjectPath,)>()?;
            let property = ("org.freedesktop.systemd1.Unit", "ActiveState").to_variant();
            let (state,) = call(unit.as_str(), PROPERTIES, "Get", &property)
                .ok()?
                .get::<(glib::Variant,)>()?;
            state.get::<String>()
        };
        state().unwrap_or_default()
    }

    fn forget_crashes(&self) -> Result<(), glib::Error> {
        systemd("ResetFailedUnit", &(UNIT,).to_variant()).map(drop)
    }

    fn start(&self) -> io::Result<()> {
        systemd("StartUnit", &(UNIT, "replace").to_variant()).map(drop).or_else(|error| {
            // The unit exists only after an installation. Without one, the programs are in one folder.
            let program = std::env::current_exe()?.with_file_name("halfop-service");
            if !program.exists() {
                return Err(io::Error::other(error.message().to_owned()));
            }
            Command::new(program).stdin(Stdio::null()).stdout(Stdio::null()).spawn().map(drop)
        })
    }
}

/// Starts the background part again, or replaces one of another version. If this fails, the old one greets the window
/// again.
pub fn restart() {
    thread::spawn(|| {
        let _ = Systemd.forget_crashes();
        // Without an installation there is no unit. The old program then ends, and the link starts the new one.
        if systemd("RestartUnit", &(UNIT, "replace").to_variant()).is_err() {
            // Each version understands this request, also without a greeting.
            let _ = tell(&Request::Quit);
        }
    });
}

/// Sends one request without a window. There is nobody to tell if the background part does not run.
pub fn tell(request: &Request) -> io::Result<()> {
    let path = halfop_link::socket_path().ok_or(ErrorKind::NotFound)?;
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(halfop_link::encode(request)?.as_bytes())
}

fn systemd(method: &str, arguments: &glib::Variant) -> Result<glib::Variant, glib::Error> {
    call("/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager", method, arguments)
}

fn call(
    path: &str,
    interface: &str,
    method: &str,
    arguments: &glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?.call_sync(
        Some("org.freedesktop.systemd1"),
        path,
        interface,
        method,
        Some(arguments),
        None,
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
    )
}

/// Passes messages in both directions until the connection ends. After `Ok`, the window needs no other one.
fn talk(
    stream: &UnixStream,
    requests: &Receiver<Request>,
    events: &EventSender<Event>,
) -> io::Result<()> {
    let mut writer = stream.try_clone()?;
    let send = |writer: &mut UnixStream, request: &Request| -> io::Result<()> {
        writer.write_all(halfop_link::encode(request)?.as_bytes())
    };
    send(&mut writer, &Request::Hello { version: VERSION })?;
    let reader = BufReader::new(stream.try_clone()?);
    let (events, events_after) = (events.clone(), events);
    let reading = thread::spawn(move || {
        for line in reader.lines() {
            let Ok(line) = line else { return };
            match halfop_link::decode(&line) {
                Ok(notice) => {
                    if events.send_blocking(Event::Notice(Box::new(notice))).is_err() {
                        return;
                    }
                }
                Err(error) => eprintln!("The background part sent something unknown: {error}"),
            }
        }
    });
    let ended = || io::Error::new(ErrorKind::ConnectionReset, "The background part has ended");
    let mut is_last = false;
    loop {
        match requests.recv_timeout(RETRY) {
            Ok(_) if is_last => {}
            Ok(request) => {
                send(&mut writer, &request)?;
                is_last = request == Request::DeleteEverything;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if reading.is_finished() && is_last => {
                let _ = events_after.send_blocking(Event::Deleted);
                return Ok(());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if reading.is_finished() => {
                return Err(ended());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::*;

    /// A unit that opens the socket when it starts.
    struct Played {
        folder: TempDir,
        state: Cell<&'static str>,
        calls: RefCell<Vec<&'static str>>,
        socket: RefCell<Option<UnixListener>>,
    }

    impl Played {
        fn new(state: &'static str) -> Self {
            Self {
                folder: tempfile::tempdir().unwrap(),
                state: Cell::new(state),
                calls: RefCell::default(),
                socket: RefCell::default(),
            }
        }

        fn path(&self) -> PathBuf {
            self.folder.path().join("socket")
        }

        fn listen(&self) {
            self.state.set("active");
            self.socket.replace(Some(UnixListener::bind(self.path()).unwrap()));
        }

        fn connect(&self, is_wanted: bool) -> Result<UnixStream, Failure> {
            connect(&self.path(), self, is_wanted)
        }
    }

    impl Unit for Played {
        fn state(&self) -> String {
            // systemd starts it again after its pause.
            if self.state.get() == ACTIVATING {
                self.listen();
                return ACTIVATING.to_owned();
            }
            self.state.get().to_owned()
        }

        fn forget_crashes(&self) -> Result<(), glib::Error> {
            self.calls.borrow_mut().push("forget");
            if self.state.get() == FAILED {
                self.state.set("inactive");
            }
            Ok(())
        }

        fn start(&self) -> io::Result<()> {
            self.calls.borrow_mut().push("start");
            self.listen();
            Ok(())
        }
    }

    #[test]
    fn a_new_window_starts_what_crashed_before() {
        let unit = Played::new(FAILED);
        assert!(unit.connect(true).is_ok());
        assert_eq!(*unit.calls.borrow(), ["forget", "start"]);
    }

    #[test]
    fn an_open_window_leaves_it_off_after_several_crashes() {
        let unit = Played::new(FAILED);
        for _ in 0..3 {
            assert!(matches!(unit.connect(false), Err(Failure::Stopped)));
        }
        assert!(unit.calls.borrow().is_empty(), "it asks for nothing");
        // The button in the window, or another start by the user.
        unit.state.set("inactive");
        assert!(unit.connect(false).is_ok());
        assert_eq!(*unit.calls.borrow(), ["start"]);
    }

    #[test]
    fn an_open_window_waits_for_the_start_after_a_single_crash() {
        let unit = Played::new(ACTIVATING);
        assert!(unit.connect(false).is_ok());
        assert!(unit.calls.borrow().is_empty(), "systemd counts each start");
    }

    #[test]
    fn a_running_background_part_is_not_asked_for() {
        let unit = Played::new("active");
        unit.listen();
        assert!(unit.connect(true).is_ok());
        assert!(unit.calls.borrow().is_empty());
    }
}
