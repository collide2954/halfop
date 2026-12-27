//! A short report after a crash, which a person can read and pass on.
//!
//! It never has a message, a nick, a channel or a host. The text of a panic can have all of them, so it is in the report
//! only when it stands in the code in the same words.

use std::backtrace::Backtrace;
use std::fmt::{self, Display, Formatter};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, IsTerminal as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::panic::PanicHookInfo;
use std::path::PathBuf;

use jiff::Timestamp;

/// The number of reports that stay.
const KEPT: usize = 5;
/// The callers further away say nothing about the mistake.
const MOST_FUNCTIONS: usize = 40;

/// The program that crashed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Window,
    Background,
}

impl Part {
    /// The name of the program in the name of a file.
    const fn key(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Background => "background",
        }
    }
}

impl Display for Part {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Window => "The window",
            Self::Background => "The background part",
        })
    }
}

/// Writes a report at each panic, and ends the program. `libraries` has their names and versions.
///
/// A panic in a thread ends the program too. It would go on without this part otherwise, and nobody would notice.
pub fn watch(part: Part, libraries: String) {
    std::panic::set_hook(Box::new(move |info| {
        let mut text = heading(part);
        if !libraries.is_empty() {
            text.push_str(&libraries);
            text.push('\n');
        }
        text.push_str(&describe(info, &Backtrace::force_capture().to_string()));
        // The journal of the system gets no private data either. Only a developer sees the whole text.
        if io::stderr().is_terminal() {
            eprintln!("{info}");
        }
        eprint!("{text}");
        if let Some(reports) = Reports::of_user()
            && let Err(error) = reports.add(part, std::process::id(), &text)
        {
            eprintln!("The report was not saved: {error}");
        }
        std::process::abort();
    }));
}

/// The name of the system, such as "Fedora Linux 45 (Silverblue)".
pub fn system() -> String {
    let text = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = text.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="));
    name.map_or_else(|| "Linux".to_owned(), |name| name.trim_matches(['"', '\'']).to_owned())
}

/// The version of Halfop and of the system.
pub fn versions() -> String {
    format!("Halfop {} on {}", env!("CARGO_PKG_VERSION"), system())
}

/// Tests the report in a real program. The release has no such way.
///
/// # Panics
///
/// If `HALFOP_PANIC` has a text, which then plays the private data.
#[cfg(debug_assertions)]
pub fn panic_for_test() {
    if let Ok(text) = std::env::var("HALFOP_PANIC") {
        panic!("a test wants this: {text}");
    }
}

/// The reports in the state folder, which only the user can read.
#[derive(Clone, Debug)]
pub struct Reports {
    folder: PathBuf,
}

impl Reports {
    pub fn of_user() -> Option<Self> {
        let given = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        let state = given.filter(|path| path.is_absolute());
        let state = state.or_else(|| Some(std::env::home_dir()?.join(".local/state")))?;
        Some(Self::in_folder(state.join("halfop/crashes")))
    }

    pub const fn in_folder(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// The texts of all reports, with the newest one first.
    pub fn read(&self) -> Vec<String> {
        let names = self.names().into_iter().rev();
        names.filter_map(|name| fs::read_to_string(self.folder.join(name)).ok()).collect()
    }

    /// Notes the crash of another process, which wrote no report itself.
    pub fn add_signal(&self, part: Part, process: u32, signal: &str) -> io::Result<()> {
        let end = format!("-{}-{process}.txt", part.key());
        if self.names().iter().any(|name| name.ends_with(&end)) {
            return Ok(());
        }
        self.add(part, process, &format!("{}Reason: the signal {signal}\n", heading(part)))
    }

    fn add(&self, part: Part, process: u32, text: &str) -> io::Result<()> {
        DirBuilder::new().recursive(true).mode(0o700).create(&self.folder)?;
        let time = Timestamp::now().strftime("%Y%m%dT%H%M%SZ");
        let path = self.folder.join(format!("{time}-{}-{process}.txt", part.key()));
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
        file.write_all(text.as_bytes())?;
        let names = self.names();
        for name in names.iter().take(names.len().saturating_sub(KEPT)) {
            fs::remove_file(self.folder.join(name))?;
        }
        Ok(())
    }

    /// The names of the files. They start with the time, so the oldest one comes first.
    fn names(&self) -> Vec<String> {
        let files = fs::read_dir(&self.folder).into_iter().flatten().flatten();
        let names = files.filter_map(|file| file.file_name().into_string().ok());
        let mut names: Vec<_> = names.filter(|name| name.strip_suffix(".txt").is_some()).collect();
        names.sort_unstable();
        names
    }
}

/// The first lines of a report. The time is in UTC, because a time zone would say where the user is.
fn heading(part: Part) -> String {
    let time = Timestamp::now().strftime("%Y-%m-%d at %H:%M UTC");
    format!("{part} crashed on {time}\n{}\n", versions())
}

fn describe(info: &PanicHookInfo<'_>, stack: &str) -> String {
    let place = info.location().map_or_else(String::new, |place| {
        format!("Place: {}:{}\n", short_path(place.file()), place.line())
    });
    // A text with data in it is a `String`.
    let reason = info.payload().downcast_ref::<&'static str>();
    let reason = reason.unwrap_or(&"not here, because it can have private data");
    let mut text = format!("{place}Reason: {reason}\nFunctions:\n");
    for name in functions(stack) {
        text.push_str("  ");
        text.push_str(&name);
        text.push('\n');
    }
    text
}

/// The path of a source file from its crate on. The rest can have the name of the user who built the program.
fn short_path(path: &str) -> &str {
    let Some(end) = path.rfind("/src/") else {
        return if path.starts_with('/') { path.rsplit('/').next().unwrap_or(path) } else { path };
    };
    path[..end].rfind('/').map_or(path, |start| &path[start + 1..])
}

/// The names of the functions in a stack, from the one with the mistake to the start of the program or thread.
fn functions(stack: &str) -> Vec<String> {
    let is_start = |name: &&str| name.contains("__rust_begin_short_backtrace");
    let names = stack.lines().filter_map(|line| {
        let (number, name) = line.trim_start().split_once(": ")?;
        number.parse::<u32>().is_ok().then_some(name)
    });
    let names: Vec<_> = names.take_while(|name| !is_start(name)).collect();
    // These work on the panic itself.
    let is_panic = |name: &&str| {
        ["panicking::", "rust_begin_unwind", "unwrap_failed", "expect_failed"]
            .iter()
            .any(|part| name.contains(part))
    };
    let first = names.iter().rposition(is_panic).map_or(0, |last| last + 1);
    names[first..].iter().take(MOST_FUNCTIONS).map(|name| without_types(name)).collect()
}

/// A name without the types that a generic function is made for. They can fill many lines and say little.
fn without_types(name: &str) -> String {
    // The type of a method stands in brackets at the start of its name, and stays.
    match name.strip_prefix('<').and_then(|rest| rest.split_at_checked(end_of_types(rest)?)) {
        Some((owner, rest)) => format!("<{}{}", cut_types(owner), cut_types(rest)),
        None => cut_types(name),
    }
}

/// The place of the bracket that closes one before the text.
fn end_of_types(text: &str) -> Option<usize> {
    let mut depth = 0_u32;
    let mut last = ' ';
    for (place, letter) in text.char_indices() {
        match letter {
            '<' => depth += 1,
            // An arrow before the result of a function has the same sign.
            '>' if last == '-' => {}
            '>' if depth == 0 => return Some(place),
            '>' => depth -= 1,
            _ => {}
        }
        last = letter;
    }
    None
}

fn cut_types(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some((start, types)) = rest.split_once('<') {
        let Some(end) = end_of_types(types) else { break };
        result.push_str(start.strip_suffix("::").unwrap_or(start));
        rest = &types[end + 1..];
    }
    result + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_has_no_folder_of_a_person() {
        for (path, expected) in [
            ("crates/halfop-window/src/window.rs", "halfop-window/src/window.rs"),
            (
                "/home/ada/.cargo/registry/src/index-1/gtk4-0.11.5/src/auto/label.rs",
                "gtk4-0.11.5/src/auto/label.rs",
            ),
            ("/rustc/abc/library/core/src/option.rs", "core/src/option.rs"),
            ("/home/ada/build.rs", "build.rs"),
            ("tests/panic.rs", "tests/panic.rs"),
        ] {
            assert_eq!(short_path(path), expected);
        }
    }

    #[test]
    fn a_name_has_no_types_of_its_users() {
        for (name, expected) in [
            ("halfop::main", "halfop::main"),
            ("block_on<core::pin::Pin<alloc::boxed::Box<()>>>", "block_on"),
            ("tokio::runtime::enter::<(), <a::B>::c::{closure#0}>", "tokio::runtime::enter"),
            ("<a::Task<b::C, d::E>>::poll::<f::G>", "<a::Task>::poll"),
            (
                "<fn() -> a::Code<()> as b::Once<()>>::call_once",
                "<fn() -> a::Code as b::Once>::call_once",
            ),
            ("a::connect::<(), b::C>::{closure#0}", "a::connect::{closure#0}"),
        ] {
            assert_eq!(without_types(name), expected);
        }
    }

    #[test]
    fn a_stack_starts_at_the_mistake() {
        let stack = "   0: std::backtrace::Backtrace::force_capture\n\
                     \x20  1: std::panicking::panic_with_hook\n\
                     \x20            at /rustc/abc/library/std/src/panicking.rs:833:13\n\
                     \x20  2: core::option::unwrap_failed\n\
                     \x20  3: halfop::window::Window::build\n\
                     \x20            at /home/ada/halfop/window.rs:10:5\n\
                     \x20  4: g_signal_emit\n\
                     \x20  5: halfop::main\n\
                     \x20  6: std::sys::backtrace::__rust_begin_short_backtrace\n\
                     \x20  7: main\n";
        assert_eq!(
            functions(stack),
            ["halfop::window::Window::build", "g_signal_emit", "halfop::main"]
        );
        assert!(functions("").is_empty() && functions("disabled backtrace").is_empty());
    }
}
