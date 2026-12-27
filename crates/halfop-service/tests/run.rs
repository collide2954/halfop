//! The whole background part with a real socket, a real file and a server inside the test.

#![expect(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

use halfop_link::{
    Extent, Format, NetworkSettings, Notice, Password, Query, Request, State, Term, VERSION,
};
use halfop_service::run::{Paths, run};
use halfop_service::secrets::{Owner, Secrets};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream, UnixStream};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

const LIMIT: Duration = Duration::from_secs(10);

fn paths(folder: &Path) -> Paths {
    Paths {
        socket: folder.join("run/halfop/socket"),
        history: folder.join("data/history.db"),
        settings: folder.join("config/settings.toml"),
        good_settings: folder.join("state/settings.toml"),
        lists: folder.join("cache/channels"),
    }
}

fn start(folder: &TempDir, secrets: Secrets) -> JoinHandle<std::io::Result<()>> {
    let paths = paths(folder.path());
    tokio::spawn(async move { run(&paths, secrets, false).await })
}

struct Window {
    lines: Lines<BufReader<OwnedReadHalf>>,
    writer: OwnedWriteHalf,
}

impl Window {
    async fn open(folder: &TempDir) -> Self {
        let path = paths(folder.path()).socket;
        let connect = async {
            loop {
                match UnixStream::connect(&path).await {
                    Ok(stream) => return stream,
                    Err(_) => sleep(Duration::from_millis(5)).await,
                }
            }
        };
        let (reader, writer) = timeout(LIMIT, connect).await.unwrap().into_split();
        let mut window = Self { lines: BufReader::new(reader).lines(), writer };
        window.send(&Request::Hello { version: VERSION }).await;
        window
    }

    async fn send(&mut self, request: &Request) {
        let line = halfop_link::encode(request).unwrap();
        self.writer.write_all(line.as_bytes()).await.unwrap();
    }

    /// Reads notices until one of them is the wanted one.
    async fn wait<T>(&mut self, wanted: impl Fn(Notice) -> Option<T>) -> T {
        let search = async {
            loop {
                let line = self.lines.next_line().await.unwrap().unwrap();
                if let Some(found) = wanted(halfop_link::decode(&line).unwrap()) {
                    return found;
                }
            }
        };
        timeout(LIMIT, search).await.unwrap()
    }
}

struct Server {
    lines: Lines<BufReader<tokio::net::tcp::OwnedReadHalf>>,
    writer: tokio::net::tcp::OwnedWriteHalf,
}

impl Server {
    async fn accept(listener: &TcpListener) -> Self {
        let (stream, _): (TcpStream, _) = timeout(LIMIT, listener.accept()).await.unwrap().unwrap();
        let (reader, writer) = stream.into_split();
        Self { lines: BufReader::new(reader).lines(), writer }
    }

    async fn expect(&mut self, wanted: &str) {
        let search = async { while self.lines.next_line().await.unwrap().unwrap() != wanted {} };
        timeout(LIMIT, search).await.unwrap_or_else(|_| panic!("no {wanted}"));
    }

    async fn send(&mut self, text: &str) {
        self.writer.write_all(text.replace('\n', "\r\n").as_bytes()).await.unwrap();
    }

    async fn welcome(&mut self) {
        self.expect("CAP LS 302").await;
        self.send(":t CAP * LS :\n:t 001 ada :Welcome\n:t 422 ada :No message\n").await;
        self.expect("JOIN #rust").await;
        self.send(":ada!a@t JOIN #rust\n:t 353 ada = #rust :ada ben\n:t 366 ada #rust :End\n")
            .await;
    }
}

fn settings(port: u16) -> NetworkSettings {
    NetworkSettings {
        name: "Test".to_owned(),
        host: "127.0.0.1".to_owned(),
        port,
        tls: false,
        nick: "ada".to_owned(),
        second_nick: None,
        real_name: None,
        account: None,
        channels: vec!["#rust".to_owned()],
        connect: true,
    }
}

fn text(notice: Notice) -> Option<String> {
    match notice {
        Notice::Line { line, .. } if line.kind.is_text() => Some(line.text),
        _ => None,
    }
}

#[tokio::test]
async fn a_window_comes_back_and_nothing_is_missed() {
    let folder = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let background = start(&folder, Secrets::in_memory());
    let mut window = Window::open(&folder).await;
    let settings = settings(listener.local_addr().unwrap().port());
    window.send(&Request::AddNetwork { settings, password: None }).await;
    let mut server = Server::accept(&listener).await;
    server.welcome().await;
    server.send(":ben!b@t PRIVMSG #rust :hello\n").await;
    assert_eq!(window.wait(text).await, "hello");
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    let say = Request::Say { network, chat, text: "hi ben".to_owned(), is_plain: false };
    window.send(&say).await;
    server.expect("PRIVMSG #rust :hi ben").await;
    assert_eq!(window.wait(text).await, "hi ben");

    drop(window);
    server.send(":ben!b@t PRIVMSG #rust :are you gone?\nPING :1\n").await;
    server.expect("PONG 1").await;

    let mut window = Window::open(&folder).await;
    let unread = window.wait(|notice| match notice {
        Notice::Networks { networks } => {
            networks[0].chats.iter().find(|chat| chat.name == "#rust").map(|chat| chat.unread)
        }
        _ => None,
    });
    assert_eq!(unread.await, 2);
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    window.send(&Request::History { network, chat, before: None, limit: 10 }).await;
    let lines = window.wait(|notice| match notice {
        Notice::History { lines, .. } => {
            Some(lines.into_iter().map(|line| line.text).filter(|text| !text.is_empty()))
        }
        _ => None,
    });
    assert_eq!(lines.await.collect::<Vec<_>>(), ["hello", "hi ben", "are you gone?"]);

    // Only the last search of a window has to have an answer.
    for (number, text) in [(1, "hello"), (2, "GONE")] {
        let query = Query { wanted: vec![Term::Text(text.to_owned())], ..Query::default() };
        window.send(&Request::Search { number, query, before: None, limit: 10 }).await;
    }
    let hits = window.wait(|notice| match notice {
        Notice::Found { number: 2, hits, next: None } => Some(hits),
        _ => None,
    });
    let hits = hits.await;
    assert_eq!(hits.len(), 1);
    assert_eq!((&*hits[0].chat, &*hits[0].line.text), ("#rust", "are you gone?"));

    window.send(&Request::Quit).await;
    server.expect("QUIT").await;
    timeout(LIMIT, background).await.unwrap().unwrap().unwrap();
    assert!(!paths(folder.path()).socket.exists());
}

#[tokio::test]
async fn a_lost_server_is_called_again() {
    let folder = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _background = start(&folder, Secrets::in_memory());
    let mut window = Window::open(&folder).await;
    let settings = settings(listener.local_addr().unwrap().port());
    window.send(&Request::AddNetwork { settings, password: None }).await;
    let mut server = Server::accept(&listener).await;
    server.welcome().await;
    drop(server);
    let reason = window.wait(|notice| match notice {
        Notice::Network { network } => match network.state {
            State::Waiting { reason, .. } => Some(reason),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(reason.await, "The server closed the connection");
    Server::accept(&listener).await.welcome().await;
}

#[tokio::test]
async fn a_new_password_is_stored_before_the_login_reads_it() {
    let folder = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let secrets = Secrets::in_memory();
    let _background = start(&folder, secrets.clone());
    let mut window = Window::open(&folder).await;
    let port = listener.local_addr().unwrap().port();
    let settings = NetworkSettings { account: Some("ada".to_owned()), ..settings(port) };
    let password = Password("secret".to_owned());
    window.send(&Request::AddNetwork { settings, password: Some(password.clone()) }).await;
    let mut server = Server::accept(&listener).await;
    server.send(":t CAP * LS :sasl\n:t CAP * ACK :sasl\n").await;
    server.expect("AUTHENTICATE PLAIN").await;
    assert_eq!(secrets.load(&Owner::login("Test")).await, Ok(Some(password)));
    let file = std::fs::read_to_string(paths(folder.path()).settings).unwrap();
    assert!(!file.contains("secret"), "{file}");
}

#[tokio::test]
async fn a_server_without_tls_is_not_trusted() {
    let folder = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let _background = start(&folder, Secrets::in_memory());
    let mut window = Window::open(&folder).await;
    let port = listener.local_addr().unwrap().port();
    let settings = NetworkSettings { tls: true, ..settings(port) };
    window.send(&Request::AddNetwork { settings, password: None }).await;
    let (stream, _) = timeout(LIMIT, listener.accept()).await.unwrap().unwrap();
    let (_reader, mut writer) = stream.into_split();
    writer.write_all(b":irc.test NOTICE * :Looking up your hostname\r\n").await.unwrap();
    let reason = window.wait(|notice| match notice {
        Notice::Network { network } => match network.state {
            State::Waiting { reason, .. } => Some(reason),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(reason.await, "The server does not speak TLS on this port");
}

#[tokio::test]
async fn only_the_user_reaches_the_socket_and_only_one_background_part_runs() {
    let folder = tempfile::tempdir().unwrap();
    let _background = start(&folder, Secrets::in_memory());
    let _window = Window::open(&folder).await;
    let socket = paths(folder.path()).socket;
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&socket), mode(socket.parent().unwrap())), (0o600, 0o700));
    let second = start(&folder, Secrets::in_memory()).await.unwrap();
    assert_eq!(second.unwrap_err().kind(), std::io::ErrorKind::AddrInUse);
}

#[tokio::test]
async fn a_socket_that_a_crash_left_behind_is_replaced() {
    let folder = tempfile::tempdir().unwrap();
    let socket = paths(folder.path()).socket;
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&socket).unwrap());
    let _background = start(&folder, Secrets::in_memory());
    Window::open(&folder).await;
}

#[tokio::test]
async fn broken_files_do_not_keep_the_user_from_chatting() {
    let folder = tempfile::tempdir().unwrap();
    let paths = paths(folder.path());
    for (path, text) in [(&paths.history, "no database"), (&paths.settings, "[[network]\n")] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text.repeat(100)).unwrap();
    }
    let _background = start(&folder, Secrets::in_memory());
    let mut window = Window::open(&folder).await;
    let line = window
        .wait(|notice| match notice {
            Notice::SettingsFile { mistake } => Some(mistake.unwrap().line),
            _ => None,
        })
        .await;
    assert_eq!(line, Some(1));
    let text = window
        .wait(|notice| match notice {
            Notice::Report { text, .. } => Some(text),
            _ => None,
        })
        .await;
    assert!(text.contains("history.damaged-"), "{text}");
    std::fs::write(&paths.settings, "# repaired\n").unwrap();
    let mistake = window
        .wait(|notice| match notice {
            Notice::SettingsFile { mistake } => Some(mistake),
            _ => None,
        })
        .await;
    assert_eq!(mistake, None);
}

#[tokio::test]
async fn a_deletion_leaves_nothing_and_ends_the_background_part() {
    let folder = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let secrets = Secrets::in_memory();
    let owners = [Owner::login("Old"), Owner::channel("Old", "#secret")];
    for owner in &owners {
        secrets.store(owner, Password("secret".to_owned())).await.unwrap();
    }
    let background = start(&folder, secrets.clone());
    let mut window = Window::open(&folder).await;
    let settings = settings(listener.local_addr().unwrap().port());
    window.send(&Request::AddNetwork { settings, password: None }).await;
    let mut server = Server::accept(&listener).await;
    server.welcome().await;
    let paths = paths(folder.path());
    assert!(paths.history.exists() && paths.settings.exists());

    window.send(&Request::DeleteEverything).await;
    server.expect("QUIT").await;
    timeout(LIMIT, background).await.unwrap().unwrap().unwrap();
    for path in [&paths.history, &paths.settings, &paths.good_settings] {
        assert!(!path.parent().unwrap().exists(), "{}", path.display());
    }
    for owner in &owners {
        assert_eq!(secrets.load(owner).await, Ok(None));
    }
}

#[tokio::test]
async fn a_line_that_is_too_long_does_not_close_the_window() {
    let folder = tempfile::tempdir().unwrap();
    let _background = start(&folder, Secrets::in_memory());
    let mut window = Window::open(&folder).await;
    let (network, chat) = ("Test".to_owned(), "#rust".to_owned());
    let text = "a".repeat(3 * 1024 * 1024);
    window.send(&Request::Say { network, chat, text, is_plain: true }).await;
    let is_problem = |notice| matches!(notice, Notice::Problem { .. }).then_some(());
    window.wait(is_problem).await;
    let settings = settings(1);
    window.send(&Request::AddNetwork { settings, password: None }).await;
    window.wait(|notice| matches!(notice, Notice::Network { .. }).then_some(())).await;
}

#[tokio::test]
async fn the_user_exports_the_history_and_then_deletes_it() {
    let folder = TempDir::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let running = start(&folder, Secrets::in_memory());
    let mut window = Window::open(&folder).await;
    let settings = settings(listener.local_addr().unwrap().port());
    window.send(&Request::AddNetwork { settings, password: None }).await;
    let mut server = Server::accept(&listener).await;
    server.welcome().await;
    server.send(":ben!b@t PRIVMSG #rust :one\n:ben!b@t PRIVMSG #rust :two\n").await;
    window.wait(|notice| text(notice).filter(|text| text == "two")).await;

    let extent = Extent { chat: Some("#rust".to_owned()), ..Extent::default() };
    window.send(&Request::Count { extent: extent.clone() }).await;
    let count = |notice| match notice {
        Notice::Counted { messages, .. } => Some(messages),
        _ => None,
    };
    assert_eq!(window.wait(count).await, 2);
    let done = |notice| match notice {
        Notice::Exported { messages, problem, .. } => Some((messages, problem)),
        _ => None,
    };
    let path = folder.path().join("export.txt");
    for (path, is_right) in [(path.clone(), true), (folder.path().join("nowhere/x"), false)] {
        let path = path.to_str().unwrap().to_owned();
        let (extent, format) = (extent.clone(), Format::Text);
        window.send(&Request::Export { extent, format, path }).await;
        let (messages, problem) = window.wait(done).await;
        assert_eq!((messages, problem.is_none()), if is_right { (2, true) } else { (0, false) });
    }
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(
        written.starts_with("#rust on Test\n") && written.ends_with("<ben> two\n"),
        "{written}"
    );
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let names = std::fs::read_dir(folder.path()).unwrap().flatten().map(|file| file.file_name());
    assert!(!names.into_iter().any(|name| name.to_string_lossy().contains("part")));

    window.send(&Request::Erase { extent }).await;
    let erased = window.wait(|notice| match notice {
        Notice::Erased { messages, .. } => Some(messages),
        _ => None,
    });
    assert_eq!(erased.await, Some(2));
    window.send(&Request::Quit).await;
    timeout(LIMIT, running).await.unwrap().unwrap().unwrap();
}
