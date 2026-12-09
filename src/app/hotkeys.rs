//! The official client's navigation and panel shortcuts: Alt+arrows
//! through channels and servers, and the Ctrl shortcuts of the header and
//! composer buttons.

use iced::Task;
use iced::keyboard::{Key, Modifiers, key::Named};

use super::emoji::PickerTarget;
use super::panels::Popover;
use super::settings::{Category, SettingsUi};
use super::{App, Message, Screen, Ui, View};
use crate::net::model::{ChannelId, GuildId};

/// What a shortcut asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hotkey {
    /// Alt+Up / Alt+Down; with Shift only unread channels.
    Channel {
        forward: bool,
        unread: bool,
    },
    /// Ctrl+Alt+Up / Ctrl+Alt+Down.
    Server {
        forward: bool,
    },
    EmojiPicker,
    GifPicker,
    Pins,
    Inbox,
    Search,
    Help,
}

/// The shortcut `key` stands for. `shifted` is the key as typed with the
/// modifiers, so "/" is found on layouts where it needs Shift.
pub fn from_key(key: &Key, shifted: &Key, m: Modifiers) -> Option<Hotkey> {
    if let Key::Named(n @ (Named::ArrowUp | Named::ArrowDown)) = key {
        if !m.alt() {
            return None;
        }
        let forward = *n == Named::ArrowDown;
        if m.command() {
            return (!m.shift()).then_some(Hotkey::Server { forward });
        }
        return Some(Hotkey::Channel {
            forward,
            unread: m.shift(),
        });
    }
    // AltGr reports Ctrl+Alt: never take a typed character for a shortcut.
    if !m.command() || m.alt() {
        return None;
    }
    let is = |k: &Key, c: &str| matches!(k, Key::Character(s) if s.as_str() == c);
    if is(key, "/") || is(shifted, "/") {
        return Some(Hotkey::Help);
    }
    if m.shift() {
        return None;
    }
    let Key::Character(c) = key else {
        return None;
    };
    match c.to_ascii_lowercase().as_str() {
        "e" => Some(Hotkey::EmojiPicker),
        "g" => Some(Hotkey::GifPicker),
        "p" => Some(Hotkey::Pins),
        "i" => Some(Hotkey::Inbox),
        "f" => Some(Hotkey::Search),
        _ => None,
    }
}

/// The next entry after `current` that `wanted` accepts, wrapping around.
/// With no current entry the walk starts at the matching end.
pub fn step<T: Copy + PartialEq>(
    list: &[T],
    current: Option<T>,
    forward: bool,
    wanted: impl Fn(T) -> bool,
) -> Option<T> {
    let len = list.len();
    if len == 0 {
        return None;
    }
    let at = current.and_then(|c| list.iter().position(|x| *x == c));
    let start = match (at, forward) {
        (Some(i), true) => i + 1,
        (Some(i), false) => i + len - 1,
        (None, true) => 0,
        (None, false) => len - 1,
    };
    (0..len)
        .map(|n| {
            let offset = if forward { n } else { len - n };
            list[(start + offset) % len]
        })
        .find(|x| current != Some(*x) && wanted(*x))
}

impl App {
    /// Screens and dialogs that keep the shortcuts to themselves.
    fn hotkeys_blocked(&self) -> bool {
        self.screen() != Screen::Main
            || self.settings_open
            || self.admin.settings.is_some()
            || self.admin.dialog.is_some()
            || self.channel_dialog.is_some()
            || self.member_dialog.is_some()
            || self.friends.switcher.is_some()
            || self.voice.recording.is_some()
    }

    pub(super) fn on_hotkey(&mut self, h: Hotkey) -> Task<Message> {
        if self.hotkeys_blocked() {
            return Task::none();
        }
        match h {
            Hotkey::Channel { forward, unread } => match self.neighbour_channel(forward, unread) {
                Some(c) => self.update_ui(Ui::SelectChannel(c)),
                None => Task::none(),
            },
            Hotkey::Server { forward } => match self.neighbour_server(forward) {
                Some(Some(g)) => self.update_ui(Ui::SelectGuild(g)),
                Some(None) => self.update_ui(Ui::SelectHome),
                None => Task::none(),
            },
            Hotkey::EmojiPicker if self.emoji_picker.is_some() => {
                self.update_ui(Ui::CloseEmojiPicker)
            }
            Hotkey::EmojiPicker if self.open_chan().is_some() => {
                self.update_ui(Ui::OpenEmojiPicker(PickerTarget::Composer))
            }
            Hotkey::GifPicker if self.gif_picker.is_some() => self.update_ui(Ui::CloseGifPicker),
            Hotkey::GifPicker => self.update_ui(Ui::OpenGifPicker),
            Hotkey::Pins if self.open_chan().is_some() => {
                self.update_ui(Ui::TogglePopover(Popover::Pins))
            }
            Hotkey::Inbox => self.update_ui(Ui::TogglePopover(Popover::Inbox)),
            Hotkey::Search => iced::widget::operation::focus(super::actions::search_id()),
            Hotkey::Help => {
                let open = self.update_ui(Ui::OpenSettings);
                let page = self.update_ui(Ui::Settings(SettingsUi::Select(Category::Keybinds)));
                Task::batch([open, page])
            }
            Hotkey::EmojiPicker | Hotkey::Pins => Task::none(),
        }
    }

    fn neighbour_channel(&self, forward: bool, unread: bool) -> Option<ChannelId> {
        let list: Vec<ChannelId> = match self.view {
            View::Home(_) => self.chat.dm_list().iter().map(|c| c.id).collect(),
            View::Guild { guild, .. } => self
                .chat
                .channel_tree(guild)
                .into_iter()
                .flat_map(|(_, kids)| kids)
                .filter(|c| c.kind.is_textual())
                .map(|c| c.id)
                .collect(),
        };
        step(&list, self.open_channel(), forward, |c| {
            !unread
                || self.chat.mention_count(c) > 0
                || (self.chat.is_unread(c) && !self.chat.is_channel_muted(c))
        })
    }

    /// `Some(None)` is the direct messages page.
    fn neighbour_server(&self, forward: bool) -> Option<Option<GuildId>> {
        let mut list: Vec<Option<GuildId>> = vec![None];
        list.extend(
            self.chat
                .folders
                .flat_order()
                .into_iter()
                .filter(|g| self.chat.guild(*g).is_some())
                .map(Some),
        );
        for g in &self.chat.guilds {
            if !list.contains(&Some(g.id)) {
                list.push(Some(g.id));
            }
        }
        let current = match self.view {
            View::Home(_) => None,
            View::Guild { guild, .. } => Some(guild),
        };
        step(&list, Some(current), forward, |_| true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn keys_map_to_shortcuts() {
        let ctrl = Modifiers::COMMAND;
        let up = Key::Named(Named::ArrowUp);
        assert_eq!(
            from_key(&up, &up, Modifiers::ALT | Modifiers::SHIFT),
            Some(Hotkey::Channel {
                forward: false,
                unread: true
            })
        );
        assert_eq!(
            from_key(&up, &up, Modifiers::ALT | ctrl),
            Some(Hotkey::Server { forward: false })
        );
        assert_eq!(from_key(&up, &up, Modifiers::empty()), None);
        assert_eq!(
            from_key(&ch("e"), &ch("e"), ctrl),
            Some(Hotkey::EmojiPicker)
        );
        // AltGr+E types the euro sign.
        assert_eq!(from_key(&ch("e"), &ch("€"), ctrl | Modifiers::ALT), None);
        assert_eq!(
            from_key(&ch("7"), &ch("/"), ctrl | Modifiers::SHIFT),
            Some(Hotkey::Help)
        );
        assert_eq!(from_key(&ch("e"), &ch("e"), Modifiers::empty()), None);
    }

    #[test]
    fn stepping_wraps_and_skips() {
        let list = [1, 2, 3, 4];
        assert_eq!(step(&list, Some(4), true, |_| true), Some(1));
        assert_eq!(step(&list, Some(1), false, |_| true), Some(4));
        assert_eq!(step(&list, Some(1), true, |x| x == 3), Some(3));
        assert_eq!(step(&list, Some(1), false, |x| x == 3), Some(3));
        assert_eq!(step(&list, Some(3), true, |x| x == 3), None);
        assert_eq!(step(&list, None, true, |_| true), Some(1));
        assert_eq!(step(&list, None, false, |_| true), Some(4));
        assert_eq!(step::<u8>(&[], None, true, |_| true), None);
    }
}
