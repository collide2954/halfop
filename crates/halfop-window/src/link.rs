//! The connection to the background part.

use std::io::{self, BufRead as _, BufReader, ErrorKind, Write as _};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use async_channel::Sender as EventSender;
use gtk::gio;
use gtk::prelude::*;
use halfop_link::{Notice, Request, VERSION};

const UNIT: &str = "halfop.service";
/// The time that the background part has to answer after its start.
const START_LIMIT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub enum Event {
    Notice(Notice),
    /// The background part does not answer. The link tries again.
    Lost(String),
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
    loop {
        let result = connect().and_then(|stream| {
            is_open.store(true, Ordering::Relaxed);
            talk(&stream, requests, events)
        });
        is_open.store(false, Ordering::Relaxed);
        let reason = match result {
            Ok(()) => return,
            Err(error) => error.to_string(),
        };
        if events.send_blocking(Event::Lost(reason)).is_err() {
            return;
        }
        thread::sleep(Duration::from_secs(1));
        // An old request belongs to a state that no longer exists.
        while requests.try_recv().is_ok() {}
    }
}

fn connect() -> io::Result<UnixStream> {
    let path = halfop_link::socket_path()
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
    if let Ok(stream) = UnixStream::connect(&path) {
        return Ok(stream);
    }
    start()?;
    let end = Instant::now() + START_LIMIT;
    loop {
        match UnixStream::connect(&path) {
            Ok(stream) => return Ok(stream),
            Err(error) if Instant::now() > end => return Err(error),
            Err(_) => thread::sleep(RETRY),
        }
    }
}

/// Starts the background part through systemd, so that it lives longer than the window.
fn start() -> io::Result<()> {
    systemd("StartUnit").or_else(|error| {
        // The unit exists only after an installation. Without one, the programs are in one folder.
        let program = std::env::current_exe()?.with_file_name("halfop-service");
        if !program.exists() {
            return Err(io::Error::other(error.message().to_owned()));
        }
        Command::new(program).stdin(Stdio::null()).stdout(Stdio::null()).spawn().map(drop)
    })
}

/// Replaces a background part of another version. If this fails, the old one greets the window again.
pub fn restart() {
    thread::spawn(|| {
        // Without an installation there is no unit. The old program then ends, and the link starts the new one.
        if systemd("RestartUnit").is_err() {
            let _ = end();
        }
    });
}

/// Asks the background part to end. Each version understands this request, also without a greeting.
fn end() -> io::Result<()> {
    let path = halfop_link::socket_path().ok_or(ErrorKind::NotFound)?;
    let mut stream = UnixStream::connect(path)?;
    stream.write_all(halfop_link::encode(&Request::Quit)?.as_bytes())
}

fn systemd(method: &str) -> Result<(), gtk::glib::Error> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?.call_sync(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
        method,
        Some(&(UNIT, "replace").to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        5000,
        gio::Cancellable::NONE,
    )?;
    Ok(())
}

/// Passes messages in both directions until the connection ends. `Ok` means that the window is gone.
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
    let events = events.clone();
    let reading = thread::spawn(move || {
        for line in reader.lines() {
            let Ok(line) = line else { return };
            match halfop_link::decode(&line) {
                Ok(notice) => {
                    if events.send_blocking(Event::Notice(notice)).is_err() {
                        return;
                    }
                }
                Err(error) => eprintln!("The background part sent something unknown: {error}"),
            }
        }
    });
    let ended = || io::Error::new(ErrorKind::ConnectionReset, "The background part has ended");
    loop {
        match requests.recv_timeout(RETRY) {
            Ok(request) => send(&mut writer, &request)?,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) if reading.is_finished() => {
                return Err(ended());
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}
