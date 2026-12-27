//! Connects the hub with the servers, the windows and the system.

use std::collections::{HashMap, HashSet};
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::{self, BufWriter, ErrorKind};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use halfop_crash::{Part, Reports};
use halfop_irc::Moment;
use halfop_link::{Extent, Format, Notice, Password, Query, Request};
use jiff::tz::TimeZone;
use rusqlite::{ErrorCode, InterruptHandle};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::unix::OwnedReadHalf;
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::task::spawn_blocking;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout};

use crate::channel_lists::ChannelLists;
use crate::connection::{self, Address};
use crate::data;
use crate::desktop::{self, SleepLock};
use crate::hub::{ConnectionId, Effect, Hub, WindowId, memory_report, repair_report};
use crate::notification_server;
use crate::notifications::{Change, Click, Subject};
use crate::program::{self, Program};
use crate::secrets::{Owner, Secrets};
use crate::settings::SettingsFile;
use crate::store::{self, Found, Store};
use crate::window_process::WindowProcess;

/// A message of a window is never this long.
const LINE_LIMIT: u64 = 1024 * 1024;
/// How often Halfop looks for a change of the settings file.
const FILE_PAUSE: Duration = Duration::from_secs(2);
/// The time for the goodbye to all servers.
const GOODBYE_LIMIT: Duration = Duration::from_secs(2);
/// The time to delete the passwords. A locked keyring asks the user first.
const KEYRING_LIMIT: Duration = Duration::from_secs(60);
/// The windows read the last notice in this time.
const LAST_WORDS: Duration = Duration::from_millis(200);
/// The same before a sleep. The system itself waits for five seconds.
const SLEEP_LIMIT: Duration = Duration::from_secs(4);

/// What a thread does with the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    Search,
    Count,
    Export,
}

/// Something that happened outside the hub.
#[derive(Debug)]
pub enum Input {
    Request(WindowId, Request),
    WindowClosed(WindowId),
    /// The program of a window ended after this time, by its own mistake or not.
    WindowEnded(Duration, bool),
    /// What another thread read in the history.
    Found(WindowId, Notice),
    Connected(ConnectionId),
    Received(ConnectionId, Vec<u8>),
    Disconnected(ConnectionId, String),
    Password(ConnectionId, Result<Option<Password>, String>),
    Key(ConnectionId, String, Result<Option<Password>, String>),
    /// Something that the user asked for did not work.
    Problem(String),
    /// The computer goes to sleep once the lock is gone.
    Sleep(Option<SleepLock>),
    /// The computer woke up.
    Wake,
    /// The connection of the computer to the internet came back or went away.
    Online(bool),
    /// The user came back to the computer or left it.
    Present(bool),
    /// The connection to the internet costs money for its data, or no longer.
    Metered(bool),
    /// The user clicked on a notification.
    Clicked(Subject, Click),
}

/// The folders of the background part.
#[derive(Clone, Debug)]
pub struct Paths {
    pub socket: PathBuf,
    pub history: PathBuf,
    pub settings: PathBuf,
    /// A copy of the last settings without a mistake.
    pub good_settings: PathBuf,
    /// The folder with the lists of channels, which the servers can send again.
    pub lists: PathBuf,
}

impl Paths {
    /// The usual places of the desktop.
    pub fn of_user() -> io::Result<Self> {
        let missing = |name| io::Error::new(ErrorKind::NotFound, format!("{name} is not set"));
        let folder = |name, inside: &str| {
            let given = std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
            given
                .or_else(|| std::env::home_dir().map(|home| home.join(inside)))
                .ok_or_else(|| missing("HOME"))
        };
        Ok(Self {
            socket: halfop_link::socket_path().ok_or_else(|| missing("XDG_RUNTIME_DIR"))?,
            history: folder("XDG_DATA_HOME", ".local/share")?.join("halfop/history.db"),
            settings: folder("XDG_CONFIG_HOME", ".config")?.join("halfop/settings.toml"),
            good_settings: folder("XDG_STATE_HOME", ".local/state")?.join("halfop/settings.toml"),
            lists: folder("XDG_CACHE_HOME", ".cache")?.join("halfop/channels"),
        })
    }
}

impl Paths {
    /// The folder with the reports of crashes.
    pub fn reports(&self) -> PathBuf {
        self.good_settings.with_file_name("crashes")
    }
}

/// Runs until the user quits or the session ends.
pub async fn run(paths: &Paths, secrets: Secrets, uses_desktop: bool) -> io::Result<()> {
    let listener = listen(&paths.socket).await?;
    // A problem with a file must not keep the user from chatting. The window explains it.
    let (store, report) = match Store::open_or_repair(&paths.history) {
        Ok((store, repair)) => (store, repair.as_ref().map(repair_report)),
        Err(error) => {
            tracing::error!(%error, "the history cannot be opened");
            let store = Store::in_memory().map_err(io::Error::other)?;
            (store, Some(memory_report(&error.to_string())))
        }
    };
    let file = SettingsFile::open(&paths.settings, &paths.good_settings);
    let mut hub = Hub::new(store, file, Moment::now())?;
    hub.lists = Some(ChannelLists::new(paths.lists.clone()));
    if let Some(report) = report {
        hub.report(report);
    }
    let (sender, inputs) = unbounded_channel();
    let (notifications, changes) = unbounded_channel();
    if uses_desktop {
        tokio::spawn(desktop::watch(sender.clone()));
        tokio::spawn(desktop::watch_user(sender.clone()));
        tokio::spawn(notification_server::serve(changes, sender.clone()));
    }
    let (keyring, tasks) = unbounded_channel();
    tokio::spawn(use_keyring(secrets, tasks, sender.clone()));
    let runtime = Runtime {
        hub,
        paths: paths.clone(),
        program: Program::running(),
        keyring,
        notifications,
        uses_desktop,
        sender,
        windows: HashMap::new(),
        processes: HashMap::new(),
        reports: Reports::in_folder(paths.reports()),
        connections: HashMap::new(),
        open: HashSet::new(),
        sleep: None,
        tasks: Vec::new(),
        deletes: false,
        exits: false,
    };
    let result = runtime.run(listener, inputs).await;
    let _ = fs::remove_file(&paths.socket);
    result
}

/// Opens the socket. An old one stays behind after a crash, so only one that answers is in use.
async fn listen(path: &Path) -> io::Result<UnixListener> {
    let folder = path.parent().ok_or(ErrorKind::InvalidInput)?;
    DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    if UnixStream::connect(path).await.is_ok() {
        return Err(io::Error::new(ErrorKind::AddrInUse, "Halfop already runs"));
    }
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Work on the keyring. It is done in order, so a new password is stored before a login reads it.
#[derive(Debug)]
enum KeyringTask {
    Load(ConnectionId, String),
    LoadKey {
        connection: ConnectionId,
        network: String,
        channel: String,
    },
    Store(Owner, Password),
    Delete(Owner),
    /// Deletes the passwords of all channels of a network.
    DeleteChannels(String),
    /// Answers with the problem, if there is one.
    DeleteAll(oneshot::Sender<Result<(), String>>),
    Move {
        from: String,
        to: String,
        has_login: bool,
    },
}

async fn use_keyring(
    secrets: Secrets,
    mut tasks: UnboundedReceiver<KeyringTask>,
    inputs: UnboundedSender<Input>,
) {
    while let Some(task) = tasks.recv().await {
        let input = match task {
            KeyringTask::Move { from, to, has_login } => {
                match move_password(&secrets, &from, &to, has_login).await {
                    Ok(()) => continue,
                    Err(error) => {
                        tracing::warn!(%error, "a password keeps its old name");
                        let text = "The keyring did not rename the password, so enter it again";
                        Input::Problem(text.to_owned())
                    }
                }
            }
            KeyringTask::DeleteAll(answer) => {
                // Nobody waits any more if this takes too long.
                let _ = answer.send(secrets.delete_all().await);
                continue;
            }
            KeyringTask::Load(connection, network) => {
                Input::Password(connection, secrets.load(&Owner::Login { network }).await)
            }
            KeyringTask::LoadKey { connection, network, channel } => {
                let answer = secrets.load(&Owner::channel(&network, &channel)).await;
                Input::Key(connection, channel, answer)
            }
            KeyringTask::Store(owner, password) => match secrets.store(&owner, password).await {
                Ok(()) => continue,
                Err(error) => {
                    tracing::warn!(%error, "a password is not stored");
                    let text = "The keyring did not take the password, so enter it again later";
                    Input::Problem(text.to_owned())
                }
            },
            KeyringTask::DeleteChannels(network) => match delete_channels(&secrets, &network).await
            {
                Ok(()) => continue,
                Err(error) => {
                    tracing::warn!(%error, "a password of a channel is still in the keyring");
                    Input::Problem("The passwords of channels are still in the keyring".to_owned())
                }
            },
            KeyringTask::Delete(owner) => match secrets.delete(&owner).await {
                Ok(()) => continue,
                Err(error) => {
                    tracing::warn!(%error, "a password is still in the keyring");
                    Input::Problem("The password is still in the keyring".to_owned())
                }
            },
        };
        if inputs.send(input).is_err() {
            break;
        }
    }
}

/// Gives the passwords of a network and of its channels another name.
async fn move_password(
    secrets: &Secrets,
    from: &str,
    to: &str,
    has_login: bool,
) -> Result<(), String> {
    let mut owners = known_channels(secrets, from).await;
    owners.extend(has_login.then(|| Owner::login(from)));
    for owner in owners {
        if let Some(password) = secrets.load(&owner).await? {
            let new = match &owner {
                Owner::Login { .. } => Owner::login(to),
                Owner::Channel { channel, .. } => Owner::channel(to, channel),
            };
            secrets.store(&new, password).await?;
            secrets.delete(&owner).await?;
        }
    }
    Ok(())
}

async fn delete_channels(secrets: &Secrets, network: &str) -> Result<(), String> {
    for owner in known_channels(secrets, network).await {
        secrets.delete(&owner).await?;
    }
    Ok(())
}

/// Without a keyring there are no passwords, so the user does not have to hear about it.
async fn known_channels(secrets: &Secrets, network: &str) -> Vec<Owner> {
    secrets.channels(network).await.unwrap_or_else(|error| {
        tracing::warn!(%error, "the keyring cannot be searched");
        Vec::new()
    })
}

struct Runtime {
    hub: Hub,
    paths: Paths,
    program: Option<Program>,
    keyring: UnboundedSender<KeyringTask>,
    notifications: UnboundedSender<Change>,
    uses_desktop: bool,
    sender: UnboundedSender<Input>,
    windows: HashMap<WindowId, UnboundedSender<String>>,
    processes: HashMap<WindowId, WindowProcess>,
    /// Where a crash of the window gets its report.
    reports: Reports,
    connections: HashMap<ConnectionId, UnboundedSender<Vec<u8>>>,
    /// The connections that have not ended. The hub no longer uses some of them.
    open: HashSet<ConnectionId>,
    /// The system waits with its sleep for this lock, at most until this time.
    sleep: Option<(SleepLock, Instant)>,
    /// The last search of each window.
    tasks: Vec<(WindowId, Task, InterruptHandle)>,
    /// The user wants that nothing stays on the disk.
    deletes: bool,
    exits: bool,
}

impl Runtime {
    async fn run(
        mut self,
        listener: UnixListener,
        mut inputs: UnboundedReceiver<Input>,
    ) -> io::Result<()> {
        let mut terminate = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut last_window = 0;
        let mut file_check = interval(FILE_PAUSE);
        file_check.set_missed_tick_behavior(MissedTickBehavior::Delay);
        self.apply();
        while !self.exits {
            let next = self.hub.next_tick().map(Instant::from_std);
            let end_of_lock = self.sleep.as_ref().map(|(_, end)| *end);
            tokio::select! {
                Some(input) = inputs.recv() => self.handle(input),
                window = listener.accept() => {
                    last_window += 1;
                    self.add_window(WindowId(last_window), window?.0);
                }
                () = wait_until(next) => self.hub.tick(Moment::now()),
                () = wait_until(end_of_lock) => self.sleep = None,
                _ = file_check.tick(), if self.hub.follows_file() => {
                    self.hub.check_file(Moment::now());
                }
                _ = terminate.recv() => self.quit(),
                _ = interrupt.recv() => self.quit(),
            }
            self.apply();
            if self.open.is_empty() {
                self.sleep = None;
            }
        }
        self.stop_tasks(|_, _| true);
        self.say_goodbye(inputs).await;
        Ok(())
    }

    fn quit(&mut self) {
        self.hub.request(WindowId(0), Request::Quit, Moment::now());
    }

    fn handle(&mut self, input: Input) {
        let now = Moment::now();
        match input {
            Input::Request(window, request) => {
                if matches!(request, Request::Hello { .. }) {
                    self.hub.is_replaced = self.program.as_ref().is_some_and(Program::is_replaced);
                }
                self.hub.request(window, request, now);
            }
            Input::Found(window, notice) => self.tell(Some(window), &notice),
            Input::WindowClosed(window) => {
                self.windows.remove(&window);
                if let Some(process) = self.processes.remove(&window)
                    && self.hub.has_window(window)
                {
                    self.follow_to_end(process);
                }
                // The user still wants the file of an export.
                self.stop_tasks(|owner, task| owner == window && task != Task::Export);
                self.hub.window_closed(window);
            }
            Input::WindowEnded(age, has_crashed) => self.hub.window_ended(age, has_crashed, now),
            Input::Connected(connection) => self.hub.connected(connection, now),
            Input::Received(connection, bytes) => self.hub.received(connection, &bytes, now),
            Input::Disconnected(connection, reason) => {
                self.connections.remove(&connection);
                self.open.remove(&connection);
                self.hub.disconnected(connection, reason, now);
            }
            Input::Password(connection, answer) => self.hub.password(connection, answer, now),
            Input::Key(connection, channel, answer) => {
                self.hub.key(connection, &channel, answer, now);
            }
            Input::Problem(text) => self.hub.problem(None, None, None, text),
            Input::Sleep(lock) => {
                self.sleep = lock.map(|lock| (lock, Instant::now() + SLEEP_LIMIT));
                self.hub.sleep(now);
            }
            Input::Wake => {
                self.sleep = None;
                self.hub.wake(now);
            }
            Input::Online(is_online) => self.hub.set_online(is_online, now),
            Input::Present(is_present) => self.hub.set_present(is_present, now),
            Input::Metered(is_metered) => self.hub.set_metered(is_metered, now),
            Input::Clicked(subject, click) => self.hub.clicked(subject, click, now),
        }
    }

    fn apply(&mut self) {
        while let Some(effect) = self.hub.next_effect() {
            match effect {
                Effect::Notice { to, notice } => self.tell(to, &notice),
                Effect::CloseWindow { window } => {
                    self.windows.remove(&window);
                }
                Effect::Open { connection, host, port, tls } => {
                    let address = Address { host, port, tls };
                    let sender = connection::open(connection, address, self.sender.clone());
                    self.connections.insert(connection, sender);
                    self.open.insert(connection);
                }
                Effect::Send { connection, bytes } => {
                    if let Some(sender) = self.connections.get(&connection) {
                        // A connection that just ended reports that itself.
                        let _ = sender.send(bytes);
                    }
                }
                Effect::Close { connection } => {
                    self.connections.remove(&connection);
                }
                Effect::LoadPassword { connection, network } => {
                    let _ = self.keyring.send(KeyringTask::Load(connection, network));
                }
                Effect::LoadKey { connection, network, channel } => {
                    let task = KeyringTask::LoadKey { connection, network, channel };
                    let _ = self.keyring.send(task);
                }
                Effect::StoreKey { network, channel, password } => {
                    let owner = Owner::channel(&network, &channel);
                    let _ = self.keyring.send(KeyringTask::Store(owner, password));
                }
                Effect::DeleteKeys { network } => {
                    let _ = self.keyring.send(KeyringTask::DeleteChannels(network));
                }
                Effect::StorePassword { network, password } => {
                    let owner = Owner::Login { network };
                    let _ = self.keyring.send(KeyringTask::Store(owner, password));
                }
                Effect::DeletePassword { network } => {
                    let _ = self.keyring.send(KeyringTask::Delete(Owner::Login { network }));
                }
                Effect::MovePassword { from, to, has_login } => {
                    let _ = self.keyring.send(KeyringTask::Move { from, to, has_login });
                }
                Effect::StartAtLogin { is_on } => {
                    if self.uses_desktop {
                        tokio::spawn(async move {
                            if let Err(error) = desktop::start_at_login(is_on).await {
                                tracing::warn!(%error, "the start at login cannot be changed");
                            }
                        });
                    }
                }
                Effect::Notification(change) => {
                    // Without a desktop, nobody shows it.
                    let _ = self.notifications.send(change);
                }
                Effect::Count { window, extent } => self.count(window, extent),
                Effect::Export { window, extent, format, path } => {
                    self.export(window, extent, format, path);
                }
                Effect::Search { window, number, query, before, limit } => {
                    self.search(window, number, query, before, limit);
                }
                Effect::OpenWindow { subject, line, token } => {
                    let window = self
                        .program
                        .as_ref()
                        .map_or_else(program::installed_window, Program::window);
                    tokio::spawn(desktop::open_window(window, subject, line, token));
                }
                Effect::MeasureRoom => {
                    if let Some(free) = self.paths.history.parent().and_then(free_space) {
                        self.hub.room(free, Moment::now());
                    }
                }
                Effect::DeleteEverything => self.deletes = true,
                Effect::Exit => self.exits = true,
            }
        }
    }

    /// Reads much of the history on another thread, so the connections never wait for it.
    fn read(
        &mut self,
        window: WindowId,
        task: Task,
        work: impl FnOnce(rusqlite::Result<&Store>) -> Option<Input> + Send + 'static,
    ) {
        // Nobody waits for an older answer of the same kind.
        if task != Task::Export {
            self.stop_tasks(|owner, other| owner == window && other == task);
        }
        let sender = self.sender.clone();
        let send = move |input: Option<Input>| {
            if let Some(input) = input {
                let _ = sender.send(input);
            }
        };
        match self.hub.store().reader() {
            Ok(Some(reader)) => {
                self.tasks.push((window, task, reader.interrupt_handle()));
                spawn_blocking(move || send(work(Ok(&reader))));
            }
            Ok(None) => send(work(Ok(self.hub.store()))),
            Err(error) => send(work(Err(error))),
        }
    }

    fn stop_tasks(&mut self, is_unwanted: impl Fn(WindowId, Task) -> bool) {
        self.tasks.retain(|(window, task, handle)| {
            let is_over = is_unwanted(*window, *task);
            if is_over {
                handle.interrupt();
            }
            !is_over
        });
    }

    fn search(
        &mut self,
        window: WindowId,
        number: u64,
        query: Query,
        before: Option<i64>,
        limit: u32,
    ) {
        self.read(window, Task::Search, move |store| {
            let found = store.and_then(|store| store.search(&query, before, limit));
            let found = found.unwrap_or_else(|error| {
                // A newer search ended this one, or the file has a problem that the next message reports.
                tracing::warn!(%error, "a search ended without a result");
                Found::default()
            });
            let (hits, next) = (found.hits, found.next);
            Some(Input::Found(window, Notice::Found { number, hits, next }))
        });
    }

    fn count(&mut self, window: WindowId, extent: Extent) {
        self.read(window, Task::Count, move |store| {
            match store.and_then(|store| store.count(&extent)) {
                Ok(count) => {
                    let (messages, saved) = (count.messages, count.saved);
                    Some(Input::Found(window, Notice::Counted { extent, messages, saved }))
                }
                Err(error) if is_interrupted(&error) => None,
                Err(error) => Some(Input::Problem(format!("The history cannot be read: {error}"))),
            }
        });
    }

    fn export(&mut self, window: WindowId, extent: Extent, format: Format, path: String) {
        self.read(window, Task::Export, move |store| {
            let store = store.map_err(io::Error::other);
            let result =
                store.and_then(|store| write_history(store, &extent, format, Path::new(&path)));
            if let Err(error) = &result {
                tracing::warn!(%error, "the history was not exported");
            }
            let problem = result.as_ref().err().map(ToString::to_string);
            let messages = result.unwrap_or_default();
            Some(Input::Found(window, Notice::Exported { path, messages, problem }))
        });
    }

    fn tell(&mut self, to: Option<WindowId>, notice: &Notice) {
        let line = match halfop_link::encode(notice) {
            Ok(line) => line,
            Err(error) => {
                tracing::error!(%error, "a notice cannot be written");
                return;
            }
        };
        match to {
            Some(window) => {
                if let Some(sender) = self.windows.get(&window) {
                    let _ = sender.send(line);
                }
            }
            None => {
                for sender in self.windows.values() {
                    let _ = sender.send(line.clone());
                }
            }
        }
    }

    fn add_window(&mut self, window: WindowId, stream: UnixStream) {
        let (sender, mut lines) = unbounded_channel::<String>();
        self.windows.insert(window, sender);
        if let Some(process) = WindowProcess::of(&stream) {
            self.processes.insert(window, process);
        }
        let inputs = self.sender.clone();
        let (reader, mut writer) = stream.into_split();
        tokio::spawn(async move {
            while let Some(line) = lines.recv().await {
                if writer.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            let mut reader = BufReader::new(reader);
            while let Some(line) = next_line(&mut reader).await {
                let input = match line.as_deref().map(halfop_link::decode) {
                    Some(Ok(request)) => Input::Request(window, request),
                    Some(Err(error)) => {
                        tracing::warn!(%error, "a window sent something unknown");
                        Input::Problem("Halfop did not understand its own window".to_owned())
                    }
                    None => Input::Problem("This text is too long for a chat".to_owned()),
                };
                if inputs.send(input).is_err() {
                    break;
                }
            }
            let _ = inputs.send(Input::WindowClosed(window));
        });
    }

    /// Finds out whether a window crashed. Its connection has just ended.
    fn follow_to_end(&self, process: WindowProcess) {
        let (inputs, reports, age) = (self.sender.clone(), self.reports.clone(), process.age());
        tokio::spawn(async move {
            let crash = process.crash().await;
            if let Some(crash) = &crash {
                tracing::warn!(signal = crash.signal, "the window crashed");
                if let Err(error) = reports.add_signal(Part::Window, crash.process, crash.signal) {
                    tracing::warn!(%error, "the crash of the window has no report");
                }
            }
            let _ = inputs.send(Input::WindowEnded(age, crash.is_some()));
        });
    }

    /// Waits until each server has the goodbye, or for a short time.
    async fn say_goodbye(mut self, mut inputs: UnboundedReceiver<Input>) {
        self.connections.clear();
        let _ = timeout(GOODBYE_LIMIT, async {
            while !self.open.is_empty() {
                match inputs.recv().await {
                    Some(Input::Disconnected(connection, _)) => {
                        self.open.remove(&connection);
                    }
                    Some(_) => {}
                    None => break,
                }
            }
        })
        .await;
        if self.deletes {
            self.delete_everything().await;
        }
    }

    /// Deletes all data. The windows are still there, and learn what stays.
    async fn delete_everything(self) {
        let Self { hub, paths, keyring, windows, uses_desktop, .. } = self;
        // This closes the history.
        drop(hub);
        let (answer, deleted) = oneshot::channel();
        let _ = keyring.send(KeyringTask::DeleteAll(answer));
        let mut problems = Vec::new();
        match timeout(KEYRING_LIMIT, deleted).await {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(error))) => {
                problems.push(format!("The passwords are still in the keyring: {error}"));
            }
            _ => problems
                .push("The passwords are still in the keyring, which does not answer".to_owned()),
        }
        if uses_desktop && let Err(error) = desktop::start_at_login(false).await {
            tracing::warn!(%error, "the start at login cannot be changed");
        }
        problems.extend(data::delete(&paths));
        let mut has_problem = false;
        for text in problems {
            tracing::error!(text, "some data stays");
            let notice = Notice::Problem { network: None, chat: None, text };
            let Ok(line) = halfop_link::encode(&notice) else { continue };
            for window in windows.values() {
                let _ = window.send(line.clone());
            }
            has_problem = true;
        }
        if has_problem {
            tokio::time::sleep(LAST_WORDS).await;
        }
    }
}

/// Writes a part of the history into a file that only the user can read. Another program never sees half of it.
fn write_history(store: &Store, extent: &Extent, format: Format, path: &Path) -> io::Result<u64> {
    let name = path.file_name().ok_or(ErrorKind::InvalidFilename)?;
    let part = path.with_file_name(format!(".{}.halfop-part", name.to_string_lossy()));
    let write = || {
        // One of an earlier attempt can be there.
        let _ = fs::remove_file(&part);
        let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&part)?;
        let mut file = BufWriter::new(file);
        let messages = store::export(store, extent, format, &TimeZone::system(), &mut file)?;
        file.into_inner().map_err(io::IntoInnerError::into_error)?.sync_all()?;
        fs::rename(&part, path)?;
        Ok(messages)
    };
    write().inspect_err(|_| {
        // Without the file, there is nothing to remove.
        let _ = fs::remove_file(&part);
    })
}

fn is_interrupted(error: &rusqlite::Error) -> bool {
    error.sqlite_error_code() == Some(ErrorCode::OperationInterrupted)
}

/// The free space of a disk in bytes, as far as the user can use it.
fn free_space(folder: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(folder)
        .inspect_err(|error| tracing::warn!(%error, "the free space cannot be measured"))
        .ok()?;
    Some(disk.f_bavail.saturating_mul(disk.f_frsize))
}

async fn wait_until(time: Option<Instant>) {
    match time {
        Some(time) => sleep_until(time).await,
        None => std::future::pending().await,
    }
}

/// Reads the next line of a window. A line that is too long is skipped, so the connection stays.
async fn next_line(reader: &mut BufReader<OwnedReadHalf>) -> Option<Option<String>> {
    let mut line = Vec::new();
    let mut is_too_long = false;
    loop {
        let count = (&mut *reader).take(LINE_LIMIT).read_until(b'\n', &mut line).await.ok()?;
        if line.ends_with(b"\n") {
            return Some(String::from_utf8(line).ok().filter(|_| !is_too_long));
        }
        if count == 0 {
            return None;
        }
        is_too_long = true;
        line.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_passwords_follow_the_name_of_a_network() {
        let secrets = Secrets::in_memory();
        let password = Password("secret".to_owned());
        for owner in [
            Owner::login("Old"),
            Owner::channel("Old", "#Secret"),
            Owner::channel("Other", "#secret"),
        ] {
            secrets.store(&owner, password.clone()).await.unwrap();
        }
        move_password(&secrets, "Old", "New", true).await.unwrap();
        for (network, expected) in [("Old", None), ("New", Some(password))] {
            for owner in [Owner::login(network), Owner::channel(network, "#secret")] {
                assert_eq!(secrets.load(&owner).await, Ok(expected.clone()), "{owner:?}");
            }
        }
        delete_channels(&secrets, "New").await.unwrap();
        assert_eq!(secrets.channels("New").await, Ok(Vec::new()));
        assert_eq!(secrets.channels("Other").await.unwrap().len(), 1);
    }
}
