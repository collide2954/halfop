//! What the user does with the history as a whole: counting, exporting and deleting.

use halfop_link::{Extent, Notice, Request};
use rusqlite::Result;

use super::{Effect, Hub, WindowId};

/// A part of the history that is about to go, in short steps, so that the connections do not wait.
#[derive(Debug)]
pub(super) struct Deletion {
    /// The window that asked for it. After a restart, nobody waits for the end.
    window: Option<WindowId>,
    id: i64,
    extent: Extent,
    messages: u64,
    phase: Phase,
}

/// The windows know nothing about what comes after the lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Start,
    Lines,
    /// The search gets the lines that stay.
    Index,
    /// The file has places without content.
    Cleaning {
        is_first: bool,
    },
    End,
}

impl Hub {
    pub(super) fn request_history(&mut self, window: WindowId, request: Request) {
        match request {
            Request::Stored => {
                let chats = self.store.chats_with_messages();
                match chats.and_then(|chats| Ok((chats, self.store.size()?))) {
                    Ok((chats, bytes)) => self.answer(window, Notice::Stored { chats, bytes }),
                    Err(error) => self.store_failed(&error),
                }
            }
            Request::Count { extent } => {
                self.effects.push_back(Effect::Count { window, extent });
            }
            Request::Export { extent, format, path } => {
                self.effects.push_back(Effect::Export { window, extent, format, path });
            }
            Request::Erase { extent } => {
                match self.store.start_deletion(&extent, self.now.time.as_millisecond()) {
                    Ok(id) => self.deletions.push_back(Deletion::new(Some(window), id, extent)),
                    Err(error) => self.store_failed(&error),
                }
            }
            _ => {}
        }
    }

    /// Goes on with the deletions that the last background part did not end.
    pub(super) fn load_deletions(&mut self) -> Result<()> {
        let deletions = self.store.deletions()?.into_iter();
        self.deletions = deletions.map(|(id, extent)| Deletion::new(None, id, extent)).collect();
        Ok(())
    }

    /// Does one step of the first deletion.
    pub(super) fn delete_more(&mut self) {
        let Some(mut deletion) = self.deletions.pop_front() else { return };
        // The user often deletes messages because the disk is full. Then they have to leave the disk.
        self.write_held();
        match self.delete_step(&mut deletion) {
            Ok(Phase::End) => {}
            Ok(phase) => {
                deletion.phase = phase;
                self.deletions.push_front(deletion);
            }
            Err(error) => {
                // The next start tries it again. The windows show what is left.
                self.store_failed(&error);
                if matches!(deletion.phase, Phase::Start | Phase::Lines) {
                    self.finish(&deletion);
                }
            }
        }
    }

    /// Does one step, and returns the phase of the next one.
    fn delete_step(&mut self, deletion: &mut Deletion) -> Result<Phase> {
        Ok(match deletion.phase {
            Phase::Start => {
                self.store.prepare_deletion(deletion.id, &deletion.extent)?;
                Phase::Lines
            }
            Phase::Lines => {
                let gone = self.store.delete_some(&deletion.extent)?;
                deletion.messages += gone.messages;
                if gone.lines > 0 {
                    Phase::Lines
                } else {
                    self.finish(deletion);
                    Phase::Index
                }
            }
            Phase::Index if self.store.index_some(deletion.id)? => Phase::Index,
            Phase::Index => Phase::Cleaning { is_first: true },
            Phase::Cleaning { is_first } if self.store.clean_some(is_first)? => {
                Phase::Cleaning { is_first: false }
            }
            Phase::Cleaning { .. } | Phase::End => {
                self.store.end_deletion(deletion.id)?;
                Phase::End
            }
        })
    }

    /// Whether the user deleted the messages from the time of this old line.
    pub(super) fn is_deleted(
        &self,
        index: usize,
        chat: &str,
        line: &halfop_irc::Line,
    ) -> Result<bool> {
        let id = self.chat_id(index, chat);
        id.map_or(Ok(false), |id| self.store.is_deleted(id, line.time.as_millisecond()))
    }

    /// Tells the windows what is gone.
    fn finish(&mut self, deletion: &Deletion) {
        let extent = &deletion.extent;
        for index in 0..self.networks.len() {
            let network = &self.networks[index];
            if extent.network.as_ref().is_some_and(|name| *name != network.settings.name) {
                continue;
            }
            let chats = network.chats.iter().map(|chat| (chat.id, chat.chat.name.clone()));
            for (id, name) in chats.collect::<Vec<_>>() {
                if extent.chat.as_ref().is_some_and(|chat| *chat != name) {
                    continue;
                }
                match self.store.unread(id) {
                    Ok((unread, mentions)) => self.change_chat(index, &name, |chat| {
                        (chat.unread, chat.mentions) = (unread, mentions);
                    }),
                    Err(error) => self.store_failed(&error),
                }
                self.renew_request(index, &name);
            }
        }
        let names: Vec<_> = self.networks.iter().map(|network| &*network.settings.name).collect();
        let result = self.store.forget_names(&names);
        self.check(result);
        for index in 0..self.windows.len() {
            let window = self.windows[index];
            let messages = (deletion.window == Some(window)).then_some(deletion.messages);
            self.answer(window, Notice::Erased { extent: extent.clone(), messages });
        }
    }
}

impl Deletion {
    const fn new(window: Option<WindowId>, id: i64, extent: Extent) -> Self {
        Self { window, id, extent, messages: 0, phase: Phase::Start }
    }
}
