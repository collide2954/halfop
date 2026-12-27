//! Splits the bytes of a connection into lines.

/// A line can be 8191 bytes of tags and 512 bytes of text. Some servers allow longer text.
const LIMIT: usize = 32 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Lines {
    bytes: Vec<u8>,
    /// The start of the current line was too long, so its rest goes away too.
    is_too_long: bool,
}

impl Lines {
    pub fn push(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// The next complete line. Text that is not UTF-8 is read as Windows-1252, as older clients write it.
    pub fn next_line(&mut self) -> Option<String> {
        loop {
            let Some(end) = self.bytes.iter().position(|byte| *byte == b'\n') else {
                if self.bytes.len() > LIMIT {
                    self.bytes.clear();
                    self.is_too_long = true;
                }
                return None;
            };
            let line: Vec<u8> = self.bytes.drain(..=end).collect();
            if std::mem::take(&mut self.is_too_long) || line.len() > LIMIT {
                continue;
            }
            let line = line.trim_ascii_end();
            if line.is_empty() {
                continue;
            }
            return Some(match std::str::from_utf8(line) {
                Ok(text) => text.to_owned(),
                Err(_) => line.iter().map(|byte| windows_1252(*byte)).collect(),
            });
        }
    }
}

fn windows_1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(lines: &mut Lines) -> Vec<String> {
        std::iter::from_fn(|| lines.next_line()).collect()
    }

    #[test]
    fn a_line_can_arrive_in_parts() {
        let mut lines = Lines::default();
        lines.push(b"PING :a\r\nPI");
        assert_eq!(all(&mut lines), ["PING :a"]);
        lines.push(b"NG :b\n\r\n\nPING :c\r\n");
        assert_eq!(all(&mut lines), ["PING :b", "PING :c"]);
    }

    #[test]
    fn old_text_is_readable() {
        let mut lines = Lines::default();
        lines.push(b"caf\xe9 \x80\ncaf\xc3\xa9\n");
        assert_eq!(all(&mut lines), ["café €", "café"]);
    }

    #[test]
    fn a_line_without_an_end_does_not_fill_the_memory() {
        let mut lines = Lines::default();
        for _ in 0..100 {
            lines.push(&[b'x'; 1024]);
            assert_eq!(lines.next_line(), None);
        }
        assert!(lines.bytes.len() <= LIMIT + 1024);
        lines.push(b"rest\nPING :a\n");
        assert_eq!(all(&mut lines), ["PING :a"]);
    }
}
