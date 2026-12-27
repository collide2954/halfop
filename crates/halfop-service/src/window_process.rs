//! Follows the program of a window to its end. Only the kernel knows whether it crashed: a killed program cannot say
//! goodbye, and neither can one whose desktop is gone.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::time::Duration;

use rustix::ioctl::{Opcode, Updater, ioctl, opcode};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use tokio::net::UnixStream;
use tokio::time::{Instant, sleep};

/// How long and how often Halfop asks for the end. The kernel tells it after the parent of the program has taken note.
const LIMIT: Duration = Duration::from_secs(10);
const PAUSE: Duration = Duration::from_millis(100);

/// The signals that a program gets for its own mistakes. All others come from the user or from the system.
const CRASHES: [(i32, &str); 7] = [
    (4, "SIGILL"),
    (5, "SIGTRAP"),
    (6, "SIGABRT"),
    (7, "SIGBUS"),
    (8, "SIGFPE"),
    (11, "SIGSEGV"),
    (31, "SIGSYS"),
];

/// How a window ended by its own mistake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crash {
    pub process: u32,
    pub signal: &'static str,
}

/// The program at the other end of a connection.
#[derive(Debug)]
pub struct WindowProcess {
    number: u32,
    /// It stays with this program, even if another one gets its number.
    handle: OwnedFd,
    start: Instant,
}

impl WindowProcess {
    pub fn of(window: &UnixStream) -> Option<Self> {
        let number = window.peer_cred().ok()?.pid()?;
        Self::open(number)
            .inspect_err(
                |error| tracing::warn!(%error, "a crash of the window will not be noticed"),
            )
            .ok()
    }

    fn open(number: i32) -> io::Result<Self> {
        let pid = Pid::from_raw(number).ok_or(io::ErrorKind::InvalidInput)?;
        Ok(Self {
            number: pid.as_raw_pid().unsigned_abs(),
            handle: pidfd_open(pid, PidfdFlags::empty())?,
            start: Instant::now(),
        })
    }

    /// The time since its connection.
    pub fn age(&self) -> Duration {
        self.start.elapsed()
    }

    /// Waits for the end of the program. A window that goes on without its connection has not crashed.
    pub async fn crash(self) -> Option<Crash> {
        self.crash_within(LIMIT).await
    }

    async fn crash_within(self, limit: Duration) -> Option<Crash> {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            match status(&self.handle) {
                Ok(Some(status)) => {
                    return crash_signal(status)
                        .map(|signal| Crash { process: self.number, signal });
                }
                Ok(None) => sleep(PAUSE).await,
                Err(error) => {
                    // The kernel is older than 6.15.
                    tracing::warn!(%error, "the kernel does not tell how the window ended");
                    return None;
                }
            }
        }
        None
    }
}

/// The signal in the status of a process, if it stands for a crash.
fn crash_signal(status: i32) -> Option<&'static str> {
    let signal = status & 0x7f;
    CRASHES.iter().find(|(number, _)| *number == signal).map(|(_, name)| *name)
}

/// `struct pidfd_info` in `linux/pidfd.h`.
#[repr(C)]
#[derive(Debug, Default)]
struct Info {
    /// What the program wants to know, and then what the kernel has filled in.
    mask: u64,
    control_group: u64,
    numbers: [u32; 11],
    exit_code: i32,
}

/// The status of a process that has ended, as `wait` returns it.
fn status(process: impl AsFd) -> io::Result<Option<i32>> {
    const GET_INFO: Opcode = opcode::read_write::<Info>(0xff, 11);
    const EXIT: u64 = 1 << 3;
    let mut info = Info { mask: EXIT, ..Info::default() };
    #[expect(unsafe_code, reason = "rustix has no function for this request")]
    // SAFETY: The kernel reads and writes this structure for this request, and only as many bytes as the request names.
    let result = unsafe { ioctl(process, Updater::<GET_INFO, Info>::new(&mut info)) };
    match result {
        // The process has ended, and nobody has asked for its status yet.
        Err(rustix::io::Errno::SRCH) => Ok(None),
        Err(error) => Err(error.into()),
        Ok(()) => Ok((info.mask & EXIT != 0).then_some(info.exit_code)),
    }
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use tokio::process::Command;

    use super::*;

    /// Runs a script to its end. The memory of a crash does not go to the disk.
    async fn end_of(script: &str) -> Option<&'static str> {
        let script = format!("ulimit -c 0; read -r line; {script}");
        let mut program =
            Command::new("sh").args(["-c", &script]).stdin(Stdio::piped()).spawn().ok()?;
        let process = WindowProcess::open(i32::try_from(program.id()?).ok()?).ok()?;
        assert_eq!(status(&process.handle).ok()?, None, "it still runs");
        drop(program.stdin.take());
        let (crash, _) = tokio::join!(process.crash(), program.wait());
        crash.map(|crash| crash.signal)
    }

    #[test]
    fn the_structure_has_the_size_that_the_kernel_knows() {
        assert_eq!(size_of::<Info>(), 64);
        assert_eq!(std::mem::offset_of!(Info, exit_code), 60);
    }

    #[tokio::test]
    async fn only_a_mistake_of_the_program_is_a_crash() {
        for signal in ["ILL", "TRAP", "ABRT", "BUS", "FPE", "SEGV", "SYS"] {
            let crash = end_of(&format!("kill -{signal} $$")).await;
            assert_eq!(crash, Some(format!("SIG{signal}").as_str()));
        }
        // The user closes the window, the desktop goes away, the session ends, and somebody stops the program by force.
        for end in
            ["exit 0", "exit 1", "kill -HUP $$", "kill -TERM $$", "kill -INT $$", "kill -KILL $$"]
        {
            assert_eq!(end_of(end).await, None, "{end}");
        }
    }

    #[tokio::test]
    async fn a_program_that_goes_on_has_not_crashed() {
        let process = WindowProcess::open(i32::try_from(std::process::id()).unwrap()).unwrap();
        assert_eq!(process.crash_within(PAUSE * 3).await, None);
    }
}
