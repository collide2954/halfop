//! Counts, exports and deletes a part of the history.

use std::io::{self, Write};
use std::time::Duration;

use halfop_link::{Extent, Format, Kind, Line, decode, encode};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rusqlite::{Connection, Result, params};
use serde::Serialize;

use super::{ChatId, LINE, Store, delete_backups, failure, read_line};
use crate::notifications::plain;

/// The lines that one step of a deletion handles. A step takes some milliseconds.
const LINES: i64 = 500;
/// The pages of the file that one step gives back to the disk, and those that it writes for the search.
const PAGES: i64 = 64;
const INDEX_PAGES: i64 = 8;
/// The search gets a new index if less than this part of the lines stays. Cleaning the old one reads all of it, and would
/// hardly write anything, so a step could not end in time.
const REST: i64 = 10;

/// What is in a part of the history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Count {
    pub messages: u64,
    /// The saved ones of them, which a deletion leaves alone.
    pub saved: u64,
}

/// What one step of a deletion did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gone {
    /// All lines, such as those about people who join.
    pub lines: u64,
    pub messages: u64,
}

/// A chat with the name of its network.
struct Place {
    id: i64,
    network: String,
    name: String,
}

/// Lets the file get smaller. An older file has to be written once more for this.
pub fn allow_shrinking(database: &Connection) -> Result<()> {
    const INCREMENTAL: i64 = 2;
    let mode: i64 = database.pragma_query_value(None, "auto_vacuum", |row| row.get(0))?;
    if mode != INCREMENTAL {
        database.pragma_update(None, "auto_vacuum", INCREMENTAL)?;
        if let Err(error) = database.execute_batch("VACUUM") {
            // It is no reason to do without the history, and the next start tries it again.
            tracing::warn!(%error, "the history cannot get smaller");
        }
    }
    Ok(())
}

impl Store {
    /// The network and the name of each chat that has messages, also if it is closed or its network is gone.
    pub fn chats_with_messages(&self) -> Result<Vec<(String, String)>> {
        self.database
            .prepare_cached(
                "SELECT network.name, chat.name FROM chat JOIN network ON network.id = chat.network
                 WHERE chat.name <> '' AND EXISTS (SELECT 1 FROM line WHERE line.chat = chat.id)
                 ORDER BY network.id, NOT is_channel, chat.folded",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    fn places(&self, extent: &Extent) -> Result<Vec<Place>> {
        self.database
            .prepare_cached(
                "SELECT chat.id, network.name, chat.name FROM chat
                 JOIN network ON network.id = chat.network
                 WHERE (?1 IS NULL OR network.name = ?1) AND (?2 IS NULL OR chat.name = ?2)
                 ORDER BY network.id, NOT is_channel, chat.folded",
            )?
            .query_map(params![extent.network, extent.chat], |row| {
                Ok(Place { id: row.get(0)?, network: row.get(1)?, name: row.get(2)? })
            })?
            .collect()
    }

    pub fn count(&self, extent: &Extent) -> Result<Count> {
        let mut all = Count::default();
        let (start, end) = limits(extent);
        for place in self.places(extent)? {
            let (messages, saved): (i64, i64) = self
                .database
                .prepare_cached(
                    "SELECT count(*), count(saved.line) FROM line
                     LEFT JOIN saved ON saved.line = line.id
                     WHERE chat = ?1 AND time >= ?2 AND time < ?3 AND kind IN (0, 1, 2, 11, 12)",
                )?
                .query_row([place.id, start, end], |row| Ok((row.get(0)?, row.get(1)?)))?;
            all.messages += messages.unsigned_abs();
            all.saved += saved.unsigned_abs();
        }
        Ok(all)
    }

    /// The bytes on the disk that the history needs.
    pub fn size(&self) -> Result<u64> {
        let number =
            |name| self.database.pragma_query_value(None, name, |row| row.get::<_, i64>(0));
        let pages = number("page_count")? - number("freelist_count")?;
        Ok((pages * number("page_size")?).unsigned_abs())
    }

    /// Writes down that a part of the history goes, so that this ends also after a restart. From now on, the server cannot
    /// bring the messages back. They are older than `now` in any case.
    pub fn start_deletion(&self, extent: &Extent, now: i64) -> Result<i64> {
        self.together(|database| {
            // A server could also send what came before a deleted part.
            if extent.start.is_none() {
                let until = extent.end.map_or(now, |end| end.min(now));
                for place in self.places(extent)? {
                    database
                        .prepare_cached(
                            "UPDATE chat SET deleted_until = max(deleted_until, ?2) WHERE id = ?1",
                        )?
                        .execute([place.id, until])?;
                }
            }
            let text = encode(extent).map_err(failure)?;
            database.execute("INSERT INTO deletion (extent) VALUES (?1)", [text])?;
            Ok(database.last_insert_rowid())
        })
    }

    /// The deletions that have not ended.
    pub fn deletions(&self) -> Result<Vec<(i64, Extent)>> {
        self.database
            .prepare("SELECT id, extent FROM deletion ORDER BY id")?
            .query_map([], |row| {
                let extent: String = row.get(1)?;
                Ok((row.get(0)?, decode(&extent).map_err(failure)?))
            })?
            .collect()
    }

    pub fn end_deletion(&self, deletion: i64) -> Result<()> {
        self.database.execute("DELETE FROM deletion WHERE id = ?1", [deletion]).map(drop)
    }

    /// Empties the index of the search before a deletion that takes nearly all lines.
    pub fn prepare_deletion(&self, deletion: i64, extent: &Extent) -> Result<()> {
        let (start, end) = limits(extent);
        let mut gone = 0;
        for place in self.places(extent)? {
            gone += self
                .database
                .prepare_cached(
                    "SELECT count(*) FROM line WHERE chat = ?1 AND time >= ?2 AND time < ?3",
                )?
                .query_row([place.id, start, end], |row| row.get::<_, i64>(0))?;
        }
        let all: i64 =
            self.database.query_row("SELECT count(*) FROM line", [], |row| row.get(0))?;
        if gone == 0 || (all - gone) * REST >= all {
            return Ok(());
        }
        // The old pages leave the file at the end, so nobody has to overwrite them now.
        self.database.pragma_update(None, "secure_delete", false)?;
        let result = self.together(|database| {
            database.execute("INSERT INTO search (search) VALUES ('delete-all')", [])?;
            database.execute(
                "UPDATE deletion SET indexed = (SELECT max(id) + 1 FROM line) WHERE id = ?1",
                [deletion],
            )?;
            Ok(())
        });
        self.database.pragma_update(None, "secure_delete", true)?;
        result
    }

    /// Deletes some lines. A saved message stays, and so does one that is on its way to the server. Without any line, the
    /// rest is done.
    pub fn delete_some(&self, extent: &Extent) -> Result<Gone> {
        let (start, end) = limits(extent);
        for place in self.places(extent)? {
            let mut statement = self.database.prepare_cached(
                "DELETE FROM line WHERE id IN (
                     SELECT id FROM line WHERE chat = ?1 AND time >= ?2 AND time < ?3
                     AND delivery <> 1 AND id NOT IN (SELECT line FROM saved) LIMIT ?4
                 ) RETURNING kind IN (0, 1, 2, 11, 12)",
            )?;
            let mut gone = Gone::default();
            let mut rows = statement.query([place.id, start, end, LINES])?;
            while let Some(row) = rows.next()? {
                gone.lines += 1;
                gone.messages += u64::from(row.get::<_, bool>(0)?);
            }
            if gone.lines > 0 {
                return Ok(gone);
            }
        }
        Ok(Gone::default())
    }

    /// Adds some of the remaining lines to a new index of the search, the newest ones first. Returns whether there are
    /// more.
    pub fn index_some(&self, deletion: i64) -> Result<bool> {
        self.together(|database| {
            let below: Option<i64> = database
                .prepare_cached("SELECT indexed FROM deletion WHERE id = ?1")?
                .query_row([deletion], |row| row.get(0))?;
            let Some(below) = below else { return Ok(false) };
            let first: Option<i64> = database
                .prepare_cached(
                    "SELECT min(id) FROM (SELECT id FROM line WHERE id < ?1 ORDER BY id DESC LIMIT ?2)",
                )?
                .query_row([below, LINES], |row| row.get(0))?;
            if let Some(first) = first {
                // A line that has changed since the start is there already.
                database
                    .prepare_cached(
                        "INSERT OR REPLACE INTO search
                         (rowid, chat, nick, month, link, mention, text)
                         SELECT * FROM searchable WHERE id >= ?1 AND id < ?2",
                    )?
                    .execute([first, below])?;
            }
            database
                .prepare_cached("UPDATE deletion SET indexed = ?2 WHERE id = ?1")?
                .execute([Some(deletion), first])?;
            Ok(first.is_some())
        })
    }

    /// Forgets the names that nothing needs any longer. These are the closed private chats without messages, and the
    /// networks without any, except for `known`.
    pub fn forget_names(&self, known: &[&str]) -> Result<()> {
        self.database.execute(
            "DELETE FROM chat WHERE NOT is_open AND NOT is_channel AND name <> ''
             AND NOT EXISTS (SELECT 1 FROM line WHERE line.chat = chat.id)",
            [],
        )?;
        let all = self
            .database
            .prepare_cached("SELECT name FROM network")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<String>>>()?;
        for name in all.iter().filter(|name| !known.contains(&name.as_str())) {
            if self.messages(name)? == 0 {
                self.delete_network(name)?;
            }
        }
        Ok(())
    }

    /// Whether the user deleted the messages of this time.
    pub fn is_deleted(&self, chat: ChatId, time: i64) -> Result<bool> {
        self.database
            .prepare_cached("SELECT deleted_until > ?2 FROM chat WHERE id = ?1")?
            .query_row([chat.0, time], |row| row.get(0))
    }

    /// Removes a part of what a deletion left behind in the file, and returns whether there is more. The first step takes
    /// the backups too.
    pub fn clean_some(&self, is_first: bool) -> Result<bool> {
        if is_first && let Some(path) = &self.path {
            delete_backups(path, Duration::ZERO);
        }
        // The index of the search still knows which letters the deleted lines had.
        let before = self.database.total_changes();
        let pages = if is_first { -INDEX_PAGES } else { INDEX_PAGES };
        self.database
            .prepare_cached("INSERT INTO search (search, rank) VALUES ('merge', ?1)")?
            .execute([pages])?;
        // One change is the command itself.
        if self.database.total_changes() - before > 1 {
            return Ok(true);
        }
        let free: i64 =
            self.database.pragma_query_value(None, "freelist_count", |row| row.get(0))?;
        if free > 0 {
            // Each row stands for one page that is gone.
            let command = format!("PRAGMA incremental_vacuum({PAGES})");
            let mut statement = self.database.prepare_cached(&command)?;
            let mut rows = statement.query([])?;
            while rows.next()?.is_some() {}
        }
        if free > PAGES {
            return Ok(true);
        }
        // The old pages are in the journal, too.
        self.database.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
        Ok(false)
    }
}

fn limits(extent: &Extent) -> (i64, i64) {
    (extent.start.unwrap_or(i64::MIN), extent.end.unwrap_or(i64::MAX))
}

/// A line of an exported history. The names of these fields never change, because programs of the user read them.
#[derive(Serialize)]
struct Exported<'a> {
    network: &'a str,
    chat: &'a str,
    time: String,
    kind: &'static str,
    nick: &'a str,
    account: Option<&'a str>,
    /// The person who had to leave or whose message is gone, or the one who did it.
    who: Option<&'a str>,
    /// The text with the signs for bold letters and colors.
    text: &'a str,
    own: bool,
    mention: bool,
    /// The ID that the server gave the message.
    id: Option<&'a str>,
    /// The note of a saved message.
    note: Option<&'a str>,
}

/// Writes a part of the history, chat by chat, and returns the number of its messages.
pub fn export(
    store: &Store,
    extent: &Extent,
    format: Format,
    zone: &TimeZone,
    out: &mut impl Write,
) -> io::Result<u64> {
    let (start, end) = limits(extent);
    let mut messages = 0;
    let mut is_first = true;
    for place in store.places(extent).map_err(io::Error::other)? {
        let mut statement = store
            .database
            .prepare_cached(&format!(
                "SELECT {LINE}, account, message FROM line
                 WHERE chat = ?1 AND time >= ?2 AND time < ?3 ORDER BY time, id"
            ))
            .map_err(io::Error::other)?;
        let mut rows = statement.query([place.id, start, end]).map_err(io::Error::other)?;
        let mut has_title = false;
        while let Some(row) = rows.next().map_err(io::Error::other)? {
            let line = read_line(row).map_err(io::Error::other)?;
            messages += u64::from(is_message(&line.kind));
            match format {
                Format::Json => {
                    let account: Option<String> = row.get("account").map_err(io::Error::other)?;
                    let id: Option<String> = row.get("message").map_err(io::Error::other)?;
                    let line = exported(&place, &line, account.as_deref(), id.as_deref());
                    out.write_all(if is_first { b"[\n" } else { b",\n" })?;
                    out.write_all(encode(&line)?.trim_end().as_bytes())?;
                }
                Format::Text => {
                    let Some(text) = readable(&line) else { continue };
                    if !std::mem::replace(&mut has_title, true) {
                        let gap = if is_first { "" } else { "\n" };
                        let name = if place.name.is_empty() { "Server" } else { &place.name };
                        writeln!(out, "{gap}{name} on {}\n", place.network)?;
                    }
                    let time = time(line.time).to_zoned_datetime(zone.clone());
                    writeln!(out, "{}  {text}", time.strftime("%Y-%m-%d %H:%M:%S"))?;
                }
            }
            is_first = false;
        }
    }
    if format == Format::Json {
        out.write_all(if is_first { b"[]\n" } else { b"\n]\n" })?;
    }
    Ok(messages)
}

const fn is_message(kind: &Kind) -> bool {
    kind.is_text() || matches!(kind, Kind::Service)
}

fn time(milliseconds: i64) -> Timestamp {
    Timestamp::from_millisecond(milliseconds).unwrap_or_default()
}

fn exported<'a>(
    place: &'a Place,
    line: &'a Line,
    account: Option<&'a str>,
    id: Option<&'a str>,
) -> Exported<'a> {
    let (kind, who) = match &line.kind {
        Kind::Message => ("message", None),
        Kind::Action => ("action", None),
        Kind::Notice => ("notice", None),
        Kind::Join => ("join", None),
        Kind::Leave => ("leave", None),
        Kind::Quit => ("quit", None),
        Kind::Nick => ("nick", None),
        Kind::Kick { who } => ("kick", Some(who.as_str())),
        Kind::Mode => ("mode", None),
        Kind::Topic => ("topic", None),
        Kind::Server => ("server", None),
        Kind::Service => ("service", None),
        Kind::File => ("file", None),
        Kind::Deleted { by } => ("deleted", Some(by.as_str())),
        Kind::Absence { .. } => ("absence", None),
    };
    Exported {
        network: &place.network,
        chat: &place.name,
        time: time(line.time).to_string(),
        kind,
        nick: &line.nick,
        account,
        who,
        text: &line.text,
        own: line.is_own,
        mention: line.is_mention,
        id,
        note: line.note.as_deref(),
    }
}

/// A line for people. Those about people who come and go stay out, because a large channel has more of them than messages.
fn readable(line: &Line) -> Option<String> {
    let (nick, text) = (&line.nick, plain(&line.text));
    let shown = match &line.kind {
        Kind::Message | Kind::Service => format!("<{nick}> {text}"),
        Kind::Action => format!("* {nick} {text}"),
        Kind::Notice => format!("-{nick}- {text}"),
        Kind::Nick => format!("{nick} is now {text}"),
        Kind::Kick { who } if text.is_empty() => format!("{nick} removed {who}"),
        Kind::Kick { who } => format!("{nick} removed {who}: {text}"),
        Kind::Topic if text.is_empty() => format!("{nick} removed the topic"),
        Kind::Topic => format!("{nick} changed the topic: {text}"),
        Kind::Server => text,
        Kind::File => format!("{nick} offered the file {text}"),
        Kind::Deleted { by } => format!("{by} deleted a message of {nick}"),
        Kind::Join | Kind::Leave | Kind::Quit | Kind::Mode | Kind::Absence { .. } => return None,
    };
    let note = line.note.as_ref().filter(|note| !note.is_empty());
    Some(note.map_or_else(|| shown.clone(), |note| format!("{shown}  [Note: {note}]")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NewLine;
    use halfop_link::Delivery;

    /// A chat with one line of each kind that an export treats in its own way.
    fn store() -> Store {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Libera.Chat", "#rust", "#rust", true).unwrap();
        for (minute, kind, text) in [
            (0, Kind::Message, "\u{2}bold\u{2} and \"quoted\""),
            (1, Kind::Join, ""),
            (2, Kind::Action, "waves"),
            (3, Kind::Kick { who: "dana".to_owned() }, "spam"),
            (4, Kind::Topic, ""),
            (5, Kind::Deleted { by: "beth".to_owned() }, ""),
        ] {
            let line = NewLine {
                time: 1_800_000_000_000 + minute * 60_000,
                nick: "adam",
                account: (minute == 0).then_some("adam_"),
                kind,
                text,
                is_own: false,
                is_mention: false,
                message: (minute == 0).then_some("abc"),
                delivery: Delivery::Sent,
            };
            store.add_line(chat.id, &line).unwrap();
        }
        store
    }

    fn written(extent: &Extent, format: Format) -> (u64, String) {
        let (store, mut out) = (store(), Vec::new());
        let zone = TimeZone::fixed(jiff::tz::offset(1));
        let count = export(&store, extent, format, &zone, &mut out).unwrap();
        (count, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_text_is_for_reading() {
        let expected = "#rust on Libera.Chat

2027-01-15 09:00:00  <adam> bold and \"quoted\"
2027-01-15 09:02:00  * adam waves
2027-01-15 09:03:00  adam removed dana: spam
2027-01-15 09:04:00  adam removed the topic
2027-01-15 09:05:00  beth deleted a message of adam
";
        assert_eq!(written(&Extent::default(), Format::Text), (2, expected.to_owned()));
    }

    #[test]
    fn json_has_everything() {
        let (count, text) = written(&Extent::default(), Format::Json);
        assert_eq!((count, text.lines().count()), (2, 8));
        let first = "{\"network\":\"Libera.Chat\",\"chat\":\"#rust\",\"time\":\"2027-01-15T08:00:00Z\",\
                     \"kind\":\"message\",\"nick\":\"adam\",\"account\":\"adam_\",\"who\":null,\
                     \"text\":\"\\u0002bold\\u0002 and \\\"quoted\\\"\",\"own\":false,\"mention\":false,\
                     \"id\":\"abc\",\"note\":null},";
        assert_eq!(text.lines().nth(1).unwrap(), first);
        let nothing = Extent { chat: Some("#gtk".to_owned()), ..Extent::default() };
        assert_eq!(written(&nothing, Format::Json), (0, "[]\n".to_owned()));
        assert_eq!(written(&nothing, Format::Text), (0, String::new()));
    }
}
