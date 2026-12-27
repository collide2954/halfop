use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A server ends the connection of a client that sends too fast.
const BURST: u32 = 5;
const PAUSE: Duration = Duration::from_secs(2);

/// Lines that wait for the limit of the server.
#[derive(Clone, Debug)]
pub(crate) struct Outbox {
    lines: VecDeque<String>,
    /// The number of lines that can go out at once.
    free: u32,
    /// When the last free place came back.
    filled: Option<Instant>,
}

impl Default for Outbox {
    fn default() -> Self {
        Self { lines: VecDeque::new(), free: BURST, filled: None }
    }
}

impl Outbox {
    pub fn push(&mut self, line: String) {
        self.lines.push_back(line);
    }

    /// The next line that can go out now.
    pub fn pop(&mut self, now: Instant) -> Option<String> {
        let mut filled = *self.filled.get_or_insert(now);
        while self.free < BURST && now.duration_since(filled) >= PAUSE {
            filled += PAUSE;
            self.free += 1;
        }
        if self.free == BURST {
            filled = now;
        }
        self.filled = Some(filled);
        if self.free == 0 {
            return None;
        }
        let line = self.lines.pop_front()?;
        self.free -= 1;
        Some(line)
    }

    /// When the next line can go out, if one waits.
    pub fn next(&self) -> Option<Instant> {
        if self.lines.is_empty() { None } else { self.filled.map(|filled| filled + PAUSE) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_lines_go_out_at_once_and_the_rest_waits() {
        let start = Instant::now();
        let mut outbox = Outbox::default();
        for line in 0..8 {
            outbox.push(line.to_string());
        }
        let at = |outbox: &mut Outbox, seconds| {
            let now = start + Duration::from_secs(seconds);
            std::iter::from_fn(|| outbox.pop(now)).collect::<Vec<_>>()
        };
        assert_eq!(at(&mut outbox, 0), ["0", "1", "2", "3", "4"]);
        assert_eq!(outbox.next(), Some(start + PAUSE));
        assert_eq!(at(&mut outbox, 1), Vec::<String>::new());
        assert_eq!(at(&mut outbox, 2), ["5"]);
        assert_eq!(at(&mut outbox, 7), ["6", "7"]);
        assert_eq!(outbox.next(), None);
    }

    #[test]
    fn a_long_pause_gives_no_more_than_one_burst() {
        let start = Instant::now();
        let mut outbox = Outbox::default();
        outbox.push("first".to_owned());
        assert!(outbox.pop(start).is_some());
        let later = start + Duration::from_secs(3600);
        for line in 0..9 {
            outbox.push(line.to_string());
        }
        assert_eq!(std::iter::from_fn(|| outbox.pop(later)).count(), 5);
    }
}
