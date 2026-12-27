//! The history on the disk.

use std::borrow::Cow;
use std::cell::Cell;
use std::fs::{self, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use halfop_irc::CaseMapping;
use halfop_link::{Delivery, Kind, Line, MOST_COUNTED, Mute, Position, Section};
use rusqlite::types::Value;
use rusqlite::{
    Connection, ErrorCode, InterruptHandle, OpenFlags, OptionalExtension as _, Result, Row, params,
    params_from_iter,
};

/// Each entry changes the database from the version before it. An entry never changes after a release.
const MIGRATIONS: [&str; 13] = [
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
    "
    -- How far a message of the user has come, with the reason of a failure.
    ALTER TABLE line ADD COLUMN delivery INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE line ADD COLUMN reason TEXT;
    CREATE INDEX line_waiting ON line (id) WHERE delivery = 1;
    -- The rule for equal names, as the server named it last.
    ALTER TABLE network ADD COLUMN case_mapping INTEGER NOT NULL DEFAULT 0;
    -- The user disconnected the network until this time, in seconds since 1970.
    ALTER TABLE network ADD COLUMN offline_until INTEGER NOT NULL DEFAULT 0;
",
    "
    -- The index of the search, with three letters in each entry. It has no texts, so the search reads the line of each
    -- hit. The functions are in store/search.rs. If one of them returns something else later, the index has to be
    -- built again.
    CREATE VIRTUAL TABLE search USING fts5 (
        chat, nick, month, link, mention, text,
        content = '', contentless_delete = 1, detail = none, tokenize = 'trigram case_sensitive 1'
    );
    CREATE VIEW searchable AS SELECT
        id, search_key('chat', chat) AS chat, search_key('nick', nick) AS nick,
        search_key('month', strftime('%Y-%m', time / 1000, 'unixepoch')) AS month,
        iif(search_link(text), search_key('has', 'link'), '') AS link,
        iif(is_mention, search_key('has', 'mention'), '') AS mention, search_text(text) AS text
        FROM line WHERE kind IN (0, 1, 2, 9, 11);
    INSERT INTO search (rowid, chat, nick, month, link, mention, text) SELECT * FROM searchable;
    CREATE TRIGGER line_added AFTER INSERT ON line BEGIN
        INSERT INTO search (rowid, chat, nick, month, link, mention, text)
        SELECT * FROM searchable WHERE id = new.id;
    END;
    CREATE TRIGGER line_changed AFTER UPDATE OF chat, time, nick, kind, text, is_mention ON line BEGIN
        DELETE FROM search WHERE rowid = new.id;
        INSERT INTO search (rowid, chat, nick, month, link, mention, text)
        SELECT * FROM searchable WHERE id = new.id;
    END;
    CREATE TRIGGER line_removed AFTER DELETE ON line BEGIN
        DELETE FROM search WHERE rowid = old.id;
    END;
",
    "
    -- The servers that take only encrypted connections until this time, in seconds since 1970. The server
    -- names the seconds again and again, and the time then starts from the beginning.
    CREATE TABLE server (
        host TEXT PRIMARY KEY,
        port INTEGER NOT NULL,
        seconds INTEGER NOT NULL,
        encrypted_until INTEGER NOT NULL
    ) STRICT;
    -- When the user was on the network last, in milliseconds since 1970. If Halfop crashes, it still says
    -- that the user is online.
    ALTER TABLE network ADD COLUMN online_until INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE network ADD COLUMN is_online INTEGER NOT NULL DEFAULT 0;
",
    "
    -- A quiet chat, and the place of each chat in the list of the window. Before this, a quiet chat was
    -- silent for mentions too, and the channels were before the people.
    ALTER TABLE chat ADD COLUMN mutes_mentions INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE chat ADD COLUMN pin INTEGER;
    ALTER TABLE chat ADD COLUMN is_detached INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE chat ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
    UPDATE chat SET mutes_mentions = muted_until > 0, position = (
        SELECT count(*) FROM chat AS other WHERE other.network = chat.network
        AND (NOT other.is_channel, other.id) < (NOT chat.is_channel, chat.id)
    );
",
    "
    -- The IDs of the messages that the user deleted. The server can send them again from its own history.
    CREATE TABLE deleted (
        chat INTEGER NOT NULL REFERENCES chat ON DELETE CASCADE,
        message TEXT NOT NULL,
        PRIMARY KEY (chat, message)
    ) STRICT, WITHOUT ROWID;
",
    "
    -- What the user noted about other people.
    CREATE TABLE person (
        network INTEGER NOT NULL REFERENCES network ON DELETE CASCADE,
        -- The name is an account, and otherwise the nick of someone without one. It has the form that is equal for all
        -- its spellings.
        is_account INTEGER NOT NULL,
        name TEXT NOT NULL,
        note TEXT NOT NULL DEFAULT '',
        is_starred INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (network, is_account, name)
    ) STRICT, WITHOUT ROWID;
",
    "
    -- The first line of someone whom the user has not accepted yet.
    ALTER TABLE chat ADD COLUMN request INTEGER;
    -- The user takes private messages from this account.
    ALTER TABLE person ADD COLUMN is_accepted INTEGER NOT NULL DEFAULT 0;
    -- The nicks from which the user takes private messages, until these people disconnect. Without an address, nobody
    -- knows it yet.
    CREATE TABLE accepted (
        network INTEGER NOT NULL REFERENCES network ON DELETE CASCADE,
        nick TEXT NOT NULL,
        address TEXT,
        PRIMARY KEY (network, nick)
    ) STRICT, WITHOUT ROWID;
    -- These people had an answer before there were requests.
    INSERT INTO person (network, is_account, name, is_accepted)
        SELECT DISTINCT chat.network, 1, lower(line.account), 1 FROM line JOIN chat ON chat.id = line.chat
        WHERE line.account IS NOT NULL AND NOT line.is_own AND NOT chat.is_channel AND chat.folded <> ''
        AND EXISTS (
            SELECT 1 FROM line AS answer
            WHERE answer.chat = chat.id AND answer.is_own AND answer.kind IN (0, 1, 2)
        )
        ON CONFLICT DO UPDATE SET is_accepted = 1;
    INSERT INTO accepted (network, nick)
        SELECT network, folded FROM chat
        WHERE is_open AND NOT is_channel AND folded <> '' AND EXISTS (
            SELECT 1 FROM line WHERE line.chat = chat.id AND is_own AND kind IN (0, 1, 2)
        );
",
    "
    -- The messages that the user saved, with a note that can be empty.
    CREATE TABLE saved (
        line INTEGER PRIMARY KEY REFERENCES line ON DELETE CASCADE,
        note TEXT NOT NULL
    ) STRICT;
",
    "
    -- The user does not see the messages of this person. They are still stored.
    ALTER TABLE person ADD COLUMN is_ignored INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX person_ignored ON person (network, name) WHERE is_ignored;
",
    "
    -- The user deleted all messages before this time, in milliseconds since 1970. The server can send them again from
    -- its own history.
    ALTER TABLE chat ADD COLUMN deleted_until INTEGER NOT NULL DEFAULT 0;
    -- A deletion would clean the index of the search in the same moment, for seconds. It happens in small steps instead.
    INSERT INTO search (search, rank) VALUES ('deletemerge', 0);
    -- The parts of the history that the user deletes, until nothing of them is left.
    CREATE TABLE deletion (
        id INTEGER PRIMARY KEY,
        -- The part, as in the messages between the programs.
        extent TEXT NOT NULL,
        -- The search does not have the lines below this one, because its index starts anew. It has all lines without
        -- a number here.
        indexed INTEGER
    ) STRICT;
",
];

mod extent;
mod list;
mod people;
mod search;
mod servers;

pub use extent::{Count, export};
use people::SHOWN;
pub use people::{Key, Noted};
pub use search::Found;
pub use servers::EncryptionRule;

/// The time that another program can lock the database at the start, and later while messages arrive.
const FIRST_PATIENCE: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_millis(200);
/// The time that a backup stays.
const BACKUP_TIME: Duration = Duration::from_hours(30 * 24);

/// The ID of a chat in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChatId(i64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredChat {
    pub id: ChatId,
    pub name: String,
    pub is_channel: bool,
    pub seen: i64,
    pub mute: Option<Mute>,
    pub section: Section,
    /// The first line of someone whom the user has not accepted yet.
    pub request: Option<i64>,
}

/// The columns of a [`StoredChat`].
const CHAT: &str =
    "chat.id, chat.name, is_channel, seen, muted_until, mutes_mentions, pin, is_detached, request";
/// The columns of a [`Line`].
const LINE: &str =
    "line.id, line.time, line.nick, line.kind, line.who, line.text, line.is_own, line.is_mention,
    line.delivery, line.reason, (SELECT note FROM saved WHERE saved.line = line.id)";
/// The time of a mute that only the user ends.
const NO_END: i64 = i64::MAX;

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
    pub delivery: Delivery,
}

/// What the history knows about a network, apart from its chats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoredNetwork {
    pub case_mapping: CaseMapping,
    /// Seconds since 1970.
    pub offline_until: i64,
    /// When the user was on the network last, in milliseconds since 1970.
    pub online_until: i64,
    /// Halfop ended while the user was online, so it had no time for a goodbye.
    pub is_online: bool,
}

/// The result of a repair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repair {
    /// The damaged file under its new name.
    pub kept: PathBuf,
    pub copied: u64,
    /// The number of lines that cannot be read. Without a number, Halfop cannot tell.
    pub lost: Option<u64>,
}

#[derive(Debug)]
pub struct Store {
    database: Connection,
    path: Option<PathBuf>,
    /// The number of lines that are only in memory, while the store writes nothing to the disk.
    held: Cell<Option<u32>>,
}

impl Store {
    /// Opens the database, or creates it so that only the user can read it.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::connect(path).map_err(io::Error::other)
    }

    /// Opens the database. A damaged one goes into a new file as far as it can be read.
    pub fn open_or_repair(path: &Path) -> io::Result<(Self, Option<Repair>)> {
        match Self::connect(path) {
            Ok(store) => Ok((store, None)),
            Err(error) if is_damage(&error) => {
                let mut store = Self {
                    database: Connection::open_in_memory().map_err(io::Error::other)?,
                    path: Some(path.to_owned()),
                    held: Cell::new(None),
                };
                let repair = store.repair()?;
                Ok((store, Some(repair)))
            }
            Err(error) => Err(io::Error::other(error)),
        }
    }

    pub fn in_memory() -> Result<Self> {
        let mut database = Connection::open_in_memory()?;
        prepare(&mut database, None)?;
        Ok(Self { database, path: None, held: Cell::new(None) })
    }

    /// Keeps all changes in memory until [`Store::release`]. This connection sees them, and others do not.
    pub fn hold(&self) -> Result<()> {
        if self.held.get().is_none() {
            // One long transaction does this. The database must not make room in memory for it.
            self.database.execute_batch(
                "PRAGMA cache_spill = OFF; PRAGMA temp_store = MEMORY; BEGIN IMMEDIATE",
            )?;
            self.held.set(Some(0));
        }
        Ok(())
    }

    /// Writes the changes since [`Store::hold`] to the disk.
    pub fn release(&self) -> Result<()> {
        if self.held.get().is_some() {
            let result = self.database.execute_batch("COMMIT");
            // An error can leave the transaction open, and then nothing is lost.
            if self.database.is_autocommit() {
                self.held.set(None);
                self.database.execute_batch("PRAGMA cache_spill = ON")?;
            }
            result?;
        }
        Ok(())
    }

    /// The number of lines that are only in memory, while the store holds its changes.
    pub const fn held(&self) -> Option<u32> {
        self.held.get()
    }

    /// Makes several changes, or none of them.
    fn together<T>(&self, change: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let (start, end, undo) = if self.held.get().is_some() {
            ("SAVEPOINT change", "RELEASE change", "ROLLBACK TO change; RELEASE change")
        } else {
            ("BEGIN", "COMMIT", "ROLLBACK")
        };
        self.database.execute_batch(start)?;
        let result = change(&self.database);
        let result = result.and_then(|value| {
            self.database.execute_batch(end)?;
            Ok(value)
        });
        if result.is_err() {
            // After some errors, the database has already done this.
            let _ = self.database.execute_batch(undo);
        }
        result
    }

    /// Opens the same file again for a long search. A history in memory has only one connection.
    pub fn reader(&self) -> Result<Option<Self>> {
        let Some(path) = &self.path else { return Ok(None) };
        let database = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        database.busy_timeout(PATIENCE)?;
        search::add_functions(&database)?;
        Ok(Some(Self { database, path: None, held: Cell::new(None) }))
    }

    /// Ends the search of this connection from another thread.
    pub fn interrupt_handle(&self) -> InterruptHandle {
        self.database.get_interrupt_handle()
    }

    fn connect(path: &Path) -> Result<Self> {
        create_private(path).map_err(failure)?;
        let mut database = Connection::open(path)?;
        database.busy_timeout(FIRST_PATIENCE)?;
        prepare(&mut database, Some(path))?;
        database.busy_timeout(PATIENCE)?;
        delete_backups(path, BACKUP_TIME);
        Ok(Self { database, path: Some(path.to_owned()), held: Cell::new(None) })
    }

    /// Moves the damaged file aside, and copies what is readable into a new one. The IDs stay the same.
    pub fn repair(&mut self) -> io::Result<Repair> {
        let path = self.path.clone().ok_or(io::ErrorKind::Unsupported)?;
        self.held.set(None);
        // The old file has to be closed before it moves.
        self.database = Connection::open_in_memory().map_err(io::Error::other)?;
        let kept = free_name(&path, "damaged");
        for end in ["", "-wal", "-shm"] {
            let with_end = |path: &Path| PathBuf::from(format!("{}{end}", path.display()));
            match fs::rename(with_end(&path), with_end(&kept)) {
                Err(error) if end.is_empty() => return Err(error),
                _ => {}
            }
        }
        *self = Self::connect(&path).map_err(io::Error::other)?;
        let copy = |store: &Self| copy(&kept, &store.database);
        let (copied, lost) = self.add_many(copy).map_err(io::Error::other)?;
        Ok(Repair { kept, copied, lost })
    }

    pub fn network(&self, name: &str) -> Result<StoredNetwork> {
        let stored = self
            .database
            .prepare_cached(
                "SELECT case_mapping, offline_until, online_until, is_online FROM network
                 WHERE name = ?1",
            )?
            .query_row([name], |row| {
                Ok(StoredNetwork {
                    case_mapping: case_mapping(row.get(0)?),
                    offline_until: row.get(1)?,
                    online_until: row.get(2)?,
                    is_online: row.get(3)?,
                })
            })
            .optional()?;
        Ok(stored.unwrap_or_default())
    }

    /// Notes when the user was on a network last, in milliseconds since 1970.
    pub fn set_online(&self, network: &str, until: i64, is_online: bool) -> Result<()> {
        self.database
            .prepare_cached("UPDATE network SET online_until = ?2, is_online = ?3 WHERE name = ?1")?
            .execute(params![network, until, is_online])?;
        Ok(())
    }

    pub fn set_offline_until(&self, network: &str, until: i64) -> Result<()> {
        self.database
            .prepare_cached("UPDATE network SET offline_until = ?2 WHERE name = ?1")?
            .execute(params![network, until])?;
        Ok(())
    }

    /// Follows another rule for equal names. Two chats that are now the same become one.
    pub fn fold_again(
        &self,
        network: &str,
        case_mapping: CaseMapping,
        fold: impl Fn(&str) -> String,
    ) -> Result<()> {
        self.together(|change| {
            let number = match case_mapping {
                CaseMapping::Rfc1459 => 0,
                CaseMapping::Ascii => 1,
                CaseMapping::StrictRfc1459 => 2,
            };
            change.execute(
                "UPDATE network SET case_mapping = ?2 WHERE name = ?1",
                params![network, number],
            )?;
            let chats: Vec<(i64, String, String)> = change
                .prepare(
                    "SELECT chat.id, chat.name, folded FROM chat
                     JOIN network ON network.id = chat.network WHERE network.name = ?1",
                )?
                .query_map([network], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect::<Result<_>>()?;
            for (id, name, folded) in chats {
                let new = fold(&name);
                if new == folded {
                    continue;
                }
                let other: Option<i64> = change
                    .query_row(
                        "SELECT id FROM chat WHERE folded = ?2
                         AND network = (SELECT network FROM chat WHERE id = ?1)",
                        params![id, new],
                        |row| row.get(0),
                    )
                    .optional()?;
                if let Some(other) = other {
                    change.execute(
                        "UPDATE OR IGNORE line SET chat = ?2 WHERE chat = ?1",
                        params![id, other],
                    )?;
                    change.execute(
                        "UPDATE OR IGNORE deleted SET chat = ?2 WHERE chat = ?1",
                        params![id, other],
                    )?;
                    change.execute(
                        "UPDATE chat SET is_open = max(chat.is_open, old.is_open),
                         seen = max(chat.seen, old.seen)
                         FROM (SELECT is_open, seen FROM chat WHERE id = ?1) AS old WHERE id = ?2",
                        params![id, other],
                    )?;
                    change.execute("DELETE FROM chat WHERE id = ?1", [id])?;
                } else {
                    change
                        .execute("UPDATE chat SET folded = ?2 WHERE id = ?1", params![id, new])?;
                }
            }
            people::fold_again(change, network, fold)
        })
    }

    /// Gives a network another name. An old history with that name gets a number after it.
    pub fn rename_network(&self, name: &str, new: &str) -> Result<()> {
        // The name is free in the settings, so only the history of a removed network can have it.
        let is_free = self.database.query_row(
            "SELECT count(*) FROM network WHERE name = ?1",
            [new],
            |row| row.get::<_, i64>(0),
        )? == 0;
        if !is_free {
            self.database.execute(
                "UPDATE network SET name = name || ' (' || id || ')' WHERE name = ?1",
                [new],
            )?;
        }
        self.database.execute("UPDATE network SET name = ?2 WHERE name = ?1", [name, new])?;
        Ok(())
    }

    /// Deletes a network with all its chats.
    pub fn delete_network(&self, name: &str) -> Result<()> {
        self.database.execute("DELETE FROM network WHERE name = ?1", [name])?;
        Ok(())
    }

    /// The number of messages of a network, up to [`MOST_COUNTED`].
    pub fn messages(&self, network: &str) -> Result<u64> {
        self.database.query_row(
            "SELECT count(*) FROM (
                 SELECT 1 FROM network JOIN chat ON chat.network = network.id
                 JOIN line ON line.chat = chat.id
                 WHERE network.name = ?1 AND kind IN (0, 1, 2, 12) LIMIT ?2
             )",
            params![network, i64::try_from(MOST_COUNTED).unwrap_or(i64::MAX)],
            |row| row.get::<_, i64>(0).map(i64::unsigned_abs),
        )
    }

    /// The open chats of a network in the order of the user. A new one is at the end.
    pub fn open_chats(&self, network: &str) -> Result<Vec<StoredChat>> {
        self.database
            .prepare_cached(&format!(
                "SELECT {CHAT} FROM chat JOIN network ON network.id = chat.network
                 WHERE network.name = ?1 AND is_open ORDER BY position, chat.id"
            ))?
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
            .prepare_cached(&format!(
                "INSERT INTO chat (network, folded, name, is_channel, is_open, position)
                 SELECT id, ?2, ?3, ?4, 1, (
                     SELECT coalesce(max(position), -1) + 1 FROM chat WHERE network = network.id
                 ) FROM network WHERE name = ?1
                 ON CONFLICT (network, folded) DO UPDATE SET name = excluded.name, is_open = 1,
                 position = CASE WHEN is_open THEN position ELSE excluded.position END
                 RETURNING {}",
                CHAT.replace("chat.", "")
            ))?
            .query_row(params![network, folded, name, is_channel], read_chat)
    }

    /// The history of a chat that stays closed, or that does not exist yet.
    pub fn closed_chat(&self, network: &str, folded: &str, name: &str) -> Result<ChatId> {
        self.database
            .prepare_cached(
                "INSERT INTO chat (network, folded, name, is_channel, is_open)
                 SELECT id, ?2, ?3, 0, 0 FROM network WHERE name = ?1 ON CONFLICT DO NOTHING",
            )?
            .execute([network, folded, name])?;
        self.database
            .prepare_cached(
                "SELECT chat.id FROM chat JOIN network ON network.id = chat.network
                 WHERE network.name = ?1 AND folded = ?2",
            )?
            .query_row([network, folded], |row| Ok(ChatId(row.get(0)?)))
    }

    /// Closes a chat. Its history stays, and its place in the list goes.
    pub fn close_chat(&self, chat: ChatId) -> Result<()> {
        self.database
            .prepare_cached(
                "UPDATE chat SET is_open = 0, pin = NULL, is_detached = 0, request = NULL
                 WHERE id = ?1",
            )?
            .execute([chat.0])?;
        Ok(())
    }

    /// Adds many lines at once. The index of the search gets them together, which is much faster.
    pub fn add_many<T>(&self, add: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.together(|database| {
            let trigger: String = database.query_row(
                "SELECT sql FROM sqlite_schema WHERE name = 'line_added'",
                [],
                |row| row.get(0),
            )?;
            let last: i64 =
                database
                    .query_row("SELECT coalesce(max(id), 0) FROM line", [], |row| row.get(0))?;
            database.execute_batch("DROP TRIGGER line_added")?;
            let result = add(self)?;
            database.execute(
                "INSERT INTO search (rowid, chat, nick, month, link, mention, text)
                 SELECT * FROM searchable WHERE id > ?1",
                [last],
            )?;
            database.execute_batch(&trigger)?;
            Ok(result)
        })
    }

    /// Adds a line. A message that the chat already has, or that the user deleted, changes nothing and returns `None`.
    pub fn add_line(&self, chat: ChatId, line: &NewLine<'_>) -> Result<Option<Line>> {
        let (kind, who) = kind_to_number(&line.kind);
        let id = self
            .database
            .prepare_cached(
                "INSERT INTO line
                 (chat, time, nick, account, kind, who, text, is_own, is_mention, message, delivery)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11
                 WHERE NOT EXISTS (SELECT 1 FROM deleted WHERE chat = ?1 AND message = ?10)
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
                    delivery_to_number(&line.delivery).0,
                ],
                |row| row.get(0),
            )
            .optional()?;
        self.held.set(self.held.get().map(|count| count.saturating_add(1)));
        Ok(id.map(|id| Line {
            id,
            time: line.time,
            nick: line.nick.to_owned(),
            kind: line.kind.clone(),
            text: line.text.to_owned(),
            is_own: line.is_own,
            is_mention: line.is_mention,
            delivery: line.delivery.clone(),
            note: None,
        }))
    }

    /// The newest lines, or those before a position, from the oldest to the newest.
    pub fn lines(&self, chat: ChatId, before: Option<Position>, limit: u32) -> Result<Vec<Line>> {
        let before = before.unwrap_or(Position { time: i64::MAX, id: i64::MAX });
        let mut lines = self
            .database
            .prepare_cached(&format!(
                "SELECT {LINE} FROM line WHERE chat = ?1 AND (time, id) < (?2, ?3) AND {SHOWN}
                 ORDER BY time DESC, id DESC LIMIT ?4"
            ))?
            .query_map(params![chat.0, before.time, before.id, limit], read_line)?
            .collect::<Result<Vec<_>>>()?;
        lines.reverse();
        Ok(lines)
    }

    /// The lines after a position, from the oldest to the newest.
    pub fn lines_after(&self, chat: ChatId, after: Position, limit: u32) -> Result<Vec<Line>> {
        self.database
            .prepare_cached(&format!(
                "SELECT {LINE} FROM line WHERE chat = ?1 AND (time, id) > (?2, ?3) AND {SHOWN}
                 ORDER BY time, id LIMIT ?4"
            ))?
            .query_map(params![chat.0, after.time, after.id, limit], read_line)?
            .collect()
    }

    /// Notes how far a message has come, and the ID that the server gave it.
    pub fn set_delivery(
        &self,
        line: i64,
        delivery: &Delivery,
        message: Option<&str>,
    ) -> Result<Option<Line>> {
        let (number, reason) = delivery_to_number(delivery);
        let set = |message: Option<&str>| {
            self.database
                .prepare_cached(&format!(
                    "UPDATE OR IGNORE line
                     SET delivery = ?2, reason = ?3, message = coalesce(?4, message) WHERE id = ?1
                     RETURNING {LINE}"
                ))?
                .query_row(params![line, number, reason, message], read_line)
                .optional()
        };
        // The server can have sent the message again from its history.
        Ok(match set(message)? {
            None if message.is_some() => set(None)?,
            line => line,
        })
    }

    pub fn line(&self, chat: ChatId, line: i64) -> Result<Option<Line>> {
        self.database
            .prepare_cached(&format!(
                "SELECT {LINE} FROM line WHERE id = ?2 AND chat = ?1 AND {SHOWN}"
            ))?
            .query_row([chat.0, line], read_line)
            .optional()
    }

    pub fn delete_line(&self, line: i64) -> Result<()> {
        self.database.prepare_cached("DELETE FROM line WHERE id = ?1")?.execute([line])?;
        Ok(())
    }

    /// The ID of a chat, which can be closed.
    pub fn chat(&self, network: &str, folded: &str) -> Result<Option<ChatId>> {
        self.database
            .prepare_cached(
                "SELECT chat.id FROM chat JOIN network ON network.id = chat.network
                 WHERE network.name = ?1 AND chat.folded = ?2",
            )?
            .query_row([network, folded], |row| row.get(0).map(ChatId))
            .optional()
    }

    /// Deletes a message of a chat for good, and says whether it was there.
    pub fn delete_message(&self, chat: ChatId, line: i64) -> Result<bool> {
        self.together(|change| {
            change.execute(
                "INSERT OR IGNORE INTO deleted (chat, message) SELECT chat, message FROM line
                 WHERE id = ?2 AND chat = ?1 AND message IS NOT NULL",
                [chat.0, line],
            )?;
            let count =
                change.execute("DELETE FROM line WHERE id = ?2 AND chat = ?1", [chat.0, line])?;
            Ok(count > 0)
        })
    }

    /// Removes the text of a message that its sender or an operator deleted. The line stays, and says who it was.
    pub fn delete_for_all(&self, chat: ChatId, message: &str, by: &str) -> Result<Option<Line>> {
        let kind = Kind::Deleted { by: by.to_owned() };
        let (number, who) = kind_to_number(&kind);
        self.database
            .prepare_cached(&format!(
                "UPDATE line SET kind = ?3, who = ?4, text = '', is_mention = 0
                 WHERE chat = ?1 AND message = ?2 AND kind IN (0, 1, 2, 11, 12) RETURNING {LINE}"
            ))?
            .query_row(params![chat.0, message, number, who], read_line)
            .optional()
    }

    /// Saves a line with a note, or removes it from the saved ones without one. Returns the line if it is there.
    pub fn save(&self, line: i64, note: Option<&str>) -> Result<Option<Line>> {
        if let Some(note) = note {
            self.database
                .prepare_cached(
                    "INSERT INTO saved (line, note) SELECT id, ?2 FROM line WHERE id = ?1
                     ON CONFLICT DO UPDATE SET note = excluded.note",
                )?
                .execute(params![line, note])?;
        } else {
            self.database.prepare_cached("DELETE FROM saved WHERE line = ?1")?.execute([line])?;
        }
        self.database
            .prepare_cached(&format!("SELECT {LINE} FROM line WHERE id = ?1"))?
            .query_row([line], read_line)
            .optional()
    }

    pub fn count_saved(&self) -> Result<u32> {
        self.database
            .prepare_cached(&format!(
                "SELECT count(*) FROM saved JOIN line ON line.id = saved.line WHERE {SHOWN}"
            ))?
            .query_row([], |row| row.get(0))
    }

    /// Ends the wait of all messages from the last run of the program. Some of them can be on the server.
    pub fn fail_waiting(&self) -> Result<()> {
        self.database.execute("UPDATE line SET delivery = 3 WHERE delivery = 1", [])?;
        Ok(())
    }

    /// The time of the last line of a chat.
    pub fn last_time(&self, chat: ChatId) -> Result<i64> {
        self.database
            .prepare_cached("SELECT coalesce(max(time), 0) FROM line WHERE chat = ?1")?
            .query_row([chat.0], |row| row.get(0))
    }

    /// Gives this time to the lines that are later than the limit.
    pub fn limit_times(&self, chat: ChatId, limit: i64, time: i64) -> Result<()> {
        self.database.execute(
            "UPDATE line SET time = ?3 WHERE chat = ?1 AND time > ?2",
            params![chat.0, limit, time],
        )?;
        Ok(())
    }

    /// Notes the last line that the user has seen. It never goes back.
    pub fn set_seen(&self, chat: ChatId, line: i64) -> Result<()> {
        self.database
            .prepare_cached("UPDATE chat SET seen = max(seen, ?2) WHERE id = ?1")?
            .execute([chat.0, line])?;
        Ok(())
    }

    /// Makes a line and those after it new again.
    pub fn set_unseen(&self, chat: ChatId, line: i64) -> Result<()> {
        self.database
            .prepare_cached("UPDATE chat SET seen = min(seen, ?2 - 1) WHERE id = ?1")?
            .execute([chat.0, line])?;
        Ok(())
    }

    /// The last line of a chat, or 0.
    pub fn last_line(&self, chat: ChatId) -> Result<i64> {
        self.database
            .prepare_cached("SELECT coalesce(max(id), 0) FROM line WHERE chat = ?1")?
            .query_row([chat.0], |row| row.get(0))
    }

    /// The number of unread messages of other people, and how many of them mention the user.
    pub fn unread(&self, chat: ChatId) -> Result<(u32, u32)> {
        self.database
            .prepare_cached(&format!(
                "SELECT count(*), coalesce(sum(is_mention), 0) FROM line
                 WHERE chat = ?1 AND id > (SELECT seen FROM chat WHERE id = ?1)
                 AND NOT is_own AND kind IN (0, 1, 2, 12) AND {SHOWN}"
            ))?
            .query_row([chat.0], |row| Ok((row.get(0)?, row.get(1)?)))
    }
}

/// Brings a database to the current version.
fn prepare(database: &mut Connection, path: Option<&Path>) -> Result<()> {
    database.pragma_update(None, "journal_mode", "WAL")?;
    database.pragma_update(None, "synchronous", "NORMAL")?;
    database.pragma_update(None, "foreign_keys", true)?;
    // A deleted text does not stay in the file.
    database.pragma_update(None, "secure_delete", true)?;
    extent::allow_shrinking(database)?;
    search::add_functions(database)?;
    let version: usize = database.pragma_query_value(None, "user_version", |row| {
        row.get::<_, i64>(0).map(|version| usize::try_from(version).unwrap_or(usize::MAX))
    })?;
    if version > MIGRATIONS.len() {
        // An older program must not write into the database of a newer one.
        let text = "it belongs to a newer version of Halfop";
        return Err(failure(io::Error::new(io::ErrorKind::Unsupported, text)));
    }
    if let Some(path) = path.filter(|_| (1..MIGRATIONS.len()).contains(&version)) {
        let backup = free_name(path, "backup");
        create_private(&backup).map_err(failure)?;
        database.execute("VACUUM INTO ?1", [backup.to_string_lossy()])?;
    }
    for (index, migration) in MIGRATIONS.iter().enumerate().skip(version) {
        let change = database.transaction()?;
        change.execute_batch(migration)?;
        change.pragma_update(None, "user_version", i64::try_from(index + 1).unwrap_or(i64::MAX))?;
        change.commit()?;
    }
    Ok(())
}

fn failure(error: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(error))
}

/// The file itself is broken, so another attempt fails too.
pub fn is_damage(error: &rusqlite::Error) -> bool {
    // A damaged page can name a place after the end of the file.
    let is_short = error
        .sqlite_error()
        .is_some_and(|error| error.extended_code.get() == rusqlite::ffi::SQLITE_IOERR_SHORT_READ);
    let code = error.sqlite_error_code();
    is_short || matches!(code, Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))
}

/// Creates an empty file that only the user can read, or takes the rights of others from an old one.
fn create_private(path: &Path) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let file = OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    file.set_permissions(Permissions::from_mode(0o600))
}

/// A name beside the database that no file has, such as `history.backup-2026-12-27.db`.
fn free_name(path: &Path, word: &str) -> PathBuf {
    let date = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();
    let name = |number: u32| {
        let number = if number == 1 { String::new() } else { format!("-{number}") };
        path.with_extension(format!("{word}-{date}{number}.db"))
    };
    (1..1000).map(name).find(|path| !path.exists()).unwrap_or_else(|| name(1000))
}

fn delete_backups(path: &Path, most: Duration) {
    let (Some(folder), Some(name)) = (path.parent(), path.file_stem()) else { return };
    let start = format!("{}.backup-", name.to_string_lossy());
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let age = file.metadata().and_then(|data| data.modified()).ok();
        let is_old = age.and_then(|time| time.elapsed().ok()).is_some_and(|age| age > most);
        if is_old && file.file_name().to_string_lossy().starts_with(&start) {
            // Another start tries again.
            let _ = fs::remove_file(file.path());
        }
    }
}

/// Copies the readable rows of a damaged database. Returns the number of the copied lines, and of the lost ones if it
/// is known.
fn copy(from: &Path, to: &Connection) -> Result<(u64, Option<u64>)> {
    /// The rows of one attempt, and the attempts without any row before the end.
    const STEP: i64 = 500;
    const MOST_EMPTY: u32 = 200;
    let old = Connection::open(from)?;
    copy_rows(&old, to, "network", "network");
    // The names are in the indexes too, so a broken page of a small table does not take all messages with it.
    copy_rows(&old, to, "network", "(SELECT id, name FROM network ORDER BY name)");
    copy_rows(&old, to, "server", "server");
    copy_rows(&old, to, "person", "person");
    copy_rows(&old, to, "accepted", "accepted");
    copy_rows(&old, to, "chat", "chat");
    copy_rows(
        &old,
        to,
        "chat",
        "(SELECT id, network, folded, folded AS name, 1 AS is_open,
          substr(folded, 1, 1) IN ('#', '&', '+', '!') AS is_channel
          FROM chat ORDER BY network, folded)",
    );
    copy_rows(&old, to, "deleted", "deleted");
    let columns = common_columns(&old, to, "line", "line");
    let count = "SELECT count(*) FROM line INDEXED BY line_by_time";
    let all = old.query_row(count, [], |row| row.get::<_, i64>(0)).ok();
    let newest = old.query_row("SELECT max(id) FROM line", [], |row| row.get::<_, Option<i64>>(0));
    let end_of_all = newest.as_ref().map_or(i64::MAX - STEP, |newest| newest.unwrap_or_default());
    let (mut copied, mut missing, mut start, mut empty) = (0, 0, 0, 0);
    while start < end_of_all && empty < MOST_EMPTY {
        let end = start + STEP;
        // SQLite can end at a broken place without an error, so only a full step has all its rows.
        let whole = copy_lines(&old, to, &columns, start + 1, end).ok();
        let count = if let Some(count) = whole.filter(|count| i64::try_from(*count) == Ok(STEP)) {
            count
        } else {
            // One broken place hides the rows around it, so each row gets its own attempt.
            let mut count = whole.unwrap_or_default();
            for id in start + 1..=end.min(end_of_all) {
                match copy_lines(&old, to, &columns, id, id) {
                    Ok(one) => count += one,
                    Err(_) => missing += 1,
                }
            }
            count
        };
        empty = if count == 0 { empty + 1 } else { 0 };
        copied += count;
        start = end;
    }
    let lost = match all.and_then(|all| u64::try_from(all).ok()) {
        Some(all) => Some(all.saturating_sub(copied)),
        None => newest.is_ok().then_some(missing),
    };
    copy_rows(&old, to, "saved", "saved");
    // The index of the search is new and has all lines.
    copy_rows(&old, to, "deletion", "(SELECT id, extent FROM deletion)");
    Ok((copied, lost))
}

/// The columns of a table that a source has too. An old file has fewer of them.
fn common_columns(old: &Connection, new: &Connection, table: &str, source: &str) -> Vec<String> {
    let names = |database: &Connection, source: &str| -> Result<Vec<String>> {
        let statement = database.prepare(&format!("SELECT * FROM {source}"))?;
        Ok(statement.column_names().map(str::to_owned).collect())
    };
    let old = names(old, source).unwrap_or_default();
    let new = names(new, table).unwrap_or_default();
    new.into_iter().filter(|name| old.contains(name)).collect()
}

fn copy_rows(old: &Connection, new: &Connection, table: &str, source: &str) {
    let columns = common_columns(old, new, table, source);
    let copy = || -> Result<()> {
        let mut rows = old.prepare(&format!("SELECT {} FROM {source}", columns.join(", ")))?;
        let mut rows = rows.query([])?;
        let mut insert = new.prepare(&insertion(table, &columns))?;
        while let Some(row) = rows.next()? {
            let inserted = insert.execute(params_from_iter(values(row, columns.len())?));
            // The row can belong to another one that is lost.
            if let Err(error) = inserted
                && error.sqlite_error_code() != Some(ErrorCode::ConstraintViolation)
            {
                return Err(error);
            }
        }
        Ok(())
    };
    // The rows before the broken place are there.
    if let Err(error) = copy() {
        tracing::warn!(%error, "a part of the table {table} is lost");
    }
}

fn copy_lines(
    old: &Connection,
    new: &Connection,
    columns: &[String],
    start: i64,
    end: i64,
) -> Result<u64> {
    let names = columns.join(", ");
    let mut rows =
        old.prepare_cached(&format!("SELECT {names} FROM line WHERE id BETWEEN ?1 AND ?2"))?;
    let rows = rows.query_map([start, end], |row| values(row, columns.len()))?;
    let rows = rows.collect::<Result<Vec<_>>>()?;
    let mut insert = new.prepare_cached(&insertion("line", columns))?;
    let mut count = 0;
    for row in rows {
        // A line whose chat is lost has no place.
        count += insert.execute(params_from_iter(row)).unwrap_or_default() as u64;
    }
    Ok(count)
}

fn insertion(table: &str, columns: &[String]) -> String {
    let marks = vec!["?"; columns.len()].join(", ");
    format!("INSERT OR IGNORE INTO {table} ({}) VALUES ({marks})", columns.join(", "))
}

fn values(row: &Row<'_>, count: usize) -> Result<Vec<Value>> {
    (0..count).map(|index| row.get(index)).collect()
}

fn read_line(row: &Row<'_>) -> Result<Line> {
    Ok(Line {
        id: row.get(0)?,
        time: row.get(1)?,
        nick: row.get(2)?,
        kind: number_to_kind(row.get(3)?, row.get(4)?),
        text: row.get(5)?,
        is_own: row.get(6)?,
        is_mention: row.get(7)?,
        delivery: match row.get(8)? {
            1 => Delivery::Waiting,
            2 => Delivery::Failed { reason: row.get::<_, Option<String>>(9)?.unwrap_or_default() },
            3 => Delivery::Unconfirmed,
            _ => Delivery::Sent,
        },
        note: row.get(10)?,
    })
}

const fn delivery_to_number(delivery: &Delivery) -> (i64, Option<&String>) {
    match delivery {
        Delivery::Sent => (0, None),
        Delivery::Waiting => (1, None),
        Delivery::Failed { reason } => (2, Some(reason)),
        Delivery::Unconfirmed => (3, None),
    }
}

fn read_chat(row: &Row<'_>) -> Result<StoredChat> {
    Ok(StoredChat {
        id: ChatId(row.get(0)?),
        name: row.get(1)?,
        is_channel: row.get(2)?,
        seen: row.get(3)?,
        mute: match row.get(4)? {
            0 => None,
            until => {
                Some(Mute { until: (until != NO_END).then_some(until), has_mentions: row.get(5)? })
            }
        },
        section: match (row.get(6)?, row.get(7)?) {
            (Some(place), _) => Section::Pinned { place },
            (None, true) => Section::Detached,
            (None, false) => Section::Network,
        },
        request: row.get(8)?,
    })
}

const fn case_mapping(number: i64) -> CaseMapping {
    match number {
        1 => CaseMapping::Ascii,
        2 => CaseMapping::StrictRfc1459,
        _ => CaseMapping::Rfc1459,
    }
}

/// The numbers are in the database, so they never change. The kinds up to 2 count as unread, and 12 too.
fn kind_to_number(kind: &Kind) -> (i64, Option<Cow<'_, str>>) {
    match kind {
        Kind::Message => (0, None),
        Kind::Action => (1, None),
        Kind::Notice => (2, None),
        Kind::Join => (3, None),
        Kind::Leave => (4, None),
        Kind::Quit => (5, None),
        Kind::Nick => (6, None),
        Kind::Kick { who } => (7, Some(who.into())),
        Kind::Mode => (8, None),
        Kind::Topic => (9, None),
        Kind::Server => (10, None),
        Kind::Service => (11, None),
        Kind::File => (12, None),
        Kind::Deleted { by } => (15, Some(by.into())),
        Kind::Absence { since, is_one } => {
            (if *is_one { 13 } else { 14 }, Some(since.to_string().into()))
        }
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
        12 => Kind::File,
        13 | 14 => {
            let since = who.and_then(|since| since.parse().ok()).unwrap_or_default();
            Kind::Absence { since, is_one: number == 13 }
        }
        15 => Kind::Deleted { by: who.unwrap_or_default() },
        _ => Kind::Message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn line(time: i64, text: &str) -> NewLine<'_> {
        NewLine {
            time,
            nick: "ben",
            account: None,
            kind: Kind::Message,
            text,
            is_own: false,
            is_mention: false,
            message: None,
            delivery: Delivery::Sent,
        }
    }

    /// Gives a new database the form of an old version.
    pub(super) fn go_back(store: &Store, version: usize) {
        const UNDO: [&str; MIGRATIONS.len() - 1] = [
            "",
            "ALTER TABLE chat DROP COLUMN muted_until;",
            "DROP INDEX line_waiting;
             ALTER TABLE line DROP COLUMN delivery; ALTER TABLE line DROP COLUMN reason;
             ALTER TABLE network DROP COLUMN case_mapping;
             ALTER TABLE network DROP COLUMN offline_until;",
            "DROP TRIGGER line_added; DROP TRIGGER line_changed; DROP TRIGGER line_removed;
             DROP VIEW searchable; DROP TABLE search;",
            "DROP TABLE server; ALTER TABLE network DROP COLUMN online_until;
             ALTER TABLE network DROP COLUMN is_online;",
            "ALTER TABLE chat DROP COLUMN mutes_mentions; ALTER TABLE chat DROP COLUMN pin;
             ALTER TABLE chat DROP COLUMN is_detached; ALTER TABLE chat DROP COLUMN position;",
            "DROP TABLE deleted;",
            "DROP TABLE person;",
            "ALTER TABLE chat DROP COLUMN request;
             ALTER TABLE person DROP COLUMN is_accepted; DROP TABLE accepted;",
            "DROP TABLE saved;",
            "DROP INDEX person_ignored; ALTER TABLE person DROP COLUMN is_ignored;",
            "ALTER TABLE chat DROP COLUMN deleted_until; DROP TABLE deletion;
             INSERT INTO search (search, rank) VALUES ('deletemerge', 10);",
        ];
        for undo in UNDO[version - 1..].iter().rev() {
            store.database.execute_batch(undo).unwrap();
        }
        store
            .database
            .pragma_update(None, "user_version", i64::try_from(version).unwrap())
            .unwrap();
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn held_lines_stay_in_memory_until_there_is_room() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let size = || {
            let files = fs::read_dir(folder.path()).unwrap().flatten();
            files.map(|file| file.metadata().unwrap().len()).sum::<u64>()
        };
        let store = Store::open(&path).unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        store.add_line(chat, &line(1, "before")).unwrap();
        store.hold().unwrap();
        let start = size();
        for number in 0..3000 {
            store
                .add_line(chat, &line(2 + number, "a message of some length for the disk"))
                .unwrap();
        }
        // The rule for equal names changes the history too.
        store.fold_again("Test", CaseMapping::Ascii, str::to_owned).unwrap();
        assert_eq!(size(), start);
        assert_eq!(store.held(), Some(3000));
        assert_eq!(store.lines(chat, None, 5000).unwrap().len(), 3001);
        let other = store.reader().unwrap().unwrap();
        assert_eq!(texts(&other.lines(chat, None, 10).unwrap()), ["before"]);
        store.release().unwrap();
        assert_eq!(store.held(), None);
        assert!(size() > start);
        assert_eq!(other.lines(chat, None, 5000).unwrap().len(), 3001);
        store.add_line(chat, &line(9000, "after")).unwrap();
        assert_eq!(texts(&other.lines(chat, None, 1).unwrap()), ["after"]);
    }

    #[test]
    fn a_history_survives_a_restart_and_only_the_user_reads_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("data").join("history.db");
        let store = Store::open(&path).unwrap();
        let chat = store.open_chat("Test", "#rust", "#Rust", true).unwrap();
        store.add_line(chat.id, &line(1, "hello")).unwrap();
        store.set_seen(chat.id, 1).unwrap();
        let mute = Some(Mute { until: Some(9), has_mentions: true });
        store.mute(chat.id, mute).unwrap();
        drop(store);
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let store = Store::open(&path).unwrap();
        let chats = store.open_chats("Test").unwrap();
        assert_eq!(chats, [StoredChat { seen: 1, mute, ..chat }]);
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
        go_back(&store, 1);
        drop(store);
        let chats = Store::open(&path).unwrap().open_chats("Test").unwrap();
        assert_eq!(chats.iter().map(|chat| &*chat.name).collect::<Vec<_>>(), ["#rust", "ben"]);
        let backups = fs::read_dir(folder.path()).unwrap().map(Result::unwrap);
        let backups: Vec<_> = backups
            .filter(|file| file.file_name().to_string_lossy().starts_with("history.backup-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].metadata().unwrap().permissions().mode() & 0o777, 0o600);
        // The copy is still an old database, so an older program can read it.
        let backup = Connection::open(backups[0].path()).unwrap();
        let count: i64 =
            backup.query_row("SELECT count(*) FROM chat", [], |row| row.get(0)).unwrap();
        assert_eq!(count, 3);
        let old = std::time::SystemTime::now() - BACKUP_TIME - Duration::from_secs(1);
        fs::File::open(backups[0].path()).unwrap().set_modified(old).unwrap();
        Store::open(&path).unwrap();
        assert!(!backups[0].path().exists());
    }

    #[test]
    fn a_damaged_history_keeps_what_can_be_read() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let store = Store::open(&path).unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        let text = "word ".repeat(40);
        store.database.execute_batch("BEGIN").unwrap();
        for time in 0..3000 {
            store.add_line(chat, &line(time, &text)).unwrap();
        }
        for id in 1..=3000 {
            store.save(id, Some("")).unwrap();
        }
        store.database.execute_batch("COMMIT; PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        drop(store);
        // Some pages in the middle of the file.
        let mut bytes = fs::read(&path).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle..middle + 5 * 4096].fill(0xa5);
        fs::write(&path, bytes).unwrap();

        // The start only reads the first pages, so the damage shows later.
        let (mut store, repair) = Store::open_or_repair(&path).unwrap();
        assert_eq!(repair, None);
        let error = store.lines(chat, None, 3000).unwrap_err();
        assert!(is_damage(&error), "{error}");
        let repair = store.repair().unwrap();
        assert!((2700..3000).contains(&repair.copied), "{repair:?}");
        assert_eq!(repair.lost, Some(3000 - repair.copied));
        assert!(repair.kept.exists());
        let lines = store.lines(chat, None, 5000).unwrap();
        assert_eq!(lines.len() as u64, repair.copied);
        assert_eq!((lines[0].time, lines[0].id), (0, 1));
        assert!(lines.iter().all(|line| line.note.is_some()), "they are still saved");
        assert!(store.add_line(chat, &line(9999, "new")).unwrap().is_some());

        // Nothing of this file is a database.
        drop(store);
        fs::write(&path, "nonsense ".repeat(9000)).unwrap();
        let (store, repair) = Store::open_or_repair(&path).unwrap();
        let repair = repair.unwrap();
        assert_eq!((repair.copied, repair.lost), (0, None));
        assert!(store.open_chat("Test", "#rust", "#rust", true).is_ok());
    }

    #[test]
    fn each_broken_page_costs_only_its_own_lines() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let store = Store::open(&path).unwrap();
        let chat = store.open_chat("Test", "#rust", "#Rust", true).unwrap().id;
        for time in 0..200 {
            let delivery = if time == 199 { Delivery::Waiting } else { Delivery::Sent };
            store.add_line(chat, &NewLine { delivery, ..line(time, "hello") }).unwrap();
        }
        let page = |name: &str| {
            let find = "SELECT rootpage FROM sqlite_schema WHERE name = ?1";
            let page = store.database.query_row(find, [name], |row| row.get::<_, u32>(0));
            usize::try_from(page.unwrap()).unwrap()
        };
        let pages = ["network", "chat", "line", "line_by_time"].map(page);
        store.database.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        drop(store);
        let good = fs::read(&path).unwrap();
        for (page, copied, name) in [
            (pages[0], 200, "#Rust"),
            // The index only has the name for comparisons.
            (pages[1], 200, "#rust"),
            (pages[2], 0, "#Rust"),
            (pages[3], 200, "#Rust"),
        ] {
            let mut bytes = good.clone();
            bytes[(page - 1) * 4096..page * 4096].fill(0xa5);
            fs::write(&path, bytes).unwrap();
            let mut store = Store::open(&path).unwrap();
            let repair = store.repair().unwrap();
            assert_eq!((repair.copied, repair.lost), (copied, Some(200 - copied)), "page {page}");
            let chats = store.open_chats("Test").unwrap();
            assert_eq!(chats[0].name, name);
            if copied > 0 {
                let last = store.lines(chats[0].id, None, 1).unwrap().remove(0);
                assert_eq!(last.delivery, Delivery::Waiting);
            }
        }
    }

    #[test]
    fn a_message_of_the_user_shows_how_far_it_came() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        let add = |delivery| {
            let line = NewLine { is_own: true, delivery, ..line(1, "hello") };
            store.add_line(chat, &line).unwrap().unwrap()
        };
        let (one, two) = (add(Delivery::Waiting), add(Delivery::Waiting));
        assert_eq!(one.delivery, Delivery::Waiting);
        let sent = store.set_delivery(one.id, &Delivery::Sent, Some("a")).unwrap().unwrap();
        assert_eq!(sent, Line { delivery: Delivery::Sent, ..one.clone() });
        // Another line has this ID already.
        assert!(store.set_delivery(two.id, &Delivery::Sent, Some("a")).unwrap().is_some());
        let three = add(Delivery::Waiting);
        store.fail_waiting().unwrap();
        let delivery = || store.line(chat, three.id).unwrap().unwrap().delivery;
        assert_eq!(delivery(), Delivery::Unconfirmed);
        let failed = Delivery::Failed { reason: "the end".to_owned() };
        store.set_delivery(three.id, &failed, None).unwrap();
        assert_eq!(delivery(), failed);
        store.delete_line(three.id).unwrap();
        assert_eq!(store.lines(chat, None, 9).unwrap().len(), 2);
    }

    #[test]
    fn another_rule_for_names_joins_a_divided_history() {
        let store = Store::in_memory().unwrap();
        let old = store.open_chat("Test", "#a{b}", "#a[b]", true).unwrap().id;
        store.add_line(old, &line(1, "one")).unwrap();
        let new = store.open_chat("Test", "#a[b]", "#a[b]", true).unwrap().id;
        store.add_line(new, &line(2, "two")).unwrap();
        let alone = store.open_chat("Test", "c^", "c~", false).unwrap().id;
        store.fold_again("Test", CaseMapping::Ascii, str::to_ascii_lowercase).unwrap();
        assert_eq!(store.network("Test").unwrap().case_mapping, CaseMapping::Ascii);
        let chats = store.open_chats("Test").unwrap();
        assert_eq!(chats.iter().map(|chat| chat.id).collect::<Vec<_>>(), [new, alone]);
        assert_eq!(texts(&store.lines(new, None, 9).unwrap()), ["one", "two"]);
        assert_eq!(store.open_chat("Test", "c~", "c~", false).unwrap().id, alone);
    }

    #[test]
    fn a_network_can_have_another_name_or_go() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Old", "#rust", "#rust", true).unwrap().id;
        store.add_line(chat, &line(1, "one")).unwrap();
        store.add_line(chat, &NewLine { kind: Kind::Join, ..line(2, "") }).unwrap();
        store.set_offline_until("Old", 7).unwrap();
        store.open_chat("New", "#gone", "#gone", true).unwrap();
        store.rename_network("Old", "New").unwrap();
        assert_eq!(store.open_chats("New").unwrap()[0].id, chat);
        assert_eq!(store.network("New").unwrap().offline_until, 7);
        assert_eq!((store.messages("New").unwrap(), store.messages("Old").unwrap()), (1, 0));
        store.delete_network("New").unwrap();
        assert_eq!(store.lines(chat, None, 9).unwrap(), []);
    }

    #[test]
    fn a_locked_database_delays_the_program_only_a_moment() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let store = Store::open(&path).unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        let other = Connection::open(&path).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let start = std::time::Instant::now();
        let error = store.add_line(chat, &line(1, "one")).unwrap_err();
        assert_eq!(error.sqlite_error_code(), Some(ErrorCode::DatabaseBusy));
        assert!(start.elapsed() < Duration::from_secs(2));
        other.execute_batch("ROLLBACK").unwrap();
        assert!(store.add_line(chat, &line(1, "one")).is_ok());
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
    fn a_deleted_message_never_returns() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Test", "#a{", "#a{", true).unwrap().id;
        let other = store.open_chat("Test", "#a[", "#a[", true).unwrap().id;
        let sent = NewLine { message: Some("m1"), ..line(1, "a secret") };
        let id = store.add_line(chat, &sent).unwrap().unwrap().id;
        store.add_line(chat, &line(2, "stays")).unwrap();
        assert!(!store.delete_message(other, id).unwrap(), "the message is in another chat");
        assert!(store.delete_message(chat, id).unwrap());
        assert!(!store.delete_message(chat, id).unwrap());
        assert_eq!(texts(&store.lines(chat, None, 10).unwrap()), ["stays"]);
        assert_eq!(store.add_line(chat, &sent).unwrap(), None);
        assert!(store.add_line(other, &sent).unwrap().is_some(), "each chat has its own IDs");
        store.delete_message(other, id + 2).unwrap();
        // The two chats become one.
        let fold = |name: &str| name.replace('[', "{");
        store.fold_again("Test", CaseMapping::Rfc1459, fold).unwrap();
        assert_eq!(texts(&store.lines(chat, None, 10).unwrap()), ["stays"]);
        assert_eq!(store.add_line(chat, &sent).unwrap(), None);
    }

    #[test]
    fn a_message_that_is_gone_for_all_leaves_no_text() {
        let store = Store::in_memory().unwrap();
        let chat = store.open_chat("Test", "#rust", "#rust", true).unwrap().id;
        let sent = NewLine { message: Some("m1"), is_mention: true, ..line(1, "ada: a secret") };
        let id = store.add_line(chat, &sent).unwrap().unwrap().id;
        assert_eq!(store.unread(chat).unwrap(), (1, 1));
        let gone = store.delete_for_all(chat, "m1", "dana").unwrap().unwrap();
        assert_eq!(gone.kind, Kind::Deleted { by: "dana".to_owned() });
        assert_eq!((gone.id, gone.nick.as_str(), gone.text.as_str()), (id, "ben", ""));
        assert_eq!(store.unread(chat).unwrap(), (0, 0));
        assert_eq!(store.lines(chat, None, 10).unwrap(), [gone]);
        let wanted = vec![halfop_link::Term::Text("secret".to_owned())];
        let query = halfop_link::Query { wanted, ..halfop_link::Query::default() };
        assert_eq!(store.search(&query, None, 10).unwrap().hits, []);
        assert_eq!(store.delete_for_all(chat, "m1", "dana").unwrap(), None);
        assert_eq!(store.delete_for_all(chat, "m2", "dana").unwrap(), None);
        assert_eq!(store.add_line(chat, &sent).unwrap(), None, "the server cannot bring it back");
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
            Kind::File,
            Kind::Deleted { by: "ben".to_owned() },
            Kind::Absence { since: 1_800_000_000_000, is_one: true },
            Kind::Absence { since: 1_800_000_000_000, is_one: false },
        ];
        for (time, kind) in (0..).zip(&kinds) {
            assert_eq!(kind.is_text(), [0, 1, 2, 12].contains(&kind_to_number(kind).0));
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
