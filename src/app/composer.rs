//! The message box state: a multi-line `text_editor` buffer plus the key
//! bindings that make it behave like the official client (Enter sends,
//! Shift+Enter inserts a newline, Up in an empty box edits the last
//! message), and the per-channel drafts.

use std::collections::HashMap;
use std::sync::Arc;

use iced::keyboard::{Key, key::Named};
use iced::widget::text_editor::{Action, Binding, Content, Edit, KeyPress, Status};

use super::compose::{ComposeUi, Mark};
use super::message::Ui;
use crate::net::model::ChannelId;

/// Drafts kept for channels that are not open (bounded).
const MAX_DRAFTS: usize = 64;

/// Editable text with a cursor (the composer and the inline edit box).
#[derive(Debug, Clone, Default)]
pub struct Composer {
    content: Content,
}

impl Composer {
    pub fn new() -> Self {
        Self::default()
    }

    /// A buffer holding `text`, with the cursor at the end. The text goes
    /// in as a paste so the editor lays it out like typed input.
    pub fn with_text(text: &str) -> Self {
        let mut c = Self::new();
        if !text.is_empty() {
            c.content
                .perform(Action::Edit(Edit::Paste(Arc::new(text.to_owned()))));
        }
        c
    }

    pub fn content(&self) -> &Content {
        &self.content
    }

    pub fn text(&self) -> String {
        self.content.text()
    }

    pub fn is_empty(&self) -> bool {
        self.content.is_empty()
    }

    pub fn clear(&mut self) {
        self.content = Content::new();
    }

    pub fn set_text(&mut self, text: &str) {
        *self = Self::with_text(text);
    }

    /// Applies an editor action; true when it changed the text.
    pub fn perform(&mut self, action: Action) -> bool {
        let edit = action.is_edit();
        self.content.perform(action);
        edit
    }

    /// Inserts `text` at the cursor, replacing any selection.
    pub fn insert(&mut self, text: &str) {
        self.content
            .perform(Action::Edit(Edit::Paste(Arc::new(text.to_owned()))));
    }

    /// Inserts `text` at the end of the buffer (emoji picker).
    pub fn push_str(&mut self, text: &str) {
        self.content.move_to(end_cursor(&self.content));
        self.content
            .perform(Action::Edit(Edit::Paste(Arc::new(text.to_owned()))));
    }
}

fn end_cursor(content: &Content) -> iced::widget::text_editor::Cursor {
    let last = content.line_count().saturating_sub(1);
    // Columns are byte offsets into the line.
    let column = content.line(last).map_or(0, |l| l.text.len());
    iced::widget::text_editor::Cursor {
        position: iced::widget::text_editor::Position { line: last, column },
        selection: None,
    }
}

/// Key bindings shared by the composer and the edit box.
/// `submit` is produced by a plain Enter; Shift+Enter breaks the line.
/// With `up` set, Arrow Up in an empty box produces it.
pub fn key_binding(kp: KeyPress, empty: bool, submit: Ui, up: Option<Ui>) -> Option<Binding<Ui>> {
    if !matches!(kp.status, Status::Focused { .. }) {
        return None;
    }
    match kp.modified_key.as_ref() {
        Key::Named(Named::Enter) => {
            return Some(if kp.modifiers.shift() {
                Binding::Enter
            } else {
                Binding::Custom(submit)
            });
        }
        Key::Named(Named::ArrowUp) if empty && kp.modifiers.is_empty() && up.is_some() => {
            return up.map(Binding::Custom);
        }
        _ => {}
    }
    Binding::from_key_press(kp)
}

/// The message box's bindings: while the autocomplete is open, the arrows
/// move in it and Tab or Enter picks.
pub fn composer_binding(kp: KeyPress, empty: bool, completing: bool) -> Option<Binding<Ui>> {
    if completing && matches!(kp.status, Status::Focused { .. }) && !kp.modifiers.shift() {
        let pick = match kp.modified_key.as_ref() {
            Key::Named(Named::Enter | Named::Tab) => Some(ComposeUi::Accept),
            Key::Named(Named::ArrowUp) => Some(ComposeUi::Move(-1)),
            Key::Named(Named::ArrowDown) => Some(ComposeUi::Move(1)),
            _ => None,
        };
        if let Some(p) = pick {
            return Some(Binding::Custom(p.into()));
        }
    }
    if matches!(kp.status, Status::Focused { .. })
        && kp.modifiers.command()
        && let Key::Character(c) = kp.key.as_ref()
    {
        let mark = match (c, kp.modifiers.shift()) {
            ("b" | "B", false) => Some(Mark::Bold),
            ("i" | "I", false) => Some(Mark::Italic),
            ("u" | "U", false) => Some(Mark::Underline),
            ("x" | "X", true) => Some(Mark::Strike),
            _ => None,
        };
        if let Some(m) = mark {
            return Some(Binding::Custom(ComposeUi::Format(m).into()));
        }
    }
    key_binding(kp, empty, Ui::Send, Some(Ui::EditLast))
}

/// Pane share the box may grow to before it scrolls.
pub const MAX_HEIGHT_FRACTION: f32 = 0.5;

/// Height of one line of composer text (the official client's 22 px).
pub const LINE_HEIGHT: f32 = 22.0;
/// Space above and below the text: one line plus this padding gives the
/// official 44 px box.
pub const PADDING_Y: f32 = 11.0;

/// Limits for the text area *inside* the padding. iced's `text_editor`
/// applies `min_height`/`max_height` to the text and then adds the padding,
/// so a total height passed here would grow the box by the padding again
/// (the old `min_height(46)` with 11 px padding made a 68 px box with the
/// placeholder stuck at the top).
pub fn text_height_limits(window_height: f32) -> (f32, f32) {
    let max_total = (window_height * MAX_HEIGHT_FRACTION).max(120.0);
    (LINE_HEIGHT, (max_total - 2.0 * PADDING_Y).max(LINE_HEIGHT))
}

/// `meta` key of the saved drafts. Not a `pref.` key: logging out deletes
/// them with the rest of the account's data.
pub const DRAFTS_KEY: &str = "drafts";

/// Names picked from the autocomplete, with what to send for them.
pub type Picks = Vec<(String, String)>;

/// One saved draft: channel, text, picks.
type Saved = (u64, String, Picks);

/// Drafts of the channels that are not open.
#[derive(Default)]
pub struct Drafts(HashMap<ChannelId, (String, Picks)>);

/// Drafts are the user's unsent words: never printed.
impl std::fmt::Debug for Drafts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Drafts({})", self.0.len())
    }
}

impl Drafts {
    pub fn save(&mut self, c: ChannelId, text: String, picks: Picks) {
        if text.trim().is_empty() {
            self.0.remove(&c);
        } else {
            if self.0.len() >= MAX_DRAFTS
                && !self.0.contains_key(&c)
                && let Some(k) = self.0.keys().next().copied()
            {
                self.0.remove(&k);
            }
            self.0.insert(c, (text, picks));
        }
    }

    pub fn take(&mut self, c: ChannelId) -> Option<(String, Picks)> {
        self.0.remove(&c)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Everything to keep on disk, `open` being the draft in the box.
    pub fn to_json(&self, open: Option<(ChannelId, String, Picks)>) -> Option<String> {
        let mut all: Vec<Saved> = self
            .0
            .iter()
            .filter(|(c, _)| open.as_ref().is_none_or(|o| o.0 != **c))
            .map(|(c, (t, p))| (c.0, t.clone(), p.clone()))
            .collect();
        if let Some((c, text, picks)) = open
            && !text.trim().is_empty()
        {
            all.push((c.0, text, picks));
        }
        all.sort_by_key(|d| d.0);
        serde_json::to_string(&all).ok()
    }

    pub fn from_json(json: &str) -> Self {
        let saved: Vec<Saved> = serde_json::from_str(json).unwrap_or_default();
        let mut drafts = Self::default();
        for (c, text, picks) in saved {
            drafts.save(crate::net::model::Snowflake(c), text, picks);
        }
        drafts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::{Modifiers, key::Physical};
    use iced::widget::text_editor::Motion;

    fn press(key: Named, modifiers: Modifiers) -> KeyPress {
        KeyPress {
            key: Key::Named(key),
            modified_key: Key::Named(key),
            physical_key: Physical::Unidentified(iced::keyboard::key::NativeCode::Unidentified),
            modifiers,
            text: None,
            status: Status::Focused { is_hovered: false },
        }
    }

    #[test]
    fn enter_sends_shift_enter_breaks_the_line() {
        let b = key_binding(
            press(Named::Enter, Modifiers::empty()),
            false,
            Ui::Send,
            None,
        );
        assert!(matches!(b, Some(Binding::Custom(Ui::Send))));
        let b = key_binding(press(Named::Enter, Modifiers::SHIFT), false, Ui::Send, None);
        assert!(matches!(b, Some(Binding::Enter)));
    }

    #[test]
    fn up_edits_last_only_when_empty() {
        let k = || press(Named::ArrowUp, Modifiers::empty());
        let b = key_binding(k(), true, Ui::Send, Some(Ui::EditLast));
        assert!(matches!(b, Some(Binding::Custom(Ui::EditLast))));
        let b = key_binding(k(), false, Ui::Send, Some(Ui::EditLast));
        assert!(matches!(b, Some(Binding::Move(Motion::Up))));
    }

    #[test]
    fn open_autocomplete_takes_enter() {
        let b = composer_binding(press(Named::Enter, Modifiers::empty()), false, true);
        assert!(matches!(
            b,
            Some(Binding::Custom(Ui::Compose(ComposeUi::Accept)))
        ));
        let b = composer_binding(press(Named::Enter, Modifiers::empty()), false, false);
        assert!(matches!(b, Some(Binding::Custom(Ui::Send))));
    }

    #[test]
    fn unfocused_editor_ignores_keys() {
        let mut k = press(Named::Enter, Modifiers::empty());
        k.status = Status::Active;
        assert!(key_binding(k, false, Ui::Send, None).is_none());
    }

    #[test]
    fn buffer_keeps_newlines_and_appends_at_the_end() {
        let mut c = Composer::with_text("a\nb");
        assert_eq!(c.text(), "a\nb");
        c.push_str("🍕 ");
        assert_eq!(c.text(), "a\nb🍕 ");
        // Non-ASCII lines: cursor columns are byte offsets.
        let mut u = Composer::with_text("é\nü🍕");
        u.push_str("é");
        assert_eq!(u.text(), "é\nü🍕é");
        c.clear();
        assert!(c.is_empty());
        c.perform(Action::Edit(Edit::Insert('x')));
        c.perform(Action::Edit(Edit::Enter));
        c.perform(Action::Edit(Edit::Insert('y')));
        assert_eq!(c.text(), "x\ny");
    }

    #[test]
    fn drafts_are_per_channel_and_bounded() {
        let mut d = Drafts::default();
        for i in 0..100u64 {
            d.save(crate::net::model::Snowflake(i + 1), format!("t{i}"), vec![]);
        }
        assert!(d.len() <= MAX_DRAFTS);
        d.save(crate::net::model::Snowflake(500), "keep".into(), vec![]);
        assert_eq!(
            d.take(crate::net::model::Snowflake(500)).map(|d| d.0),
            Some("keep".to_owned())
        );
        d.save(crate::net::model::Snowflake(501), "  ".into(), vec![]);
        assert!(d.take(crate::net::model::Snowflake(501)).is_none());
    }

    #[test]
    fn drafts_survive_a_restart() {
        let channel = crate::net::model::Snowflake(7);
        let picks = vec![("@jo".to_owned(), "<@1>".to_owned())];
        let json = Drafts::default()
            .to_json(Some((channel, "hi @jo".into(), picks.clone())))
            .unwrap();
        assert_eq!(
            Drafts::from_json(&json).take(channel),
            Some(("hi @jo".to_owned(), picks))
        );
        assert!(Drafts::from_json("garbage").is_empty());
    }
}
