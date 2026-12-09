//! Threads: joining, leaving, archiving, locking, renaming and deleting
//! them, and the list of a channel's threads (active and archived).
//! Threads are channels (`ChannelKind::Thread`): opening one is selecting it.

use iced::Task;

use super::permissions::{MANAGE_THREADS, SEND_MESSAGES_IN_THREADS};
use super::{App, Done, Message, Ui, View};
use crate::i18n::{tr, trf};
use crate::net::model::*;
use crate::net::rest::ThreadPatch;

/// Longest thread name Discord accepts, in characters.
pub const NAME_MAX: usize = 100;

#[derive(Debug, Clone)]
pub enum ThreadUi {
    Join(ChannelId),
    Leave(ChannelId),
    Archive(ChannelId, bool),
    Lock(ChannelId, bool),
    /// Starts renaming (the thread bar turns into a text field).
    RenameStart(ChannelId),
    RenameInput(String),
    RenameSubmit,
    RenameCancel,
    /// Asks "Delete this thread?" in the bar.
    DeleteAsk(ChannelId),
    DeleteConfirm(ChannelId),
    DeleteCancel,
    /// Opens a thread from the list: selects it, joining it first when it
    /// is archived and the user may unarchive (sending a message does it).
    Open(ChannelId),
    /// "Continue" on the age-restricted notice of a channel.
    AgeContinue(ChannelId),
}

#[derive(Debug, Clone)]
pub enum ThreadDone {
    Patched(ChannelId, ThreadPatch, Result<(), String>),
    Joined(ChannelId, bool, Result<(), String>),
    Deleted(ChannelId, Result<(), String>),
    Archived {
        generation: u64,
        result: Result<Vec<Channel>, String>,
    },
}

#[derive(Debug, Clone, Default)]
pub struct ThreadState {
    /// The thread being renamed and the text typed so far.
    pub rename: Option<(ChannelId, String)>,
    pub confirm_delete: Option<ChannelId>,
    /// A thread just created: opened as soon as the gateway announces it.
    pub pending_open: Option<ChannelId>,
    /// Age-restricted channels the user chose to continue to (this run).
    pub age_ok: std::collections::HashSet<ChannelId>,
    /// Channel whose archived threads were asked for last.
    pub list_for: Option<ChannelId>,
    pub loading: bool,
    pub error: Option<String>,
    generation: u64,
}

impl ThreadState {
    fn begin_list(&mut self, c: ChannelId) -> u64 {
        self.generation += 1;
        self.list_for = Some(c);
        self.loading = true;
        self.error = None;
        self.generation
    }
}

/// What the current user may do to thread `t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadRights {
    /// Archive, rename, delete: the owner or a thread manager.
    pub manage: bool,
    /// Lock and unlock: thread managers only.
    pub lock: bool,
    pub send: bool,
}

/// Rights over `t` given the permission bits of its parent channel.
pub fn rights(bits: u64, info: ThreadMeta, me: Option<UserId>) -> ThreadRights {
    let manager = bits & MANAGE_THREADS != 0;
    let owner = info.owner_id.is_some() && info.owner_id == me;
    ThreadRights {
        manage: manager || owner,
        lock: manager,
        // A locked thread only takes messages from managers.
        send: bits & SEND_MESSAGES_IN_THREADS != 0 && (!info.locked || manager),
    }
}

/// Why the message box of a thread is closed, if it is.
pub fn composer_notice(info: ThreadMeta, r: ThreadRights) -> Option<String> {
    if info.locked && !r.send {
        Some(tr("This thread is locked.").into())
    } else if !r.send {
        Some(tr("You cannot send messages in this thread.").into())
    } else {
        None
    }
}

impl App {
    /// The open channel when it is a thread.
    pub fn open_thread(&self) -> Option<&Channel> {
        let c = self.chat.channels.get(&self.open_channel()?)?;
        c.thread.is_some().then_some(c)
    }

    /// Whether `c` (or, for a thread, its parent) is age-restricted and
    /// the user has not continued to it yet.
    pub fn age_gated(&self, c: &Channel) -> bool {
        let root = c
            .thread
            .and_then(|_| c.parent_id)
            .and_then(|p| self.chat.channels.get(&p))
            .unwrap_or(c);
        root.nsfw && !self.threads.age_ok.contains(&root.id)
    }

    pub fn thread_rights(&self, t: &Channel) -> ThreadRights {
        let bits = self.chat.channel_permissions(t.id);
        rights(bits, t.thread.unwrap_or_default(), self.chat.me_id())
    }

    pub(super) fn update_thread(&mut self, m: ThreadUi) -> Task<Message> {
        match m {
            ThreadUi::Join(t) => self.join_thread(t, true),
            ThreadUi::Leave(t) => self.join_thread(t, false),
            ThreadUi::Archive(t, a) => self.patch_thread(t, ThreadPatch::Archived(a)),
            ThreadUi::Lock(t, l) => self.patch_thread(t, ThreadPatch::Locked(l)),
            ThreadUi::RenameStart(t) => {
                let name = self
                    .chat
                    .channels
                    .get(&t)
                    .and_then(|c| c.name.clone())
                    .unwrap_or_default();
                self.threads.confirm_delete = None;
                self.threads.rename = Some((t, name));
                Task::none()
            }
            ThreadUi::RenameInput(s) => {
                if let Some((_, n)) = self.threads.rename.as_mut() {
                    *n = s.chars().take(NAME_MAX).collect();
                }
                Task::none()
            }
            ThreadUi::RenameSubmit => {
                let Some((t, n)) = self.threads.rename.take() else {
                    return Task::none();
                };
                let n = n.trim().to_owned();
                if n.is_empty() {
                    return Task::none();
                }
                self.patch_thread(t, ThreadPatch::Name(n))
            }
            ThreadUi::RenameCancel => {
                self.threads.rename = None;
                Task::none()
            }
            ThreadUi::DeleteAsk(t) => {
                self.threads.rename = None;
                self.threads.confirm_delete = Some(t);
                Task::none()
            }
            ThreadUi::DeleteCancel => {
                self.threads.confirm_delete = None;
                Task::none()
            }
            ThreadUi::DeleteConfirm(t) => self.delete_thread(t),
            ThreadUi::AgeContinue(c) => {
                let root = self
                    .chat
                    .channels
                    .get(&c)
                    .and_then(|ch| ch.thread.and(ch.parent_id))
                    .unwrap_or(c);
                self.threads.age_ok.insert(root);
                Task::none()
            }
            ThreadUi::Open(t) => {
                self.panels.open = None;
                self.update_ui(Ui::SelectChannel(t))
            }
        }
    }

    fn thread_of(&self, t: ChannelId) -> Option<&Channel> {
        self.chat.channels.get(&t).filter(|c| c.thread.is_some())
    }

    fn join_thread(&mut self, t: ChannelId, join: bool) -> Task<Message> {
        if self.thread_of(t).is_none() {
            return Task::none();
        }
        if self.cfg.mock {
            return self.on_thread_done(ThreadDone::Joined(t, join, Ok(())));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                if join {
                    rest.join_thread(t).await
                } else {
                    rest.leave_thread(t).await
                }
            },
            move |r| {
                Message::Done(Done::Thread(ThreadDone::Joined(
                    t,
                    join,
                    r.map_err(|e| e.user_message()),
                )))
            },
        )
    }

    fn patch_thread(&mut self, t: ChannelId, patch: ThreadPatch) -> Task<Message> {
        let Some(ch) = self.thread_of(t) else {
            return Task::none();
        };
        let r = self.thread_rights(ch);
        let allowed = match patch {
            ThreadPatch::Locked(_) => r.lock,
            _ => r.manage,
        };
        if !allowed {
            return Task::none();
        }
        if self.cfg.mock {
            return self.on_thread_done(ThreadDone::Patched(t, patch, Ok(())));
        }
        let rest = self.rest.clone();
        let p = patch.clone();
        Task::perform(async move { rest.patch_thread(t, p).await }, move |r| {
            Message::Done(Done::Thread(ThreadDone::Patched(
                t,
                patch.clone(),
                r.map_err(|e| e.user_message()),
            )))
        })
    }

    fn delete_thread(&mut self, t: ChannelId) -> Task<Message> {
        self.threads.confirm_delete = None;
        let Some(ch) = self.thread_of(t) else {
            return Task::none();
        };
        if !self.thread_rights(ch).manage {
            return Task::none();
        }
        if self.cfg.mock {
            return self.on_thread_done(ThreadDone::Deleted(t, Ok(())));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.delete_channel(t).await }, move |r| {
            Message::Done(Done::Thread(ThreadDone::Deleted(
                t,
                r.map_err(|e| e.user_message()),
            )))
        })
    }

    /// Asks for the archived threads of the open channel (thread list).
    pub(super) fn load_threads(&mut self) -> Task<Message> {
        let Some(c) = self.open_chan() else {
            return Task::none();
        };
        // In a thread, list its parent's threads.
        let parent = self
            .chat
            .channels
            .get(&c)
            .filter(|ch| ch.thread.is_some())
            .and_then(|ch| ch.parent_id)
            .unwrap_or(c);
        let generation = self.threads.begin_list(parent);
        if self.cfg.mock {
            return self.on_thread_done(ThreadDone::Archived {
                generation,
                result: Ok(Vec::new()),
            });
        }
        let rest = self.rest.clone();
        Task::perform(
            async move { rest.archived_threads(parent).await },
            move |r| {
                Message::Done(Done::Thread(ThreadDone::Archived {
                    generation,
                    result: r.map_err(|e| e.user_message()),
                }))
            },
        )
    }

    pub(super) fn on_thread_done(&mut self, d: ThreadDone) -> Task<Message> {
        match d {
            ThreadDone::Patched(t, patch, Ok(())) => {
                if let Some(c) = self.chat.channels.get_mut(&t) {
                    match patch {
                        ThreadPatch::Archived(a) => {
                            if let Some(i) = c.thread.as_mut() {
                                i.archived = a;
                            }
                        }
                        ThreadPatch::Locked(l) => {
                            if let Some(i) = c.thread.as_mut() {
                                i.locked = l;
                            }
                        }
                        ThreadPatch::Name(n) => c.name = Some(n),
                    }
                }
            }
            ThreadDone::Patched(_, _, Err(e)) => {
                self.toast = Some(trf(tr("Could not change the thread: {e}"), &[("e", &e)]));
            }
            ThreadDone::Joined(t, joined, Ok(())) => {
                if let Some(i) = self
                    .chat
                    .channels
                    .get_mut(&t)
                    .and_then(|c| c.thread.as_mut())
                {
                    i.joined = joined;
                }
            }
            ThreadDone::Joined(_, _, Err(e)) => {
                self.toast = Some(trf(tr("Could not change the thread: {e}"), &[("e", &e)]));
            }
            ThreadDone::Deleted(t, Ok(())) => return self.forget_thread(t),
            ThreadDone::Deleted(_, Err(e)) => {
                self.toast = Some(trf(tr("Could not delete the thread: {e}"), &[("e", &e)]));
            }
            ThreadDone::Archived { generation, result } => {
                if generation != self.threads.generation {
                    return Task::none();
                }
                self.threads.loading = false;
                match result {
                    Ok(list) => {
                        for c in list {
                            // Keep what the gateway said about a thread we
                            // already know (it may be unarchived by now).
                            self.chat.channels.entry(c.id).or_insert(c);
                        }
                    }
                    Err(e) => self.threads.error = Some(e),
                }
            }
        }
        Task::none()
    }

    /// Drops a deleted thread; when it was open, goes to its channel.
    fn forget_thread(&mut self, t: ChannelId) -> Task<Message> {
        let parent = self.chat.channels.get(&t).and_then(|c| c.parent_id);
        let was_open = self.open_channel() == Some(t);
        self.chat.channels.remove(&t);
        self.chat.messages.remove(&t);
        if !was_open {
            return Task::none();
        }
        let View::Guild { guild, .. } = self.view else {
            return Task::none();
        };
        match parent.filter(|p| self.chat.channels.contains_key(p)) {
            Some(p) => self.update_ui(Ui::SelectChannel(p)),
            None => self.update_ui(Ui::SelectGuild(guild)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(owner: u64, locked: bool) -> ThreadMeta {
        ThreadMeta {
            owner_id: Some(Snowflake(owner)),
            locked,
            ..Default::default()
        }
    }

    #[test]
    fn owner_manages_but_does_not_lock() {
        let r = rights(SEND_MESSAGES_IN_THREADS, info(1, false), Some(Snowflake(1)));
        assert!(r.manage && !r.lock && r.send);
    }

    #[test]
    fn stranger_has_no_rights() {
        let r = rights(SEND_MESSAGES_IN_THREADS, info(1, false), Some(Snowflake(2)));
        assert!(!r.manage && !r.lock && r.send);
    }

    #[test]
    fn locked_closes_the_box_for_non_managers() {
        let i = info(1, true);
        let r = rights(SEND_MESSAGES_IN_THREADS, i, Some(Snowflake(1)));
        assert!(!r.send);
        assert!(composer_notice(i, r).is_some());
        let m = rights(
            MANAGE_THREADS | SEND_MESSAGES_IN_THREADS,
            i,
            Some(Snowflake(2)),
        );
        assert!(m.send && m.lock && composer_notice(i, m).is_none());
    }

    #[test]
    fn missing_send_permission_closes_the_box() {
        let i = info(1, false);
        let r = rights(0, i, Some(Snowflake(1)));
        assert!(composer_notice(i, r).is_some());
    }
}
