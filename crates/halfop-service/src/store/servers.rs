//! What the history knows about the servers.

use rusqlite::{Result, params};

use super::Store;

/// A server takes only encrypted connections for some time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncryptionRule {
    pub port: u16,
    /// How long the rule holds after each connection.
    pub seconds: i64,
    /// Seconds since 1970.
    pub until: i64,
}

impl Store {
    /// The rules that still hold at this time, in seconds since 1970, each with its server.
    pub fn encryption_rules(&self, now: i64) -> Result<Vec<(String, EncryptionRule)>> {
        self.database
            .prepare("SELECT host, port, seconds, encrypted_until FROM server WHERE encrypted_until > ?1")?
            .query_map([now], |row| {
                let (port, seconds, until) = (row.get(1)?, row.get(2)?, row.get(3)?);
                Ok((row.get(0)?, EncryptionRule { port, seconds, until }))
            })?
            .collect()
    }

    /// Keeps the rule of a server, or forgets it.
    pub fn set_encryption_rule(&self, host: &str, rule: Option<EncryptionRule>) -> Result<()> {
        if let Some(EncryptionRule { port, seconds, until }) = rule {
            self.database
                .prepare_cached("INSERT OR REPLACE INTO server VALUES (?1, ?2, ?3, ?4)")?
                .execute(params![host, port, seconds, until])?;
        } else {
            self.database.execute("DELETE FROM server WHERE host = ?1", [host])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_keeps_the_rules_of_servers_as_long_as_they_hold() {
        let store = Store::in_memory().unwrap();
        let rule = |until| EncryptionRule { port: 6697, seconds: 60, until };
        store.set_encryption_rule("irc.test", Some(rule(50))).unwrap();
        store.set_encryption_rule("irc.test", Some(rule(160))).unwrap();
        store.set_encryption_rule("old.test", Some(rule(100))).unwrap();
        assert_eq!(store.encryption_rules(100).unwrap(), [("irc.test".to_owned(), rule(160))]);
        store.set_encryption_rule("irc.test", None).unwrap();
        assert_eq!(store.encryption_rules(100).unwrap(), []);
    }
}
