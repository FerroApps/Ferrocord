//! Actions of the message context menu and hover toolbar beyond reply, edit
//! and delete (`app::actions`): pinning, "Mark Unread", forwarding and the like.

use iced::Task;

use super::friends::{SwitchTarget, switcher_hits};
use super::permissions::{SEND_MESSAGES, VIEW_CHANNEL};
use super::state::ChatState;
use super::{App, Done, Message, Ui, now_ms};
use crate::i18n::{tr, trf};
use crate::net::model::*;

#[derive(Debug, Clone)]
pub enum MsgUi {
    Pin(MessageId),
    MarkUnread(MessageId),
    /// Opens "Forward To" for a message of the open channel.
    OpenForward(MessageId),
    ForwardQuery(String),
    ForwardNote(String),
    ForwardTo(ChannelId),
    CloseDialog,
}

#[derive(Debug, Clone)]
pub enum MsgDone {
    Pinned(Result<(), String>),
    Forwarded(ChannelId, Result<(), String>),
}

/// The open "Forward To" dialog.
#[derive(Debug, Clone)]
pub struct Forward {
    pub channel: ChannelId,
    pub message: MessageId,
    pub query: String,
    /// The optional message sent after the forward.
    pub note: String,
    pub sent: Vec<ChannelId>,
}

/// State of the message actions.
#[derive(Debug, Clone, Default)]
pub struct MsgState {
    pub forward: Option<Forward>,
}

impl MsgState {
    /// Closes the open dialog; `false` when there was none.
    pub fn close_dialog(&mut self) -> bool {
        self.forward.take().is_some()
    }
}

/// Destinations listed in "Forward To".
const FORWARD_LIMIT: usize = 30;

pub fn forward_search_id() -> iced::widget::Id {
    iced::widget::Id::new("forward-search")
}

/// A destination of "Forward To".
pub struct ForwardTarget {
    pub channel: ChannelId,
    pub label: String,
    pub detail: Option<String>,
}

/// The conversations and channels matching `query` that the user can write
/// in (recent DMs for an empty query).
pub fn forward_targets(chat: &ChatState, query: &str) -> Vec<ForwardTarget> {
    const NEEDED: u64 = VIEW_CHANNEL | SEND_MESSAGES;
    switcher_hits(chat, query, usize::MAX)
        .into_iter()
        .filter_map(|h| match h.target {
            SwitchTarget::Channel(c) if chat.channel_permissions(c) & NEEDED == NEEDED => {
                Some(ForwardTarget {
                    channel: c,
                    label: h.label,
                    detail: h.detail,
                })
            }
            _ => None,
        })
        .take(FORWARD_LIMIT)
        .collect()
}

impl From<MsgUi> for Ui {
    fn from(m: MsgUi) -> Self {
        Ui::Msg(m)
    }
}

/// A message the server has, of a kind people write or a command answers
/// with (not a service line).
pub fn is_regular(m: &crate::net::model::Message) -> bool {
    !m.pending && !m.failed && matches!(m.kind, 0 | 19 | 20 | 23)
}

/// Written messages and replies can be forwarded (not polls, command
/// answers or service lines).
pub fn can_forward(m: &crate::net::model::Message) -> bool {
    is_regular(m) && matches!(m.kind, 0 | 19) && m.extra.as_ref().is_none_or(|e| e.poll.is_none())
}

impl App {
    pub(super) fn update_msg(&mut self, u: MsgUi) -> Task<Message> {
        match u {
            MsgUi::Pin(m) => self.pin(m),
            MsgUi::MarkUnread(m) => self.mark_unread(m),
            MsgUi::OpenForward(m) => self.open_forward(m),
            MsgUi::ForwardQuery(q) => {
                if let Some(f) = self.msg.forward.as_mut() {
                    f.query = q;
                }
                Task::none()
            }
            MsgUi::ForwardNote(n) => {
                if let Some(f) = self.msg.forward.as_mut() {
                    f.note = n;
                }
                Task::none()
            }
            MsgUi::ForwardTo(target) => self.forward_to(target),
            MsgUi::CloseDialog => {
                self.msg.close_dialog();
                Task::none()
            }
        }
    }

    pub(super) fn on_msg_done(&mut self, d: MsgDone) -> Task<Message> {
        match d {
            MsgDone::Pinned(Ok(())) => self.toast = Some(tr("Message pinned.").into()),
            MsgDone::Pinned(Err(e)) => {
                self.toast = Some(trf(tr("Could not pin the message: {e}"), &[("e", &e)]));
            }
            MsgDone::Forwarded(_, Ok(())) => {}
            MsgDone::Forwarded(target, Err(e)) => {
                if let Some(f) = self.msg.forward.as_mut() {
                    f.sent.retain(|c| *c != target);
                }
                self.toast = Some(trf(tr("Could not forward the message: {e}"), &[("e", &e)]));
            }
        }
        Task::none()
    }

    /// The open channel and its message `m`, when it can be acted on.
    fn acting_on(&self, m: MessageId) -> Option<(ChannelId, &crate::net::model::Message)> {
        let c = self.open_chan()?;
        let msg = self.chat.message(c, m).filter(|m| is_regular(m))?;
        Some((c, msg))
    }

    fn pin(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some((c, _)) = self.acting_on(m) else {
            return Task::none();
        };
        if !self.chat.can_pin(c) {
            return Task::none();
        }
        if self.cfg.mock {
            return self.on_msg_done(MsgDone::Pinned(Ok(())));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.pin(c, m).await }, |r| {
            Message::Done(Done::Msg(MsgDone::Pinned(r.map_err(|e| e.user_message()))))
        })
    }

    fn mark_unread(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some(c) = self.open_chan() else {
            return Task::none();
        };
        let Some((last_read, mentions)) = self.chat.mark_unread(c, m) else {
            return Task::none();
        };
        let rs = ReadState {
            last_read: Some(last_read),
            mention_count: mentions,
        };
        let store = self.store.clone();
        let persist = Task::perform(
            async move { store.blocking(move |s| s.set_read_state(c, rs)).await },
            |_| Message::Done(Done::Ignored),
        );
        if self.cfg.mock {
            return persist;
        }
        let rest = self.rest.clone();
        Task::batch([
            persist,
            Task::perform(
                async move { rest.ack_manual(c, last_read, mentions).await },
                |r| match r {
                    Ok(()) => Message::Done(Done::Ignored),
                    Err(e) => Message::Done(Done::ActionFailed(trf(
                        tr("Could not mark the message as unread: {error}"),
                        &[("error", &e.user_message())],
                    ))),
                },
            ),
        ])
    }

    fn open_forward(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some((c, msg)) = self.acting_on(m) else {
            return Task::none();
        };
        if !can_forward(msg) {
            return Task::none();
        }
        self.msg.forward = Some(Forward {
            channel: c,
            message: m,
            query: String::new(),
            note: String::new(),
            sent: Vec::new(),
        });
        iced::widget::operation::focus(forward_search_id())
    }

    fn forward_to(&mut self, target: ChannelId) -> Task<Message> {
        let Some(f) = self.msg.forward.as_mut() else {
            return Task::none();
        };
        if f.sent.contains(&target) {
            return Task::none();
        }
        f.sent.push(target);
        let (source, message, note) = (f.channel, f.message, f.note.trim().to_owned());
        if self.cfg.mock {
            return Task::none();
        }
        let guild = self.chat.channels.get(&source).and_then(|c| c.guild_id);
        let nonce = || Snowflake::from_timestamp_ms(now_ms(), fastrand::u64(0..4096)).to_string();
        let (first, second) = (nonce(), nonce());
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.forward_message(target, source, guild, message, &first)
                    .await?;
                if !note.is_empty() {
                    rest.send_message(target, &note, &second, None).await?;
                }
                Ok::<(), crate::error::Error>(())
            },
            move |r| {
                Message::Done(Done::Msg(MsgDone::Forwarded(
                    target,
                    r.map_err(|e| e.user_message()),
                )))
            },
        )
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::config::Config;
    use crate::mock;

    /// A mock app with the DM with Alice open (every permission) and the id
    /// of its newest message.
    pub fn dm() -> (App, MessageId) {
        let mut a = App::boot(Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::SelectHome));
        let _ = a.update(Message::Ui(Ui::SelectChannel(mock::DM_ALICE)));
        let id = a.chat.messages[&mock::DM_ALICE]
            .messages
            .iter()
            .rev()
            .find(|m| is_regular(m))
            .expect("a message")
            .id;
        (a, id)
    }

    pub fn send(a: &mut App, u: MsgUi) {
        let _ = a.update(Message::Ui(u.into()));
    }

    #[test]
    fn pinning_closes_the_menu_and_says_so() {
        let (mut a, m) = dm();
        let _ = a.update(Message::Ui(Ui::ContextMenu(m)));
        let _ = crate::ui::view(&a);
        send(&mut a, MsgUi::Pin(m));
        assert!(a.menu.is_none());
        assert_eq!(a.toast.as_deref(), Some(tr("Message pinned.")));
    }

    #[test]
    fn mark_unread_holds_until_the_channel_is_read_again() {
        let (mut a, m) = dm();
        send(&mut a, MsgUi::MarkUnread(m));
        assert!(a.chat.is_unread(mock::DM_ALICE));
        assert_eq!(a.chat.held_unread, Some(mock::DM_ALICE));
        assert_eq!(a.chat.new_marker.map(|n| n.channel), Some(mock::DM_ALICE));
        // Getting the focus back does not read it behind the user's back.
        let _ = a.update(Message::Ui(Ui::WindowFocus(true)));
        assert!(a.chat.is_unread(mock::DM_ALICE));
        // "Mark as read" on the bar does.
        let _ = a.update(Message::Ui(Ui::DismissNew));
        assert!(!a.chat.is_unread(mock::DM_ALICE));
        assert_eq!(a.chat.held_unread, None);
    }

    #[test]
    fn forwarding_marks_each_destination_once_and_escape_closes() {
        let (mut a, m) = dm();
        send(&mut a, MsgUi::OpenForward(m));
        let _ = crate::ui::view(&a);
        let target = forward_targets(&a.chat, "")
            .first()
            .map(|t| t.channel)
            .expect("a recent conversation");
        send(&mut a, MsgUi::ForwardTo(target));
        send(&mut a, MsgUi::ForwardTo(target));
        assert_eq!(
            a.msg.forward.as_ref().map(|f| f.sent.clone()),
            Some(vec![target])
        );
        let _ = a.update(Message::Ui(Ui::Escape));
        assert!(a.msg.forward.is_none());
    }
}
