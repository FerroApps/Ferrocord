//! "Select Text": a message's text shown in a read-only `text_editor` so
//! any part of it can be selected with the mouse or keyboard and copied
//! with Ctrl+C (the editor copies its own selection), until Escape, a
//! click on "done", another message's selection or a channel switch.
//!
//! The chat itself stays rich text (iced's rich text has no selection);
//! this is the step between "Copy Text" (whole message) and a selectable
//! chat widget. Mentions and emoji show as readable names, like previews.

use iced::Task;
use iced::widget::text_editor::{Action, Content};

use super::{App, Message};
use crate::net::model::{ChannelId, MessageId};

/// Widget id of the selection editor (focused on open, so Ctrl+C works at
/// once).
pub const SELECT_ID: &str = "message-select";

/// The message whose text is being selected.
#[derive(Debug)]
pub struct Selecting {
    pub channel: ChannelId,
    pub message: MessageId,
    pub content: Content,
}

/// User input of the selection mode.
#[derive(Debug, Clone)]
pub enum SelectUi {
    Open(MessageId),
    Action(Action),
    Close,
}

/// Whether the read-only editor applies `a`: everything that moves the
/// cursor or the selection, never an edit (typing, paste, cut, delete).
pub fn applies(a: &Action) -> bool {
    !a.is_edit()
}

impl App {
    pub(super) fn update_select(&mut self, ui: SelectUi) -> Task<Message> {
        match ui {
            SelectUi::Open(m) => self.open_select(m),
            SelectUi::Action(a) => {
                if let Some(s) = self.selecting.as_mut()
                    && applies(&a)
                {
                    s.content.perform(a);
                }
                Task::none()
            }
            SelectUi::Close => {
                self.selecting = None;
                Task::none()
            }
        }
    }

    fn open_select(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some(c) = self.open_chan() else {
            return Task::none();
        };
        let Some(msg) = self.chat.message(c, m) else {
            return Task::none();
        };
        if msg.content.is_empty() {
            return Task::none();
        }
        let guild = self.chat.channels.get(&c).and_then(|ch| ch.guild_id);
        let text = crate::ui::plain_text(self, guild, &msg.content);
        let mut content = Content::with_text(&text);
        // Everything starts selected: Ctrl+C right away copies it all, a
        // click or an arrow key starts a smaller selection.
        content.perform(Action::SelectAll);
        self.selecting = Some(Selecting {
            channel: c,
            message: m,
            content,
        });
        iced::widget::operation::focus(iced::widget::Id::new(SELECT_ID))
    }

    /// The selection of message `m`, if it is the one being selected.
    pub fn selecting(&self, m: MessageId) -> Option<&Selecting> {
        self.selecting.as_ref().filter(|s| s.message == m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::text_editor::{Edit, Motion};
    use std::sync::Arc;

    #[test]
    fn only_moves_and_selections_apply() {
        assert!(applies(&Action::SelectAll));
        assert!(applies(&Action::Select(Motion::Left)));
        assert!(applies(&Action::Move(Motion::End)));
        assert!(applies(&Action::SelectWord));
        assert!(applies(&Action::Click(iced::Point::ORIGIN)));
        assert!(applies(&Action::Drag(iced::Point::ORIGIN)));
        assert!(!applies(&Action::Edit(Edit::Insert('x'))));
        assert!(!applies(&Action::Edit(Edit::Paste(Arc::new("x".into())))));
        assert!(!applies(&Action::Edit(Edit::Backspace)));
        assert!(!applies(&Action::Edit(Edit::Delete)));
        assert!(!applies(&Action::Edit(Edit::Enter)));
    }

    /// Opens the selection on the first message with text in the open
    /// channel of a mock app.
    fn app_selecting() -> (App, MessageId) {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        if a.open_chan().is_none() {
            let _ = a.update(Message::Ui(super::super::Ui::SelectChannel(
                crate::mock::CH_GENERAL,
            )));
        }
        let c = a.open_chan().expect("open channel");
        let m = a.chat.messages[&c]
            .messages
            .iter()
            .find(|m| m.content.contains("<@"))
            .or_else(|| {
                a.chat.messages[&c]
                    .messages
                    .iter()
                    .find(|m| !m.content.is_empty())
            })
            .map(|m| m.id)
            .expect("a message with text");
        let _ = a.update_select(SelectUi::Open(m));
        (a, m)
    }

    #[test]
    fn select_text_opens_read_only_and_closes() {
        let (mut a, m) = app_selecting();
        let s = a.selecting(m).expect("selecting");
        let before = s.content.text();
        assert!(!before.is_empty());
        // Mentions are readable, never raw tokens.
        assert!(!before.contains("<@"), "{before}");
        // Everything starts selected.
        assert_eq!(s.content.selection().as_deref(), Some(before.as_str()));
        let _ = a.update_select(SelectUi::Action(Action::Edit(Edit::Insert('x'))));
        let _ = a.update_select(SelectUi::Action(Action::Move(Motion::DocumentStart)));
        let s = a.selecting(m).expect("still selecting");
        assert_eq!(s.content.text(), before);
        assert_eq!(s.content.selection(), None);
        // Escape leaves the mode.
        let _ = a.update(Message::Ui(super::super::Ui::Escape));
        assert!(a.selecting.is_none());
        // A channel switch ends it.
        let (mut a, m) = app_selecting();
        assert!(a.selecting(m).is_some());
        a.reset_channel_ui();
        assert!(a.selecting.is_none());
    }

    #[test]
    fn the_text_never_changes_and_selections_do() {
        let mut c: Content = Content::with_text("hello world");
        c.perform(Action::SelectAll);
        assert_eq!(c.selection().as_deref(), Some("hello world"));
        for a in [
            Action::Edit(Edit::Insert('x')),
            Action::Edit(Edit::Backspace),
            Action::Move(Motion::Home),
            Action::Select(Motion::WordRight),
        ] {
            if applies(&a) {
                c.perform(a);
            }
        }
        assert_eq!(c.text(), "hello world");
        assert_eq!(c.selection().as_deref(), Some("hello"));
    }
}
