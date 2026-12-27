//! What the user noted about other people.

use std::collections::HashMap;

use rusqlite::{Connection, Result, params};

use super::Store;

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
}

impl Store {
    /// All people of a network about whom the user noted something.
    pub fn people(&self, network: &str) -> Result<HashMap<Key, Noted>> {
        self.database
            .prepare_cached(
                "SELECT is_account, person.name, note, is_starred FROM person
                 JOIN network ON network.id = person.network WHERE network.name = ?1",
            )?
            .query_map([network], |row| {
                let name = row.get(1)?;
                let key = if row.get(0)? { Key::Account(name) } else { Key::Nick(name) };
                Ok((key, Noted { note: row.get(2)?, is_starred: row.get(3)? }))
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
                "INSERT INTO person (network, is_account, name, note, is_starred)
                 SELECT id, ?2, ?3, ?4, ?5 FROM network WHERE name = ?1
                 ON CONFLICT DO UPDATE SET note = excluded.note, is_starred = excluded.is_starred",
            )?
            .execute(params![network, is_account, name, noted.note, noted.is_starred])?;
        Ok(())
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
    let names: Vec<(i64, String)> = database
        .prepare(
            "SELECT network, person.name FROM person JOIN network ON network.id = person.network
             WHERE network.name = ?1",
        )?
        .query_map([network], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_>>()?;
    for (id, name) in names {
        let new = fold(&name);
        if new != name {
            database.execute(
                "UPDATE OR IGNORE person SET name = ?3 WHERE network = ?1 AND name = ?2",
                params![id, name, new],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use halfop_irc::CaseMapping;

    use super::*;

    fn store() -> Store {
        let store = Store::in_memory().unwrap();
        store.open_chat("Test", "", "", false).unwrap();
        store
    }

    fn noted(note: &str) -> Noted {
        Noted { note: note.to_owned(), is_starred: false }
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
    fn a_note_follows_another_rule_for_equal_names() {
        let store = store();
        store.note("Test", &Key::Nick("ben[m]".to_owned()), &noted("one")).unwrap();
        store
            .fold_again("Test", CaseMapping::Rfc1459, |name| {
                name.replace('[', "{").replace(']', "}")
            })
            .unwrap();
        let key = Key::Nick("ben{m}".to_owned());
        assert_eq!(store.people("Test").unwrap(), HashMap::from([(key, noted("one"))]));
    }
}
