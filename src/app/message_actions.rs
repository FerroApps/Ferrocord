//! Actions of the message context menu and hover toolbar beyond reply, edit
//! and delete (`app::actions`): pinning, "Mark Unread" and the like.

use iced::Task;

use super::{App, Done, Message, Ui};
use crate::i18n::{tr, trf};
use crate::net::model::*;

#[derive(Debug, Clone)]
pub enum MsgUi {
    Pin(MessageId),
    MarkUnread(MessageId),
}

#[derive(Debug, Clone)]
pub enum MsgDone {
    Pinned(Result<(), String>),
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

impl App {
    pub(super) fn update_msg(&mut self, u: MsgUi) -> Task<Message> {
        match u {
            MsgUi::Pin(m) => self.pin(m),
            MsgUi::MarkUnread(m) => self.mark_unread(m),
        }
    }

    pub(super) fn on_msg_done(&mut self, d: MsgDone) -> Task<Message> {
        match d {
            MsgDone::Pinned(Ok(())) => self.toast = Some(tr("Message pinned.").into()),
            MsgDone::Pinned(Err(e)) => {
                self.toast = Some(trf(tr("Could not pin the message: {e}"), &[("e", &e)]));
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
}
