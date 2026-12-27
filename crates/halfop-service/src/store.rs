//! The history on the disk.

use std::fs::{self, OpenOptions, Permissions};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use halfop_link::{Delivery, Kind, Line, Position};
use rusqlite::{Connection, OptionalExtension as _, Result, Row, params};

/// Each entry changes the database from the version before it. An entry never changes after a release.
const MIGRATIONS: [&str; 3] = [
    "
    CREATE TABLE network (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE
    ) STRICT;
    CREATE TABLE chat (
        id INTEGER PRIMARY KEY,
        network INTEGER NOT NULL REFERENCES network ON DELETE CASCADE,
        -- The form of the name that is equal for all its spellings.
        folded TEXT NOT NULL,
        name TEXT NOT NULL,
        is_channel INTEGER NOT NULL,
        is_open INTEGER NOT NULL,
        seen INTEGER NOT NULL DEFAULT 0,
        UNIQUE (network, folded)
    ) STRICT;
    CREATE TABLE line (
        id INTEGER PRIMARY KEY,
        chat INTEGER NOT NULL REFERENCES chat ON DELETE CASCADE,
        time INTEGER NOT NULL,
        nick TEXT NOT NULL,
        account TEXT,
        kind INTEGER NOT NULL,
        who TEXT,
        text TEXT NOT NULL,
        is_own INTEGER NOT NULL,
        is_mention INTEGER NOT NULL,
        message TEXT
    ) STRICT;
    CREATE INDEX line_by_time ON line (chat, time, id);
    CREATE UNIQUE INDEX line_by_message ON line (chat, message) WHERE message IS NOT NULL;
",
    "
    -- The services of a network no longer have chats of their own.
    UPDATE chat SET is_open = 0 WHERE NOT is_channel AND folded IN (
        'alis', 'botserv', 'chanserv', 'groupserv', 'helpserv', 'hostserv', 'infoserv', 'memoserv',
        'nickserv', 'operserv', 'saslserv', 'statserv'
    );
",
    "
    -- The chat has no notifications before this time, in seconds since 1970.
    ALTER TABLE chat ADD COLUMN muted_until INTEGER NOT NULL DEFAULT 0;
",
];

/// The ID of a chat in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChatId(i64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredChat {
    pub id: ChatId,
    pub name: String,
    pub is_channel: bool,
    pub seen: i64,
    /// Seconds since 1970.
    pub muted_until: i64,
}

/// A line before it has an ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewLine<'a> {
    pub time: i64,
    pub nick: &'a str,
    pub account: Option<&'a str>,
    pub kind: Kind,
    pub text: &'a str,
    pub is_own: bool,
    pub is_mention: bool,
    /// The ID that the server gave the message.
    pub message: Option<&'a str>,
}

#[derive(Debug)]
pub struct Store {
    database: Connection,
}

impl Store {
    /// Opens the database, or creates it so that only the user can read it.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
        file.set_permissions(Permissions::from_mode(0o600))?;
        drop(file);
        Connection::open(path).and_then(Self::prepare).map_err(std::io::Error::other)
    }

    pub fn in_memory() -> Result<Self> {
        Connection::open_in_memory().and_then(Self::prepare)
    }

    fn prepare(mut database: Connection) -> Result<Self> {
        database.pragma_update(None, "journal_mode", "WAL")?;
        database.pragma_update(None, "synchronous", "NORMAL")?;
        database.pragma_update(None, "foreign_keys", true)?;
        let version: usize = database.pragma_query_value(None, "user_version", |row| {
            row.get::<_, i64>(0).map(|version| usize::try_from(version).unwrap_or(usize::MAX))
        })?;
        if version > MIGRATIONS.len() {
            // An older program must not write into the database of a newer one.
            return Err(rusqlite::Error::InvalidQuery);
        }
        for (index, migration) in MIGRATIONS.iter().enumerate().skip(version) {
            let change = database.transaction()?;
            change.execute_batch(migration)?;
            change.pragma_update(
                None,
                "user_version",
                i64::try_from(index + 1).unwrap_or(i64::MAX),
            )?;
            change.commit()?;
        }
        Ok(Self { database })
    }

    /// The open chats of a network in the order in which they came.
    pub fn open_chats(&self, network: &str) -> Result<Vec<StoredChat>> {
        self.database
            .prepare_cached(
                "SELECT chat.id, chat.name, is_channel, seen, muted_until FROM chat
                 JOIN network ON network.id = chat.network
                 WHERE network.name = ?1 AND is_open ORDER BY chat.id",
            )?
            .query_map([network], read_chat)?
            .collect()
    }

    /// Opens a chat, which can have a history from before.
    pub fn open_chat(
        &self,
        network: &str,
        folded: &str,
        name: &str,
        is_channel: bool,
    ) -> Result<StoredChat> {
        self.database
            .prepare_cached("INSERT INTO network (name) VALUES (?1) ON CONFLICT DO NOTHING")?
            .execute([network])?;
        self.database
            .prepare_cached(
                "INSERT INTO chat (network, folded, name, is_channel, is_open)
                 SELECT id, ?2, ?3, ?4, 1 FROM network WHERE name = ?1
                 ON CONFLICT (network, folded) DO UPDATE SET name = excluded.name, is_open = 1
                 RETURNING id, name, is_channel, seen, muted_until",
            )?
            .query_row(params![network, folded, name, is_channel], read_chat)
    }

    /// Closes a chat. Its history stays.
    pub fn close_chat(&self, chat: ChatId) -> Result<()> {
        self.database
            .prepare_cached("UPDATE chat SET is_open = 0 WHERE id = ?1")?
            .execute([chat.0])?;
        Ok(())
    }

    /// Adds a line. A message that the chat already has changes nothing and returns `None`.
    pub fn add_line(&self, chat: ChatId, line: &NewLine<'_>) -> Result<Option<Line>> {
        let (kind, who) = kind_to_number(&line.kind);
        let id = self
            .database
            .prepare_cached(
                "INSERT INTO line
                 (chat, time, nick, account, kind, who, text, is_own, is_mention, message)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT DO NOTHING RETURNING id",
            )?
            .query_row(
                params![
                    chat.0,
                    line.time,
                    line.nick,
                    line.account,
                    kind,
                    who,
                    line.text,
                    line.is_own,
                    line.is_mention,
                    line.message,
                ],
                |row| row.get(0),
            )
            .optional()?;
        Ok(id.map(|id| Line {
            id,
            time: line.time,
            nick: line.nick.to_owned(),
            kind: line.kind.clone(),
            text: line.text.to_owned(),
            is_own: line.is_own,
            is_mention: line.is_mention,
            delivery: Delivery::Sent,
        }))
    }

    /// The newest lines, or those before a position, from the oldest to the newest.
    pub fn lines(&self, chat: ChatId, before: Option<Position>, limit: u32) -> Result<Vec<Line>> {
        let before = before.unwrap_or(Position { time: i64::MAX, id: i64::MAX });
        let mut lines = self
            .database
            .prepare_cached(
                "SELECT id, time, nick, kind, who, text, is_own, is_mention FROM line
                 WHERE chat = ?1 AND (time, id) < (?2, ?3)
                 ORDER BY time DESC, id DESC LIMIT ?4",
            )?
            .query_map(params![chat.0, before.time, before.id, limit], |row| {
                Ok(Line {
                    id: row.get(0)?,
                    time: row.get(1)?,
                    nick: row.get(2)?,
                    kind: number_to_kind(row.get(3)?, row.get(4)?),
                    text: row.get(5)?,
                    is_own: row.get(6)?,
                    is_mention: row.get(7)?,
                    delivery: Delivery::Sent,
                })
            })?
            .collect::<Result<Vec<_>>>()?;
        lines.reverse();
        Ok(lines)
    }

    /// Notes the last line that the user has seen. It never goes back.
    pub fn set_seen(&self, chat: ChatId, line: i64) -> Result<()> {
        self.database
            .prepare_cached("UPDATE chat SET seen = max(seen, ?2) WHERE id = ?1")?
            .execute([chat.0, line])?;
        Ok(())
    }

    /// Turns the notifications of a chat off until this time.
    pub fn mute(&self, chat: ChatId, until: i64) -> Result<()> {
        self.database
            .prepare_cached("UPDATE chat SET muted_until = ?2 WHERE id = ?1")?
            .execute([chat.0, until])?;
        Ok(())
    }

    /// The number of unread messages of other people, and how many of them mention the user.
    pub fn unread(&self, chat: ChatId) -> Result<(u32, u32)> {
        self.database
            .prepare_cached(
                "SELECT count(*), coalesce(sum(is_mention), 0) FROM line
                 WHERE chat = ?1 AND id > (SELECT seen FROM chat WHERE id = ?1)
                 AND NOT is_own AND kind <= 2",
            )?
            .query_row([chat.0], |row| Ok((row.get(0)?, row.get(1)?)))
    }
}

fn read_chat(row: &Row<'_>) -> Result<StoredChat> {
    Ok(StoredChat {
        id: ChatId(row.get(0)?),
        name: row.get(1)?,
        is_channel: row.get(2)?,
        seen: row.get(3)?,
        muted_until: row.get(4)?,
    })
}

/// The numbers are in the database, so they never change. The kinds up to 2 count as unread.
const fn kind_to_number(kind: &Kind) -> (i64, Option<&String>) {
    match kind {
        Kind::Message => (0, None),
        Kind::Action => (1, None),
        Kind::Notice => (2, None),
        Kind::Join => (3, None),
        Kind::Leave => (4, None),
        Kind::Quit => (5, None),
        Kind::Nick => (6, None),
        Kind::Kick { who } => (7, Some(who)),
        Kind::Mode => (8, None),
        Kind::Topic => (9, None),
        Kind::Server => (10, None),
        Kind::Service => (11, None),
    }
}

fn number_to_kind(number: i64, who: Option<String>) -> Kind {
    match number {
        1 => Kind::Action,
        2 => Kind::Notice,
        3 => Kind::Join,
        4 => Kind::Leave,
        5 => Kind::Quit,
        6 => Kind::Nick,
        7 => Kind::Kick { who: who.unwrap_or_default() },
        8 => Kind::Mode,
        9 => Kind::Topic,
        10 => Kind::Server,
        11 => Kind::Service,
        _ => Kind::Message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(time: i64, text: &str) -> NewLine<'_> {
        NewLine {
            time,
            nick: "ben",
            account: None,
            kind: Kind::Message,
            text,
            is_own: false,
            is_mention: false,
            message: None,
        }
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn a_history_survives_a_restart_and_only_the_user_reads_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("data").join("history.db");
        let store = Store::open(&path).unwrap();
        let chat = store.open_chat("Test", "#rust", "#Rust", true).unwrap();
        store.add_line(chat.id, &line(1, "hello")).unwrap();
        store.set_seen(chat.id, 1).unwrap();
        store.mute(chat.id, 9).unwrap();
        drop(store);
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let store = Store::open(&path).unwrap();
        let chats = store.open_chats("Test").unwrap();
        assert_eq!(chats, [StoredChat { seen: 1, muted_until: 9, ..chat }]);
        assert_eq!(texts(&store.lines(chats[0].id, None, 10).unwrap()), ["hello"]);
        assert_eq!(store.open_chats("Other").unwrap(), []);
    }

    #[test]
    fn an_old_database_loses_the_chats_of_services_from_its_list() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let store = Store::open(&path).unwrap();
        for name in ["#rust", "ChanServ", "ben"] {
            store.open_chat("Test", &name.to_lowercase(), name, name.starts_with('#')).unwrap();
        }
        store.database.execute_batch("ALTER TABLE chat DROP COLUMN muted_until").unwrap();
        store.database.pragma_update(None, "user_version", 1).unwrap();
        drop(store);
        let chats = Store::open(&path).unwrap().open_chats("Test").unwrap();
        assert_eq!(chats.iter().map(|chat| &*chat.name).collect::<Vec<_>>(), ["#rust", "ben"]);
    }

    #[test]
    fn lines_come_in_the_order_of_their_time() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        for (time, text) in [(5, "five"), (1, "one"), (5, "five again"), (3, "three")] {
            store.add_line(chat, &line(time, text)).unwrap();
        }
        let newest = store.lines(chat, None, 2).unwrap();
        assert_eq!(texts(&newest), ["five", "five again"]);
        let older = store.lines(chat, Some(newest[0].position()), 10).unwrap();
        assert_eq!(texts(&older), ["one", "three"]);
    }

    #[test]
    fn a_message_with_a_known_id_is_stored_once() {
        let store = Store::in_memory().unwrap();
        let rust = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        let gtk = store.open_chat("Test", "#gtk", "#gtk", true).unwrap().id;
        let line = NewLine { message: Some("a1"), ..line(1, "hello") };
        assert!(store.add_line(rust, &line).unwrap().is_some());
        assert!(store.add_line(rust, &line).unwrap().is_none());
        assert!(store.add_line(gtk, &line).unwrap().is_some());
    }

    #[test]
    fn only_messages_of_others_are_unread() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        let first = store.add_line(chat, &line(1, "seen")).unwrap().unwrap();
        store.set_seen(chat, first.id).unwrap();
        store.add_line(chat, &NewLine { kind: Kind::Join, ..line(2, "") }).unwrap();
        store.add_line(chat, &NewLine { is_own: true, ..line(3, "mine") }).unwrap();
        store.add_line(chat, &NewLine { is_mention: true, ..line(4, "ada: hi") }).unwrap();
        let last = store.add_line(chat, &line(5, "hi")).unwrap().unwrap();
        assert_eq!(store.unread(chat).unwrap(), (2, 1));
        store.set_seen(chat, last.id).unwrap();
        store.set_seen(chat, first.id).unwrap();
        assert_eq!(store.unread(chat).unwrap(), (0, 0));
    }

    #[test]
    fn a_closed_chat_keeps_its_history() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Test", "ben", "ben", false).unwrap().id;
        store.add_line(chat, &line(1, "hello")).unwrap();
        store.close_chat(chat).unwrap();
        assert_eq!(store.open_chats("Test").unwrap(), []);
        assert_eq!(store.open_chat("Test", "ben", "Ben", false).unwrap().id, chat);
        assert_eq!(store.lines(chat, None, 10).unwrap().len(), 1);
    }

    #[test]
    fn each_kind_reads_back() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        let kick = Kind::Kick { who: "dana".to_owned() };
        let kinds = [
            Kind::Message,
            Kind::Action,
            Kind::Notice,
            Kind::Join,
            Kind::Leave,
            Kind::Quit,
            Kind::Nick,
            kick,
            Kind::Mode,
            Kind::Topic,
            Kind::Server,
        ];
        for (time, kind) in (0..).zip(&kinds) {
            assert_eq!(kind.is_text(), kind_to_number(kind).0 <= 2);
            store.add_line(chat, &NewLine { kind: kind.clone(), ..line(time, "") }).unwrap();
        }
        let read: Vec<_> =
            store.lines(chat, None, 20).unwrap().into_iter().map(|line| line.kind).collect();
        assert_eq!(read, kinds);
    }

    #[test]
    fn a_database_of_a_newer_program_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        Store::open(&path).unwrap().database.pragma_update(None, "user_version", 99).unwrap();
        assert!(Store::open(&path).is_err());
    }
}
