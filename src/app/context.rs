//! Right-click menus for users (member list, message authors, DM list)
//! and channels (channel list, DMs), plus the server actions of the rail
//! menu (mark as read, mute, @everyone suppression, copy ID).

use crate::i18n::{tr, trf};
use iced::{Point, Task};

use super::{App, Done, Message, Ui, input};
use crate::net::extras::{self, MuteDuration};
use crate::net::model::*;

/// `meta` key of the folded categories (a JSON list of channel ids).
pub const COLLAPSED_KEY: &str = "collapsed_categories";

/// `meta` key of the servers that hide their muted channels.
pub const HIDE_MUTED_KEY: &str = "hide_muted_guilds";

/// What a context menu is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtxTarget {
    User {
        user: UserId,
        guild: Option<GuildId>,
    },
    Channel(ChannelId),
    /// The server dropdown (header chevron).
    Guild(GuildId),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CtxMenu {
    pub target: CtxTarget,
    pub at: Point,
    /// Index of the row whose submenu is open.
    pub sub: Option<usize>,
}

impl App {
    pub(super) fn update_context(&mut self, u: Ui) -> Option<Task<Message>> {
        if matches!(
            u,
            Ui::MuteChannel(..)
                | Ui::UnmuteChannel(_)
                | Ui::SetChannelLevel(..)
                | Ui::Friends(
                    super::friends::FriendsUi::Message(_)
                        | super::friends::FriendsUi::Add(_)
                        | super::friends::FriendsUi::Remove(_)
                )
                | Ui::Voice(super::voice::VoiceUi::StartCall(_))
                | Ui::Dms(_)
        ) {
            // Picked from a context menu: close it, the usual handler runs.
            self.ctx_menu = None;
            return None;
        }
        Some(match u {
            Ui::ContextOpen(target) => {
                self.close_overlays();
                self.profiles.popout = None;
                self.ctx_menu = Some(CtxMenu {
                    sub: None,
                    target,
                    at: input::cursor(),
                });
                Task::none()
            }
            Ui::MenuSub(s) => {
                if let Some(m) = self.ctx_menu.as_mut() {
                    m.sub = s;
                } else if let Some(m) = self.rail.menu.as_mut() {
                    m.sub = s;
                }
                Task::none()
            }
            Ui::ContextClose => {
                self.ctx_menu = None;
                Task::none()
            }
            Ui::CopyToClipboard(s) => {
                self.ctx_menu = None;
                self.rail.menu = None;
                iced::clipboard::write(s)
            }
            Ui::MentionUser(user) => {
                self.ctx_menu = None;
                let mut text = self.composer.text();
                if !text.is_empty() && !text.ends_with(char::is_whitespace) {
                    text.push(' ');
                }
                text.push_str(&format!("<@{user}> "));
                self.composer.set_text(&text);
                iced::widget::operation::focus(super::actions::composer_id())
            }
            Ui::MarkChannelRead(c) => {
                self.ctx_menu = None;
                self.mark_read(c)
            }
            Ui::MarkGuildRead(g) => {
                self.rail.menu = None;
                self.ctx_menu = None;
                self.mark_guild_read(g)
            }
            Ui::MarkFolderRead(f) => {
                self.rail.menu = None;
                let guilds = self
                    .chat
                    .folders
                    .folder(f)
                    .map(|x| x.guild_ids.clone())
                    .unwrap_or_default();
                Task::batch(
                    guilds
                        .into_iter()
                        .map(|g| self.mark_guild_read(g))
                        .collect::<Vec<_>>(),
                )
            }
            Ui::MarkCategoryRead(cat) => {
                self.ctx_menu = None;
                let ids: Vec<ChannelId> = self
                    .chat
                    .channels
                    .values()
                    .filter(|c| c.parent_id == Some(cat) && c.kind.is_textual())
                    .filter(|c| self.chat.is_unread(c.id) || self.chat.mention_count(c.id) > 0)
                    .map(|c| c.id)
                    .collect();
                Task::batch(
                    ids.into_iter()
                        .map(|c| self.mark_read(c))
                        .collect::<Vec<_>>(),
                )
            }
            Ui::HideMuted(g, hide) => {
                self.rail.menu = None;
                self.ctx_menu = None;
                if hide {
                    self.hide_muted.insert(g);
                } else {
                    self.hide_muted.remove(&g);
                }
                if !self.cfg.mock {
                    let mut ids: Vec<u64> = self.hide_muted.iter().map(|g| g.0).collect();
                    ids.sort_unstable();
                    let json = serde_json::to_string(&ids).unwrap_or_default();
                    if let Err(e) = self.store.set_meta(HIDE_MUTED_KEY, &json) {
                        tracing::warn!(error = %e, "could not save the hidden muted channels");
                    }
                }
                Task::none()
            }
            Ui::SuppressRoles(g, on) => {
                self.rail.menu = None;
                self.ctx_menu = None;
                if on {
                    self.chat.suppress_roles.insert(g);
                } else {
                    self.chat.suppress_roles.remove(&g);
                }
                self.save_guild_settings(g, serde_json::json!({ "suppress_roles": on }))
            }
            Ui::CollapseCategories(g, fold) => {
                self.ctx_menu = None;
                let cats: Vec<ChannelId> = self
                    .chat
                    .channels
                    .values()
                    .filter(|c| c.guild_id == Some(g) && c.kind == ChannelKind::Category)
                    .map(|c| c.id)
                    .collect();
                for c in cats {
                    if fold {
                        self.collapsed.insert(c);
                    } else {
                        self.collapsed.remove(&c);
                    }
                }
                self.save_collapsed();
                Task::none()
            }
            Ui::MuteGuild(g, mute) => {
                let d = mute.then_some(MuteDuration::Forever);
                self.mute_guild(g, d)
            }
            Ui::MuteGuildFor(g, d) => self.mute_guild(g, Some(d)),
            Ui::SuppressEveryone(g, on) => {
                self.rail.menu = None;
                self.ctx_menu = None;
                if on {
                    self.chat.suppress_everyone.insert(g);
                } else {
                    self.chat.suppress_everyone.remove(&g);
                }
                self.save_guild_settings(g, serde_json::json!({ "suppress_everyone": on }))
            }
            _ => return None,
        })
    }

    fn mark_guild_read(&mut self, g: GuildId) -> Task<Message> {
        let ids: Vec<ChannelId> = self
            .chat
            .channels
            .values()
            .filter(|c| c.guild_id == Some(g) && c.kind.is_textual())
            .filter(|c| self.chat.is_unread(c.id) || self.chat.mention_count(c.id) > 0)
            .map(|c| c.id)
            .collect();
        Task::batch(
            ids.into_iter()
                .map(|c| self.mark_read(c))
                .collect::<Vec<_>>(),
        )
    }

    /// Remembers the folded categories across restarts.
    pub(super) fn save_collapsed(&self) {
        if self.cfg.mock {
            return;
        }
        let mut ids: Vec<u64> = self.collapsed.iter().map(|c| c.0).collect();
        ids.sort_unstable();
        match serde_json::to_string(&ids) {
            Ok(json) => {
                if let Err(e) = self.store.set_meta(COLLAPSED_KEY, &json) {
                    tracing::warn!(error = %e, "could not save the folded categories");
                }
            }
            Err(e) => tracing::warn!(error = %e, "could not encode the folded categories"),
        }
    }

    /// `Some(d)` mutes the server for `d`, `None` unmutes it.
    fn mute_guild(&mut self, g: GuildId, d: Option<MuteDuration>) -> Task<Message> {
        self.rail.menu = None;
        self.ctx_menu = None;
        let now = super::now_ms();
        let body = match d {
            Some(d) => {
                self.chat.muted_guilds.insert(g);
                match d.seconds() {
                    Some(s) => {
                        self.chat.guild_mute_end.insert(g, now + s * 1000);
                    }
                    None => {
                        self.chat.guild_mute_end.remove(&g);
                    }
                }
                extras::mute_override(d, now)
            }
            None => {
                self.chat.muted_guilds.remove(&g);
                self.chat.guild_mute_end.remove(&g);
                extras::unmute_override()
            }
        };
        self.save_guild_settings(g, body)
    }

    fn save_guild_settings(&mut self, g: GuildId, body: serde_json::Value) -> Task<Message> {
        if self.cfg.mock {
            return Task::none();
        }
        let rest = self.rest.clone();
        Task::perform(
            async move { rest.patch_guild_settings(Some(g), body).await },
            |r| match r {
                Ok(()) => Message::Done(Done::Ignored),
                Err(e) => Message::Done(Done::ActionFailed(trf(
                    tr("Could not save the server settings: {error}"),
                    &[("error", &e.user_message())],
                ))),
            },
        )
    }
}
