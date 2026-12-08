//! What the message box does beyond typing: the `@` / `#` / `:` / `/`
//! autocomplete and the built-in commands. The text helpers are pure and unit-tested.

use iced::Task;
use iced::widget::text_editor::{Action, Edit};
use unicode_segmentation::UnicodeSegmentation;

use super::emoji;
use super::message_actions::MsgDone;
use super::nitro::Usable;
use super::permissions::{CREATE_PUBLIC_THREADS, MENTION_EVERYONE, VIEW_CHANNEL};
use super::{App, Done, Message, Ui};
use crate::i18n::{tr, trf};
use crate::net::model::*;
use crate::net::rest::{UploadFile, sanitize_filename};

#[derive(Debug, Clone)]
pub enum ComposeUi {
    /// Moves the highlighted suggestion.
    Move(i32),
    /// Inserts the highlighted suggestion.
    Accept,
    /// Inserts a suggestion that was clicked.
    Pick(usize),
    /// Opens the options of an attachment waiting to be sent.
    OpenFile(usize),
    FileName(String),
    FileDescription(String),
    FileSpoiler,
    SaveFile,
    /// The "+" menu of the message box.
    TogglePlus,
    UploadFiles,
    OpenThread,
    ThreadName(String),
    CreateThread,
    CloseDialog,
}

/// Longest alt text Discord accepts, in characters.
const DESCRIPTION_MAX: usize = 1024;
const SPOILER_PREFIX: &str = "SPOILER_";

/// A dialog opened from the message box.
#[derive(Debug, Clone)]
pub enum Dialog {
    File(FileDialog),
    /// A thread of the channel, not tied to a message.
    Thread {
        channel: ChannelId,
        name: String,
    },
}

/// Longest thread name Discord accepts, in characters.
const THREAD_NAME_MAX: usize = 100;

/// Name, alt text and spoiler mark of an attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDialog {
    pub index: usize,
    pub name: String,
    pub description: String,
    pub spoiler: bool,
}

impl FileDialog {
    pub fn new(index: usize, file: &UploadFile) -> Self {
        let bare = file.name.strip_prefix(SPOILER_PREFIX);
        Self {
            index,
            name: bare.unwrap_or(&file.name).to_owned(),
            description: file.description.clone().unwrap_or_default(),
            spoiler: bare.is_some(),
        }
    }

    /// Writes the choices into `file` (a blank name keeps the old one).
    pub fn apply(&self, file: &mut UploadFile) {
        let old = file.name.strip_prefix(SPOILER_PREFIX).unwrap_or(&file.name);
        let name = match self.name.trim() {
            "" => old.to_owned(),
            n => sanitize_filename(n),
        };
        file.name = if self.spoiler {
            format!("{SPOILER_PREFIX}{name}")
        } else {
            name
        };
        let d = self.description.trim();
        file.description = (!d.is_empty()).then(|| d.to_owned());
    }
}

/// Suggestions listed at once.
pub const MAX_SUGGESTIONS: usize = 8;

/// What is being completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Mention,
    Channel,
    Emoji,
    Command,
}

/// The word being typed before the cursor that opens the autocomplete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub trigger: Trigger,
    pub query: String,
}

/// The token that ends `before` (the cursor's line up to the cursor).
pub fn token(before: &str) -> Option<Token> {
    let word = before.rsplit(char::is_whitespace).next()?;
    // Commands only open a message.
    if let Some(query) = before.strip_prefix('/')
        && word == before
    {
        return Some(Token {
            trigger: Trigger::Command,
            query: query.to_owned(),
        });
    }
    let mut chars = word.chars();
    let trigger = match chars.next()? {
        '@' => Trigger::Mention,
        '#' => Trigger::Channel,
        ':' => Trigger::Emoji,
        _ => return None,
    };
    let query = chars.as_str();
    // `:)` and `a: b` are not emoji; `<:name:id>` never starts a word.
    if trigger == Trigger::Emoji
        && (query.chars().count() < 2
            || !query
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '-')))
    {
        return None;
    }
    Some(Token {
        trigger,
        query: query.to_owned(),
    })
}

/// One line of the autocomplete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    pub detail: String,
    /// What goes into the message box.
    pub insert: String,
    /// What is sent in its place (`<@id>`), when the box shows a name.
    pub wire: Option<String>,
}

/// How well `query` matches one of `names`: 0 prefix, 1 inside, else not.
fn score(query: &str, names: &[&str]) -> Option<u8> {
    let q = query.to_lowercase();
    let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    if lower.iter().any(|n| n.starts_with(&q)) {
        Some(0)
    } else if lower.iter().any(|n| n.contains(&q)) {
        Some(1)
    } else {
        None
    }
}

fn best(mut found: Vec<(u8, Suggestion)>) -> Vec<Suggestion> {
    found.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.label.to_lowercase().cmp(&b.1.label.to_lowercase()))
    });
    found
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(_, s)| s)
        .collect()
}

/// Replaces the names picked from the autocomplete with what Discord
/// expects. Only whole names are replaced, longest first.
pub fn apply_picks(content: &str, picks: &[(String, String)]) -> String {
    let mut sorted: Vec<&(String, String)> = picks.iter().filter(|p| !p.0.is_empty()).collect();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.0.len()));
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    let mut prev: Option<char> = None;
    while let Some(c) = rest.chars().next() {
        let hit = sorted.iter().find(|(shown, _)| {
            if prev.is_some_and(|p| word(p) || p == '<') || !rest.starts_with(shown.as_str()) {
                return false;
            }
            let mut after = rest[shown.len()..].chars();
            match after.next() {
                // A dot inside a username, not the end of a sentence.
                Some('.') => !after.next().is_some_and(word),
                Some(n) => !word(n),
                None => true,
            }
        });
        match hit {
            Some((shown, wire)) => {
                out.push_str(wire);
                prev = shown.chars().last();
                rest = &rest[shown.len()..];
            }
            None => {
                out.push(c);
                prev = Some(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// The commands the client runs itself.
pub const COMMANDS: &[&str] = &[
    "me",
    "nick",
    "shrug",
    "spoiler",
    "tableflip",
    "tts",
    "unflip",
];

fn command_help(name: &str) -> &'static str {
    match name {
        "me" => tr("Displays text with emphasis."),
        "nick" => tr("Changes your nickname in this server."),
        "shrug" => tr("Appends a shrug to your message."),
        "spoiler" => tr("Marks your message as a spoiler."),
        "tableflip" => tr("Appends a table flip to your message."),
        "tts" => tr("Reads the message aloud to everyone in the channel."),
        "unflip" => tr("Appends a table unflip to your message."),
        _ => "",
    }
}

/// What a message that starts with a built-in command does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Send this text instead.
    Text(String),
    /// Send as text-to-speech.
    Tts(String),
    /// Change the server nickname (empty: reset it).
    Nick(String),
}

/// Parses a built-in command; `None` sends `content` as written.
pub fn command(content: &str) -> Option<Command> {
    let rest = content.strip_prefix('/')?;
    let (name, arg) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let arg = arg.trim();
    let after = |tail: &str| Command::Text(format!("{arg} {tail}").trim_start().to_owned());
    Some(match name {
        "shrug" => after("¯\\_(ツ)_/¯"),
        "tableflip" => after("(╯°□°)╯︵ ┻━┻"),
        "unflip" => after("┬─┬ ノ( ゜-゜ノ)"),
        "me" if !arg.is_empty() => Command::Text(format!("_{arg}_")),
        "spoiler" if !arg.is_empty() => Command::Text(format!("||{arg}||")),
        "tts" if !arg.is_empty() => Command::Tts(arg.to_owned()),
        "nick" => Command::Nick(arg.to_owned()),
        _ => return None,
    })
}

/// State of the message box's helpers.
#[derive(Debug, Clone, Default)]
pub struct ComposeState {
    pub suggestions: Vec<Suggestion>,
    pub selected: usize,
    /// Names inserted by the autocomplete, with what to send for them.
    pub picks: Vec<(String, String)>,
    pub dialog: Option<Dialog>,
    /// The "+" menu is open.
    pub plus: bool,
}

/// Picks remembered at once (more mentions than a message can ping).
const MAX_PICKS: usize = 100;

impl ComposeState {
    pub fn close(&mut self) -> bool {
        let open = !self.suggestions.is_empty() || self.plus;
        self.plus = false;
        self.suggestions.clear();
        self.selected = 0;
        open
    }

    pub fn shift(&mut self, by: i32) {
        let n = self.suggestions.len() as i32;
        if n > 0 {
            self.selected = (self.selected as i32 + by).rem_euclid(n) as usize;
        }
    }

    fn remember(&mut self, shown: String, wire: String) {
        self.picks.retain(|p| p.0 != shown);
        if self.picks.len() >= MAX_PICKS {
            self.picks.remove(0);
        }
        self.picks.push((shown, wire));
    }
}

impl From<ComposeUi> for Ui {
    fn from(m: ComposeUi) -> Self {
        Ui::Compose(m)
    }
}

impl App {
    pub(super) fn update_compose(&mut self, u: ComposeUi) -> Task<Message> {
        match u {
            ComposeUi::Move(by) => {
                self.compose.shift(by);
                Task::none()
            }
            ComposeUi::Accept => self.accept_suggestion(self.compose.selected),
            ComposeUi::Pick(i) => self.accept_suggestion(i),
            ComposeUi::OpenFile(i) => {
                if let Some(a) = self.draft.get(i) {
                    self.compose.dialog = Some(Dialog::File(FileDialog::new(i, &a.file)));
                }
                Task::none()
            }
            ComposeUi::FileName(n) => {
                if let Some(Dialog::File(f)) = self.compose.dialog.as_mut() {
                    f.name = n;
                }
                Task::none()
            }
            ComposeUi::FileDescription(d) => {
                if let Some(Dialog::File(f)) = self.compose.dialog.as_mut() {
                    f.description = d.chars().take(DESCRIPTION_MAX).collect();
                }
                Task::none()
            }
            ComposeUi::FileSpoiler => {
                if let Some(Dialog::File(f)) = self.compose.dialog.as_mut() {
                    f.spoiler = !f.spoiler;
                }
                Task::none()
            }
            ComposeUi::SaveFile => {
                if let Some(Dialog::File(f)) = self.compose.dialog.take()
                    && let Some(a) = self.draft.get_mut(f.index)
                {
                    f.apply(&mut a.file);
                }
                Task::none()
            }
            ComposeUi::TogglePlus => {
                let open = !self.compose.plus;
                self.compose.close();
                self.compose.plus = open;
                Task::none()
            }
            ComposeUi::UploadFiles => {
                self.compose.plus = false;
                self.update_ui(Ui::PickFiles)
            }
            ComposeUi::OpenThread => {
                self.compose.plus = false;
                if let Some(channel) = self.open_chan() {
                    self.compose.dialog = Some(Dialog::Thread {
                        channel,
                        name: String::new(),
                    });
                }
                Task::none()
            }
            ComposeUi::ThreadName(n) => {
                if let Some(Dialog::Thread { name, .. }) = self.compose.dialog.as_mut() {
                    *name = n.chars().take(THREAD_NAME_MAX).collect();
                }
                Task::none()
            }
            ComposeUi::CreateThread => self.create_channel_thread(),
            ComposeUi::CloseDialog => {
                self.compose.dialog = None;
                Task::none()
            }
        }
    }

    /// The token at the cursor of the message box.
    fn composer_token(&self) -> Option<Token> {
        let content = self.composer.content();
        let cursor = content.cursor();
        if cursor.selection.is_some() {
            return None;
        }
        let line = content.line(cursor.position.line)?;
        token(line.text.get(..cursor.position.column)?)
    }

    /// Rebuilds the suggestions after the text or the cursor changed.
    pub(super) fn refresh_suggestions(&mut self) {
        let found = match (self.composer_token(), self.open_chan()) {
            (Some(t), Some(c)) => match t.trigger {
                Trigger::Mention => self.mention_suggestions(c, &t.query),
                Trigger::Channel => self.channel_suggestions(c, &t.query),
                Trigger::Emoji => self.emoji_suggestions(&t.query),
                // Only on the first line.
                Trigger::Command if self.composer.content().cursor().position.line == 0 => {
                    command_suggestions(&t.query)
                }
                Trigger::Command => Vec::new(),
            },
            _ => Vec::new(),
        };
        if found != self.compose.suggestions {
            self.compose.selected = 0;
            self.compose.suggestions = found;
        }
    }

    fn accept_suggestion(&mut self, i: usize) -> Task<Message> {
        let (Some(s), Some(t)) = (
            self.compose.suggestions.get(i).cloned(),
            self.composer_token(),
        ) else {
            self.compose.close();
            return Task::none();
        };
        // The trigger character and what was typed after it.
        for _ in 0..=t.query.graphemes(true).count() {
            self.composer.perform(Action::Edit(Edit::Backspace));
        }
        self.composer.insert(&format!("{} ", s.insert));
        if let Some(wire) = s.wire {
            self.compose.remember(s.insert, wire);
        }
        self.compose.close();
        iced::widget::operation::focus(super::actions::composer_id())
    }

    /// Whether the open channel takes new public threads from the user.
    pub fn can_create_thread(&self, c: ChannelId) -> bool {
        self.chat
            .channels
            .get(&c)
            .is_some_and(|ch| ch.kind == ChannelKind::Text)
            && self.chat.channel_permissions(c) & CREATE_PUBLIC_THREADS != 0
    }

    fn create_channel_thread(&mut self) -> Task<Message> {
        let Some(Dialog::Thread { channel, name }) = &self.compose.dialog else {
            return Task::none();
        };
        let (channel, name) = (*channel, name.trim().to_owned());
        let guild = self.chat.channels.get(&channel).and_then(|c| c.guild_id);
        let (false, Some(guild)) = (name.is_empty(), guild) else {
            return Task::none();
        };
        self.compose.dialog = None;
        if self.cfg.mock || !self.can_create_thread(channel) {
            return Task::none();
        }
        let rest = self.rest.clone();
        Task::perform(
            async move { rest.create_channel_thread(channel, &name).await },
            move |r| {
                Message::Done(Done::Msg(MsgDone::ThreadCreated(
                    guild,
                    r.map_err(|e| e.user_message()),
                )))
            },
        )
    }

    /// "/nick": changes (or resets) the user's nickname here.
    pub(super) fn change_nick(&mut self, c: ChannelId, nick: String) -> Task<Message> {
        let Some(g) = self.chat.channels.get(&c).and_then(|c| c.guild_id) else {
            self.toast = Some(tr("Nicknames only exist in servers.").into());
            return Task::none();
        };
        self.composer.clear();
        if self.cfg.mock {
            return Task::none();
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.set_own_nick(g, &nick).await }, |r| {
            Message::Done(match r {
                Ok(()) => Done::Ignored,
                Err(e) => Done::ActionFailed(trf(
                    tr("Could not change the nickname: {error}"),
                    &[("error", &e.user_message())],
                )),
            })
        })
    }

    fn mention_suggestions(&self, c: ChannelId, query: &str) -> Vec<Suggestion> {
        let Some(channel) = self.chat.channels.get(&c) else {
            return Vec::new();
        };
        let guild = channel.guild_id;
        // The people this client knows of here: who wrote, who is in the
        // DM, and the server members seen so far.
        let mut ids: Vec<UserId> = channel.recipients.clone();
        ids.extend(self.chat.me_id());
        if let Some(g) = guild {
            ids.extend(
                self.chat
                    .member_roles
                    .keys()
                    .filter(|(mg, _)| *mg == g)
                    .map(|(_, u)| *u),
            );
        }
        let authors: Vec<&User> = self
            .chat
            .messages
            .get(&c)
            .map(|w| w.messages.iter().map(|m| &m.author).collect())
            .unwrap_or_default();
        let known = ids.iter().filter_map(|id| self.chat.users.get(id));
        let mut seen = std::collections::HashSet::new();
        let mut found = Vec::new();
        for u in authors.into_iter().chain(known) {
            if !seen.insert(u.id) {
                continue;
            }
            let name = self.chat.display_name(guild, u);
            let global = u.global_name.as_deref().unwrap_or_default();
            let Some(rank) = score(query, &[name, &u.username, global]) else {
                continue;
            };
            found.push((
                rank,
                Suggestion {
                    label: name.to_owned(),
                    detail: u.username.clone(),
                    insert: format!("@{}", u.username),
                    wire: Some(format!("<@{}>", u.id)),
                },
            ));
        }
        if let Some(g) = guild {
            let everyone = self.chat.channel_permissions(c) & MENTION_EVERYONE != 0;
            if let Some(g) = self.chat.guild(g) {
                for r in g.roles.iter().filter(|r| r.id.0 != g.id.0) {
                    let Some(rank) = score(query, &[&r.name]) else {
                        continue;
                    };
                    found.push((
                        rank,
                        Suggestion {
                            label: format!("@{}", r.name),
                            detail: String::new(),
                            insert: format!("@{}", r.name),
                            wire: Some(format!("<@&{}>", r.id)),
                        },
                    ));
                }
            }
            if everyone {
                for name in ["everyone", "here"] {
                    if let Some(rank) = score(query, &[name]) {
                        found.push((
                            rank,
                            Suggestion {
                                label: format!("@{name}"),
                                detail: String::new(),
                                insert: format!("@{name}"),
                                wire: None,
                            },
                        ));
                    }
                }
            }
        }
        best(found)
    }

    fn channel_suggestions(&self, c: ChannelId, query: &str) -> Vec<Suggestion> {
        let Some(g) = self.chat.channels.get(&c).and_then(|c| c.guild_id) else {
            return Vec::new();
        };
        let found = self
            .chat
            .channels
            .values()
            .filter(|ch| ch.guild_id == Some(g))
            .filter(|ch| ch.kind.is_textual() || ch.kind == ChannelKind::Voice)
            .filter(|ch| self.chat.channel_permissions(ch.id) & VIEW_CHANNEL != 0)
            .filter_map(|ch| {
                let name = ch.name.as_deref()?;
                Some((
                    score(query, &[name])?,
                    Suggestion {
                        label: format!("#{name}"),
                        detail: String::new(),
                        insert: format!("#{name}"),
                        wire: Some(format!("<#{}>", ch.id)),
                    },
                ))
            })
            .collect();
        best(found)
    }

    /// Custom emoji the user can send here, then Unicode ones.
    fn emoji_suggestions(&self, query: &str) -> Vec<Suggestion> {
        let access = self.nitro_access();
        let mut out = Vec::new();
        for g in emoji::server_sections(&self.chat.guilds, &access) {
            for e in emoji::custom_matching(g, query) {
                if access.emoji(g, e) == Usable::Yes && out.len() < MAX_SUGGESTIONS {
                    out.push(Suggestion {
                        label: format!(":{}:", e.name),
                        detail: g.name.clone(),
                        insert: Emoji::custom(e).composer_text(),
                        wire: None,
                    });
                }
            }
        }
        for e in emoji::search(query) {
            if out.len() >= MAX_SUGGESTIONS {
                break;
            }
            out.push(Suggestion {
                label: format!(
                    "{} :{}:",
                    e.as_str(),
                    e.shortcode().unwrap_or_else(|| e.name())
                ),
                detail: String::new(),
                insert: e.as_str().to_owned(),
                wire: None,
            });
        }
        out
    }
}

fn command_suggestions(query: &str) -> Vec<Suggestion> {
    COMMANDS
        .iter()
        .filter(|c| c.starts_with(query))
        .take(MAX_SUGGESTIONS)
        .map(|c| Suggestion {
            label: format!("/{c}"),
            detail: command_help(c).to_owned(),
            insert: format!("/{c}"),
            wire: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_options_round_trip() {
        let mut file = UploadFile {
            path: "x".into(),
            name: "cat.png".into(),
            size: 1,
            description: None,
        };
        let mut d = FileDialog::new(0, &file);
        d.spoiler = true;
        d.name = "  ".into();
        d.description = "a cat".into();
        d.apply(&mut file);
        assert_eq!(file.name, "SPOILER_cat.png");
        assert_eq!(file.description.as_deref(), Some("a cat"));
        let again = FileDialog::new(0, &file);
        assert!(again.spoiler);
        assert_eq!(again.name, "cat.png");
    }

    #[test]
    fn built_in_commands() {
        assert_eq!(
            command("/shrug oh"),
            Some(Command::Text("oh ¯\\_(ツ)_/¯".into()))
        );
        assert_eq!(command("/me waves"), Some(Command::Text("_waves_".into())));
        assert_eq!(command("/tts hi"), Some(Command::Tts("hi".into())));
        assert_eq!(command("/nick"), Some(Command::Nick(String::new())));
        assert_eq!(command("/me"), None);
        assert_eq!(command("/usr/bin"), None);
        assert_eq!(token("/sh").unwrap().trigger, Trigger::Command);
        assert!(token("a /sh").is_none());
    }

    #[test]
    fn tokens_start_a_word() {
        let t = token("hi @jo").unwrap();
        assert_eq!((t.trigger, t.query.as_str()), (Trigger::Mention, "jo"));
        assert_eq!(token("#").unwrap().trigger, Trigger::Channel);
        assert_eq!(token("so :sm").unwrap().trigger, Trigger::Emoji);
        assert!(token("a@b").is_none());
        assert!(token("@jo ").is_none());
        assert!(token(":)").is_none());
        assert!(token(":a").is_none());
    }

    #[test]
    fn picks_replace_whole_names_only() {
        let picks = vec![
            ("@jo".to_owned(), "<@1>".to_owned()),
            ("@jo.hn".to_owned(), "<@2>".to_owned()),
            ("#general".to_owned(), "<#3>".to_owned()),
        ];
        assert_eq!(
            apply_picks("@jo, @jo.hn @john #general. a@jo", &picks),
            "<@1>, <@2> @john <#3>. a@jo"
        );
    }

    #[test]
    fn selection_wraps_around() {
        let s = Suggestion {
            label: "a".into(),
            detail: String::new(),
            insert: "a".into(),
            wire: None,
        };
        let mut st = ComposeState {
            suggestions: vec![s.clone(), s],
            ..Default::default()
        };
        st.shift(-1);
        assert_eq!(st.selected, 1);
        st.shift(1);
        assert_eq!(st.selected, 0);
        assert!(st.close());
        assert!(!st.close());
    }
}
