//! Keeps the lists of all channels of the servers in files, because a server sends such a list slowly.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use halfop_link::{ListedChannel, decode, encode};

#[derive(Debug)]
pub struct ChannelLists {
    folder: PathBuf,
}

impl ChannelLists {
    pub const fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// The list of a server, with the time when it came in seconds since 1970.
    ///
    /// A damaged file is no list, so the server is asked again.
    pub fn read(&self, host: &str) -> Option<(i64, Vec<ListedChannel>)> {
        let mut lines = BufReader::new(File::open(self.path(host)).ok()?).lines();
        let time = lines.next()?.ok()?.parse().ok()?;
        let channels =
            lines.map(|line| decode(&line.ok()?).ok()).collect::<Option<Vec<ListedChannel>>>()?;
        Some((time, channels))
    }

    pub fn write(&self, host: &str, time: i64, channels: &[ListedChannel]) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let path = self.path(host);
        // Another program never sees half a list.
        let new = path.with_extension("new");
        let mut file = BufWriter::new(File::create(&new)?);
        writeln!(file, "{time}")?;
        for channel in channels {
            file.write_all(encode(channel)?.as_bytes())?;
        }
        file.into_inner().map_err(io::IntoInnerError::into_error)?.sync_all()?;
        fs::rename(new, path)
    }

    /// A setting can have any text as a server, so other signs than those of a server become numbers.
    fn path(&self, host: &str) -> PathBuf {
        use std::fmt::Write as _;
        let mut name = String::new();
        for byte in host.to_ascii_lowercase().bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-') {
                name.push(byte.into());
            } else {
                // Writing to a text cannot fail.
                let _ = write!(name, "%{byte:02x}");
            }
        }
        Path::new(&self.folder).join(format!("{name}.list"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(name: &str) -> ListedChannel {
        ListedChannel { name: name.to_owned(), members: 7, topic: "a \"topic\"".to_owned() }
    }

    #[test]
    fn a_list_comes_back_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let lists = ChannelLists::new(folder.path().join("channels"));
        assert_eq!(lists.read("irc.test"), None);
        let channels = [channel("#rust"), channel("#gtk")];
        lists.write("irc.test", 5, &channels).unwrap();
        assert_eq!(lists.read("IRC.Test"), Some((5, channels.to_vec())));
        lists.write("irc.test", 6, &[]).unwrap();
        assert_eq!(lists.read("irc.test"), Some((6, Vec::new())));
        assert_eq!(fs::read_dir(folder.path().join("channels")).unwrap().count(), 1);
    }

    #[test]
    fn a_damaged_file_is_no_list() {
        let folder = tempfile::tempdir().unwrap();
        let lists = ChannelLists::new(folder.path().to_owned());
        for text in ["", "now\n", "5\n{\"name\":\"#rust\"", "5\n\n"] {
            fs::write(folder.path().join("irc.test.list"), text).unwrap();
            assert_eq!(lists.read("irc.test"), None, "{text}");
        }
    }

    #[test]
    fn each_server_has_its_file_in_the_folder() {
        let lists = ChannelLists::new(PathBuf::from("/lists"));
        for (host, path) in [
            ("irc.libera.chat", "/lists/irc.libera.chat.list"),
            ("2001:db8::1", "/lists/2001%3adb8%3a%3a1.list"),
            ("../../a", "/lists/..%2f..%2fa.list"),
            ("", "/lists/.list"),
        ] {
            assert_eq!(lists.path(host), Path::new(path));
        }
    }
}
