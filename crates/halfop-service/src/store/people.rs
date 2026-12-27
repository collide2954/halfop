//! What the user noted about other people.

use std::collections::HashMap;

use halfop_link::Line;
use rusqlite::{Connection, OptionalExtension, Result, params};

use super::{ChatId, LINE, Store, read_line};

/// Whether a line is visible. The messages of a person are not while the user ignores that person, under each nick of
/// the account and under the nick that the user ignores.
pub const SHOWN: &str = "(is_own OR kind NOT IN (0, 1, 2, 12, 15) OR NOT EXISTS (
    SELECT 1 FROM person JOIN chat ON chat.network = person.network
    JOIN network ON network.id = person.network
    WHERE person.is_ignored AND chat.id = line.chat
    AND person.name = fold_name(case_mapping, iif(is_account, line.account, line.nick))))";

/// The name under which Halfop knows a person again, in the form that is equal for all its spellings.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Account(String),
    /// For someone without an account.
    Nick(String),
}

impl Key {
    const fn parts(&self) -> (bool, &String) {
        match self {
            Self::Account(name) => (true, name),
            Self::Nick(name) => (false, name),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Noted {
    pub note: String,
    pub is_starred: bool,
    /// The user takes private messages from this account.
    pub is_accepted: bool,
    pub is_ignored: bool,
}

impl Store {
    /// All people of a network about whom the user noted something.
    pub fn people(&self, network: &str) -> Result<HashMap<Key, Noted>> {
        self.database
            .prepare_cached(
                "SELECT is_account, person.name, note, is_starred, is_accepted, is_ignored FROM person
                 JOIN network ON network.id = person.network WHERE network.name = ?1",
            )?
            .query_map([network], |row| {
                let name = row.get(1)?;
                let key = if row.get(0)? { Key::Account(name) } else { Key::Nick(name) };
                let (note, is_starred) = (row.get(2)?, row.get(3)?);
                let (is_accepted, is_ignored) = (row.get(4)?, row.get(5)?);
                Ok((key, Noted { note, is_starred, is_accepted, is_ignored }))
            })?
            .collect()
    }

    /// Notes something about a person. Without anything to note, nothing about the person stays.
    pub fn note(&self, network: &str, key: &Key, noted: &Noted) -> Result<()> {
        let (is_account, name) = key.parts();
        if *noted == Noted::default() {
            self.database
                .prepare_cached(
                    "DELETE FROM person WHERE is_account = ?2 AND name = ?3
                     AND network = (SELECT id FROM network WHERE name = ?1)",
                )?
                .execute(params![network, is_account, name])?;
            return Ok(());
        }
        self.database
            .prepare_cached(
                "INSERT INTO person (
                     network, is_account, name, note, is_starred, is_accepted, is_ignored
                 ) SELECT id, ?2, ?3, ?4, ?5, ?6, ?7 FROM network WHERE name = ?1
                 ON CONFLICT DO UPDATE SET note = excluded.note, is_starred = excluded.is_starred,
                 is_accepted = excluded.is_accepted, is_ignored = excluded.is_ignored",
            )?
            .execute(params![
                network,
                is_account,
                name,
                noted.note,
                noted.is_starred,
                noted.is_accepted,
                noted.is_ignored
            ])?;
        Ok(())
    }

    /// The nicks from which the user takes private messages, each with the last address.
    pub fn accepted(&self, network: &str) -> Result<HashMap<String, Option<String>>> {
        self.database
            .prepare_cached(
                "SELECT nick, address FROM accepted JOIN network ON network.id = accepted.network
                 WHERE network.name = ?1",
            )?
            .query_map([network], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub fn accept(&self, network: &str, nick: &str, address: Option<&str>) -> Result<()> {
        self.database
            .prepare_cached(
                "INSERT INTO accepted (network, nick, address)
                 SELECT id, ?2, ?3 FROM network WHERE name = ?1
                 ON CONFLICT DO UPDATE SET address = excluded.address",
            )?
            .execute(params![network, nick, address])?;
        Ok(())
    }

    pub fn forget_accepted(&self, network: &str, nick: &str) -> Result<()> {
        self.database
            .prepare_cached(
                "DELETE FROM accepted
                 WHERE nick = ?2 AND network = (SELECT id FROM network WHERE name = ?1)",
            )?
            .execute([network, nick])?;
        Ok(())
    }

    /// Notes the first line of someone new, or that nobody new waits in this chat.
    pub fn set_request(&self, chat: ChatId, first: Option<i64>) -> Result<()> {
        self.database
            .prepare_cached("UPDATE chat SET request = ?2 WHERE id = ?1")?
            .execute(params![chat.0, first])?;
        Ok(())
    }

    /// Notes the first message in a closed chat, whose sender the user ignores.
    pub fn wait_closed(&self, chat: ChatId, line: i64) -> Result<()> {
        self.database
            .prepare_cached(
                "UPDATE chat SET request = coalesce(request, ?2) WHERE id = ?1 AND NOT is_open",
            )?
            .execute([chat.0, line])?;
        Ok(())
    }

    /// The name of a closed chat with messages that came while the user ignored their sender, and the first of them.
    pub fn waiting_chat(&self, network: &str, folded: &str) -> Result<Option<(String, i64)>> {
        self.database
            .prepare_cached(
                "SELECT chat.name, request FROM chat JOIN network ON network.id = chat.network
                 WHERE network.name = ?1 AND folded = ?2 AND NOT is_open AND request IS NOT NULL",
            )?
            .query_row([network, folded], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
    }

    /// The newest message of a request, which starts with this line.
    pub fn newest_message(&self, chat: ChatId, first: i64) -> Result<Option<Line>> {
        self.database
            .prepare_cached(&format!(
                "SELECT {LINE} FROM line
                 WHERE chat = ?1 AND id >= ?2 AND NOT is_own AND kind IN (0, 1, 2, 12)
                 ORDER BY id DESC LIMIT 1",
            ))?
            .query_row([chat.0, first], read_line)
            .optional()
    }

    /// Removes a line of a chat and all after it. They do not come back from the history of the server.
    pub fn delete_from(&self, chat: ChatId, first: i64) -> Result<()> {
        self.together(|change| {
            change.execute(
                "INSERT OR IGNORE INTO deleted (chat, message) SELECT chat, message FROM line
                 WHERE id >= ?2 AND chat = ?1 AND message IS NOT NULL",
                [chat.0, first],
            )?;
            change.execute("DELETE FROM line WHERE id >= ?2 AND chat = ?1", [chat.0, first])?;
            Ok(())
        })
    }

    /// The account with which someone wrote a line.
    pub fn account_of(&self, line: i64) -> Result<Option<String>> {
        self.database
            .prepare_cached("SELECT account FROM line WHERE id = ?1")?
            .query_row([line], |row| row.get(0))
    }
}

/// Follows another rule for equal names. Of two people that are now the same, the first one stays.
pub fn fold_again(
    database: &Connection,
    network: &str,
    fold: impl Fn(&str) -> String,
) -> Result<()> {
    for (table, column) in [("person", "name"), ("accepted", "nick")] {
        let names: Vec<(i64, String)> = database
            .prepare(&format!(
                "SELECT network, {table}.{column} FROM {table}
                 JOIN network ON network.id = {table}.network WHERE network.name = ?1"
            ))?
            .query_map([network], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_>>()?;
        for (id, name) in names {
            let new = fold(&name);
            if new != name {
                database.execute(
                    &format!(
                        "UPDATE OR IGNORE {table} SET {column} = ?3
                         WHERE network = ?1 AND {column} = ?2"
                    ),
                    params![id, name, new],
                )?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use halfop_irc::CaseMapping;

    use super::super::NewLine;
    use super::super::tests::{go_back, line};
    use super::*;

    fn store() -> Store {
        let store = Store::in_memory().unwrap();
        store.open_chat("Test", "", "", false).unwrap();
        store
    }

    fn noted(note: &str) -> Noted {
        Noted { note: note.to_owned(), ..Noted::default() }
    }

    #[test]
    fn an_account_and_a_nick_with_the_same_name_are_two_people() {
        let store = store();
        let (account, nick) = (Key::Account("ben".to_owned()), Key::Nick("ben".to_owned()));
        store.note("Test", &account, &noted("one")).unwrap();
        store.note("Test", &nick, &noted("other")).unwrap();
        store.note("Test", &account, &noted("first")).unwrap();
        let both = [(account.clone(), noted("first")), (nick.clone(), noted("other"))];
        assert_eq!(store.people("Test").unwrap(), HashMap::from(both));
        assert_eq!(store.people("Other").unwrap(), HashMap::new());
        store.note("Test", &nick, &Noted::default()).unwrap();
        assert_eq!(store.people("Test").unwrap(), HashMap::from([(account, noted("first"))]));
    }

    #[test]
    fn people_with_an_answer_from_before_are_accepted() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let store = Store::open(&path).unwrap();
        for (nick, account, has_answer) in
            [("ben", Some("Ben"), true), ("cleo", None, true), ("dana", Some("dana"), false)]
        {
            let chat = store.open_chat("Test", nick, nick, false).unwrap().id;
            store.add_line(chat, &NewLine { nick, account, ..line(1, "hello") }).unwrap();
            if has_answer {
                store.add_line(chat, &NewLine { is_own: true, ..line(2, "hi") }).unwrap();
            }
        }
        go_back(&store, 9);
        drop(store);
        let store = Store::open(&path).unwrap();
        let ben = Noted { is_accepted: true, ..Noted::default() };
        let people = HashMap::from([(Key::Account("ben".to_owned()), ben)]);
        assert_eq!(store.people("Test").unwrap(), people);
        let nicks = [("ben".to_owned(), None), ("cleo".to_owned(), None)];
        assert_eq!(store.accepted("Test").unwrap(), HashMap::from(nicks));
    }

    #[test]
    fn a_note_follows_another_rule_for_equal_names() {
        let store = store();
        store.note("Test", &Key::Nick("ben[m]".to_owned()), &noted("one")).unwrap();
        store.accept("Test", "ben[m]", Some("b@h")).unwrap();
        store
            .fold_again("Test", CaseMapping::Rfc1459, |name| {
                name.replace('[', "{").replace(']', "}")
            })
            .unwrap();
        let key = Key::Nick("ben{m}".to_owned());
        assert_eq!(store.people("Test").unwrap(), HashMap::from([(key, noted("one"))]));
        let accepted = HashMap::from([("ben{m}".to_owned(), Some("b@h".to_owned()))]);
        assert_eq!(store.accepted("Test").unwrap(), accepted);
    }
}
