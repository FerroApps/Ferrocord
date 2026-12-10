//! The pages of Server Settings beyond Overview and Roles. A page fetches its
//! list only when it is opened. Nothing is changed without an explicit press,
//! and anything destructive asks first. Every page is offered only with the
//! permission Discord asks for, and Discord still has the last word.

mod audit;
mod automod;
mod bans;
mod emojis;
mod files;
mod integrations;
mod invites;
mod members;
mod overview;
mod stickers;

use std::future::Future;

use iced::Task;

pub use audit::{AUDIT_ACTIONS, AuditDone, AuditState, AuditUi};
pub use automod::{AutoModDone, AutoModState, AutoModUi};
pub use bans::{BanDone, BanUi, BansState};
pub use emojis::{EmojiDone, EmojiUi, EmojisState};
pub use files::PickedFile;
pub use integrations::{IntegrationDone, IntegrationUi, IntegrationsState};
pub use invites::{
    INVITE_AGES, INVITE_USES, InviteOpt, InvitesState, ServerInviteDone, ServerInviteUi,
};
pub use members::{MemberDone, MemberUi, MembersState, PRUNE_DAYS};
pub use overview::{AFK_TIMEOUTS, OverviewDone, OverviewUi};
pub use stickers::{StickerDone, StickerUi, StickersState};

use super::guild_admin::admin_error_text;
use super::permissions::{
    BAN_MEMBERS, MANAGE_EXPRESSIONS, MANAGE_GUILD, MANAGE_ROLES, MANAGE_WEBHOOKS, VIEW_AUDIT_LOG,
};
use super::role_admin::SettingsPage;
use super::{App, Done, Message};
use crate::net::model::*;
use crate::net::rest::RestClient;
use crate::net::rest::channel_settings::InviteCode;

/// UI events of these pages.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerUi {
    /// Closes the open confirmation.
    Cancel,
    /// The confirm button of the open confirmation.
    Confirm,
    Bans(BanUi),
    Overview(OverviewUi),
    Emojis(EmojiUi),
    Stickers(StickerUi),
    Invites(ServerInviteUi),
    Members(MemberUi),
    Audit(AuditUi),
    AutoMod(AutoModUi),
    Integrations(IntegrationUi),
}

/// Answers of their REST calls.
#[derive(Debug, Clone)]
pub enum ServerDone {
    Bans(BanDone),
    Overview(OverviewDone),
    Emojis(EmojiDone),
    Stickers(StickerDone),
    Invites(ServerInviteDone),
    Members(MemberDone),
    Audit(AuditDone),
    AutoMod(AutoModDone),
    Integrations(IntegrationDone),
}

/// One option of a drop-down list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice<T> {
    pub value: T,
    pub label: String,
}

impl<T> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// What waits for a confirmation.
#[derive(Debug, Clone, PartialEq)]
pub enum Confirm {
    Unban(UserId),
    DeleteEmoji(Snowflake),
    DeleteSticker(Snowflake),
    RevokeInvite(InviteCode),
    Prune { days: u32, count: u32 },
    DeleteRule(Snowflake),
    DeleteServerHook(Snowflake),
    RemoveIntegration(Snowflake),
}

/// State of the open page; replaced when another page is opened.
#[derive(Debug, Clone, Default)]
pub struct Pages {
    /// A change is on its way.
    pub busy: bool,
    pub error: Option<String>,
    pub confirm: Option<Confirm>,
    pub bans: BansState,
    pub emojis: EmojisState,
    pub stickers: StickersState,
    pub invites: InvitesState,
    pub members: MembersState,
    pub audit: AuditState,
    pub automod: AutoModState,
    pub integrations: IntegrationsState,
}

impl App {
    /// Whether the user may open `page` of the settings of `g`.
    pub fn can_open_page(&self, g: GuildId, page: SettingsPage) -> bool {
        let bits = match page {
            SettingsPage::Overview => MANAGE_GUILD,
            SettingsPage::Roles => MANAGE_ROLES,
            SettingsPage::Emojis | SettingsPage::Stickers => MANAGE_EXPRESSIONS,
            SettingsPage::Members
            | SettingsPage::Invites
            | SettingsPage::AutoMod
            | SettingsPage::Safety => MANAGE_GUILD,
            SettingsPage::Bans => BAN_MEMBERS,
            SettingsPage::AuditLog => VIEW_AUDIT_LOG,
            // Either one: each list asks for its own.
            SettingsPage::Integrations => MANAGE_GUILD | MANAGE_WEBHOOKS,
        };
        self.chat.can_in_guild(g, bits)
    }

    /// The server whose settings are open.
    fn open_settings_guild(&self) -> Option<GuildId> {
        self.admin.settings.as_ref().map(|f| f.guild)
    }

    /// The server, when `page` is the open one and the user may use it.
    fn on_page(&self, page: SettingsPage) -> Option<GuildId> {
        let g = self.open_settings_guild()?;
        (self.admin.page == page && self.can_open_page(g, page)).then_some(g)
    }

    /// Runs one call and brings its answer back; `--mock` answers `mock`
    /// without touching the network.
    fn server_call<T, F>(
        &self,
        guild: GuildId,
        mock: T,
        request: impl FnOnce(RestClient) -> F,
        done: impl Fn(Result<T, String>) -> ServerDone + Send + 'static,
    ) -> Task<Message>
    where
        T: Send + 'static,
        F: Future<Output = crate::error::Result<T>> + Send + 'static,
    {
        let message = move |r| {
            Message::Done(Done::Server {
                guild,
                done: done(r),
            })
        };
        if self.cfg.mock {
            return Task::done(message(Ok(mock)));
        }
        Task::perform(request(self.rest.clone()), move |r| {
            message(r.map_err(|e| admin_error_text(&e)))
        })
    }

    /// Fetches what the page just opened shows.
    pub(super) fn load_page(&mut self, g: GuildId, page: SettingsPage) -> Task<Message> {
        self.admin.server = Pages::default();
        match page {
            SettingsPage::Overview | SettingsPage::Safety => self.load_guild_info(g),
            SettingsPage::Roles | SettingsPage::Emojis | SettingsPage::Stickers => Task::none(),
            SettingsPage::Members => self.load_members(g),
            SettingsPage::Invites => self.load_server_invites(g),
            SettingsPage::Bans => self.load_bans(g),
            SettingsPage::AuditLog => self.load_audit(g, None),
            SettingsPage::AutoMod => self.load_automod(g),
            SettingsPage::Integrations => self.load_integrations(g),
        }
    }

    pub(super) fn update_server(&mut self, u: ServerUi) -> Task<Message> {
        match u {
            ServerUi::Cancel => {
                self.admin.server.confirm = None;
                Task::none()
            }
            ServerUi::Confirm => self.confirm_server_change(),
            ServerUi::Bans(u) => self.update_bans(u),
            ServerUi::Overview(u) => self.update_overview(u),
            ServerUi::Emojis(u) => self.update_emojis(u),
            ServerUi::Stickers(u) => self.update_stickers(u),
            ServerUi::Members(u) => self.update_members(u),
            ServerUi::Audit(u) => self.update_audit(u),
            ServerUi::AutoMod(u) => self.update_automod(u),
            ServerUi::Integrations(u) => self.update_integrations(u),
            ServerUi::Invites(u) => self.update_server_invites(u),
        }
    }

    fn ask(&mut self, c: Confirm) {
        if !self.admin.server.busy {
            self.admin.server.confirm = Some(c);
            self.admin.server.error = None;
        }
    }

    fn confirm_server_change(&mut self) -> Task<Message> {
        let Some(g) = self.open_settings_guild() else {
            return Task::none();
        };
        if self.admin.server.busy {
            return Task::none();
        }
        let Some(confirm) = self.admin.server.confirm.take() else {
            return Task::none();
        };
        match confirm {
            Confirm::Unban(user) => self.unban(g, user),
            Confirm::DeleteEmoji(id) => self.delete_emoji(g, id),
            Confirm::DeleteSticker(id) => self.delete_sticker(g, id),
            Confirm::RevokeInvite(code) => self.revoke_server_invite(g, code),
            Confirm::Prune { days, .. } => self.prune(g, days),
            Confirm::DeleteRule(id) => self.delete_rule(g, id),
            Confirm::DeleteServerHook(id) => self.delete_server_hook(g, id),
            Confirm::RemoveIntegration(id) => self.remove_integration(g, id),
        }
    }

    /// Marks a change as being sent.
    fn sending(&mut self) {
        self.admin.server.busy = true;
        self.admin.server.error = None;
    }

    /// Ends a change, keeping the reason when Discord refused it.
    fn answered<T>(&mut self, r: Result<T, String>) -> Option<T> {
        self.admin.server.busy = false;
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.admin.server.error = Some(e);
                None
            }
        }
    }

    pub(super) fn on_server_done(&mut self, guild: GuildId, done: ServerDone) -> Task<Message> {
        // Answers for a server whose settings were closed are dropped.
        if self.open_settings_guild() != Some(guild) {
            return Task::none();
        }
        match done {
            ServerDone::Bans(d) => self.on_bans_done(d),
            ServerDone::Overview(d) => self.on_overview_done(d),
            ServerDone::Emojis(d) => return self.on_emojis_done(guild, d),
            ServerDone::Stickers(d) => return self.on_stickers_done(guild, d),
            ServerDone::Members(d) => return self.on_members_done(guild, d),
            ServerDone::Audit(d) => self.on_audit_done(d),
            ServerDone::AutoMod(d) => self.on_automod_done(d),
            ServerDone::Integrations(d) => self.on_integrations_done(d),
            ServerDone::Invites(d) => self.on_server_invites_done(d),
        }
        Task::none()
    }
}
