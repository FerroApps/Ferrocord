//! Actions of the message context menu and hover toolbar beyond reply, edit
//! and delete (`app::actions`): pinning and the like.

use iced::Task;

use super::{App, Done, Message, Ui};
use crate::i18n::{tr, trf};
use crate::net::model::*;

#[derive(Debug, Clone)]
pub enum MsgUi {
    Pin(MessageId),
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
}
