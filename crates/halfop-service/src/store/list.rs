//! The places of the chats in the list of the window, and the quiet ones.

use halfop_link::{Mute, Section};
use rusqlite::{Result, params};

use super::{ChatId, NO_END, Store};

impl Store {
    /// Makes a chat quiet, or ends that.
    pub fn mute(&self, chat: ChatId, mute: Option<Mute>) -> Result<()> {
        let until = mute.map_or(0, |mute| mute.until.unwrap_or(NO_END));
        self.database
            .prepare_cached("UPDATE chat SET muted_until = ?2, mutes_mentions = ?3 WHERE id = ?1")?
            .execute(params![chat.0, until, mute.is_some_and(|mute| mute.has_mentions)])?;
        Ok(())
    }

    /// Notes the part of the list in which a chat stands. It keeps its place below its network.
    pub fn set_section(&self, chat: ChatId, section: Section) -> Result<()> {
        let pin = if let Section::Pinned { place } = section { Some(place) } else { None };
        self.database
            .prepare_cached("UPDATE chat SET pin = ?2, is_detached = ?3 WHERE id = ?1")?
            .execute(params![chat.0, pin, section == Section::Detached])?;
        Ok(())
    }

    /// Notes the order of the chats of a network.
    pub fn set_order(&self, chats: impl IntoIterator<Item = ChatId>) -> Result<()> {
        self.together(|database| {
            let mut statement =
                database.prepare_cached("UPDATE chat SET position = ?2 WHERE id = ?1")?;
            for (chat, position) in chats.into_iter().zip(0_i64..) {
                statement.execute([chat.0, position])?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::MIGRATIONS;
    use super::super::tests::go_back;
    use super::*;

    fn open(store: &Store, name: &str) -> ChatId {
        store.open_chat("Test", name, name, name.starts_with('#')).unwrap().id
    }

    fn list(store: &Store) -> Vec<(String, Section)> {
        let chats = store.open_chats("Test").unwrap();
        chats.into_iter().map(|chat| (chat.name, chat.section)).collect()
    }

    fn names(store: &Store) -> Vec<String> {
        list(store).into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn the_user_decides_the_order_and_a_new_chat_is_at_the_end() {
        let store = Store::in_memory().unwrap();
        let [beth, gtk, rust] = ["beth", "#gtk", "#rust"].map(|name| open(&store, name));
        assert_eq!(names(&store), ["beth", "#gtk", "#rust"]);
        store.set_order([rust, beth, gtk]).unwrap();
        open(&store, "carl");
        open(&store, "beth");
        assert_eq!(names(&store), ["#rust", "beth", "#gtk", "carl"]);
        store.close_chat(rust).unwrap();
        open(&store, "#rust");
        assert_eq!(names(&store), ["beth", "#gtk", "carl", "#rust"]);
    }

    #[test]
    fn a_pinned_or_detached_chat_keeps_its_place_until_it_closes() {
        let store = Store::in_memory().unwrap();
        let [gtk, rust] = ["#gtk", "#rust"].map(|name| open(&store, name));
        let sections = [Section::Pinned { place: 3 }, Section::Detached];
        for (chat, section) in [gtk, rust].into_iter().zip(sections) {
            store.set_section(chat, section).unwrap();
        }
        let expected = ["#gtk", "#rust"].map(str::to_owned).into_iter().zip(sections);
        assert_eq!(list(&store), expected.collect::<Vec<_>>());
        for chat in [gtk, rust] {
            store.close_chat(chat).unwrap();
        }
        for name in ["#gtk", "#rust"] {
            open(&store, name);
        }
        assert!(list(&store).iter().all(|(_, section)| *section == Section::Network));
    }

    #[test]
    fn a_quiet_chat_stays_quiet_after_a_restart() {
        let store = Store::in_memory().unwrap();
        let chat = open(&store, "#rust");
        for (until, has_mentions) in [(None, false), (Some(9), true)] {
            let mute = Some(Mute { until, has_mentions });
            store.mute(chat, mute).unwrap();
            assert_eq!(store.open_chats("Test").unwrap()[0].mute, mute);
        }
        store.mute(chat, None).unwrap();
        assert_eq!(store.open_chats("Test").unwrap()[0].mute, None);
    }

    #[test]
    fn an_old_list_has_its_channels_first() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.db");
        let store = Store::open(&path).unwrap();
        for name in ["beth", "#gtk", "carl", "#rust"] {
            open(&store, name);
        }
        let mute = Some(Mute { until: Some(9), has_mentions: false });
        store.mute(open(&store, "#gtk"), mute).unwrap();
        go_back(&store, MIGRATIONS.len() - 1);
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(names(&store), ["#gtk", "#rust", "beth", "carl"]);
        let mute = Some(Mute { until: Some(9), has_mentions: true });
        assert_eq!(store.open_chats("Test").unwrap()[0].mute, mute, "as the button promised");
    }
}
