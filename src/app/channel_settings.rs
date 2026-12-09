//! The tabs of Edit Channel beyond the overview. Permissions: the channel's
//! overwrites per role and member, the private switch and "sync with
//! category". Invites: the channel's invites, a new one, copy and revoke.
//! Integrations: webhooks (create, rename, copy URL, delete) and followed
//! channels. A webhook URL is a secret: it only ever goes to the clipboard.
//! Lists are fetched only when their tab is opened. Nothing is changed
//! without an explicit press, and anything destructive (or that removes the
//! user's own access) asks first. As in the official client, only
//! permissions the user has can be changed.

use iced::Task;

use super::channel_admin::{ChannelDialog, ChannelDone, EditForm};
use super::guild_admin::admin_error_text;
use super::permissions::{
    self, CREATE_INSTANT_INVITE, MANAGE_CHANNELS, MANAGE_ROLES, MANAGE_WEBHOOKS, VIEW_CHANNEL,
};
use super::state::ChatState;
use super::{App, Done, Message};
use crate::i18n::tr;
use crate::net::Event;
use crate::net::model::*;
use crate::net::rest::channel_settings::{Invite, InviteCode, Webhook};
use crate::net::rest::guild::invite_url;

/// A list a tab shows, fetched when the tab is opened.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Fetch<T> {
    #[default]
    Idle,
    Loading,
    Ready(Vec<T>),
}

/// UI events of the Invites tab.
#[derive(Debug, Clone, PartialEq)]
pub enum InviteUi {
    Create,
    Copy(InviteCode),
    AskRevoke(InviteCode),
}

/// Answers of the Invites tab's calls.
#[derive(Debug, Clone)]
pub enum InviteDone {
    List(Result<Vec<Invite>, String>),
    Revoked {
        code: InviteCode,
        result: Result<(), String>,
    },
}

/// Longest webhook name Discord accepts.
pub const HOOK_NAME_MAX: usize = 80;

/// UI events of the Integrations tab.
#[derive(Debug, Clone, PartialEq)]
pub enum HookUi {
    /// The name of the webhook to create.
    NewName(String),
    Create,
    /// Starts renaming a webhook (`None` cancels).
    Edit(Option<Snowflake>),
    Rename(String),
    SaveName,
    CopyUrl(Snowflake),
    AskDelete(Snowflake),
}

/// Answers of the Integrations tab's calls.
#[derive(Debug, Clone)]
pub enum HookDone {
    List(Result<Vec<Webhook>, String>),
    Created(Result<Webhook, String>),
    Renamed {
        id: Snowflake,
        name: String,
        result: Result<(), String>,
    },
    Deleted {
        id: Snowflake,
        result: Result<(), String>,
    },
}

/// Pages of the Edit Channel dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChannelTab {
    #[default]
    Overview,
    Permissions,
    Invites,
    Integrations,
}

/// The state of one permission in an overwrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tri {
    Deny,
    Inherit,
    Allow,
}

/// UI events of the Permissions tab.
#[derive(Debug, Clone, PartialEq)]
pub enum PermUi {
    /// Shows (or starts) the overwrite of a role or member.
    Select(TargetChoice),
    Set(u64, Tri),
    /// The "Private Channel" switch: `@everyone` and View Channel.
    Private(bool),
    Reset,
    Save,
    AskRemove,
    AskSync,
}

/// What waits for a confirmation inside the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// Removing the overwrite of a role or member.
    Remove(Snowflake),
    /// Replacing every overwrite with the category's.
    Sync,
    /// A change that takes away the user's own access.
    Lockout(PermChange),
    /// Revoking an invite.
    Revoke(InviteCode),
    /// Deleting a webhook, or unfollowing a channel.
    DeleteHook(Snowflake),
}

/// A change to a channel's overwrites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PermChange {
    Put(PermissionOverwrite),
    Remove(Snowflake),
    Replace(Vec<PermissionOverwrite>),
}

impl PermChange {
    pub fn apply(&self, list: &mut Vec<PermissionOverwrite>) {
        match self {
            Self::Put(o) => match list.iter_mut().find(|x| x.id == o.id) {
                Some(x) => *x = *o,
                None => list.push(*o),
            },
            Self::Remove(id) => list.retain(|x| x.id != *id),
            Self::Replace(all) => list.clone_from(all),
        }
    }
}

/// A role or member an overwrite can belong to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetChoice {
    pub id: Snowflake,
    pub member: bool,
    pub name: String,
}

impl std::fmt::Display for TargetChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

pub fn tri(o: &PermissionOverwrite, bit: u64) -> Tri {
    if o.allow & bit != 0 {
        Tri::Allow
    } else if o.deny & bit != 0 {
        Tri::Deny
    } else {
        Tri::Inherit
    }
}

pub fn set_tri(o: &mut PermissionOverwrite, bit: u64, t: Tri) {
    o.allow &= !bit;
    o.deny &= !bit;
    match t {
        Tri::Allow => o.allow |= bit,
        Tri::Deny => o.deny |= bit,
        Tri::Inherit => {}
    }
}

/// Whether two overwrite lists mean the same: order and entries that set
/// nothing do not matter.
pub fn same_overwrites(a: &[PermissionOverwrite], b: &[PermissionOverwrite]) -> bool {
    let norm = |l: &[PermissionOverwrite]| {
        let mut v: Vec<(u64, u64, u64)> = l
            .iter()
            .filter(|o| o.allow | o.deny != 0)
            .map(|o| (o.id.0, o.allow, o.deny))
            .collect();
        v.sort_unstable();
        v
    };
    norm(a) == norm(b)
}

/// The overwrite of `id` as the channel has it (setting nothing if none).
pub fn stored(chat: &ChatState, c: ChannelId, id: Snowflake, member: bool) -> PermissionOverwrite {
    chat.channels
        .get(&c)
        .and_then(|ch| ch.overwrites.iter().find(|o| o.id == id))
        .copied()
        .unwrap_or(PermissionOverwrite {
            id,
            member,
            allow: 0,
            deny: 0,
        })
}

/// Whether `draft` differs from what the channel has. A role or member that
/// has no overwrite yet counts as a change (saving adds it), except
/// `@everyone` setting nothing.
pub fn dirty(chat: &ChatState, c: ChannelId, draft: &PermissionOverwrite) -> bool {
    let Some(ch) = chat.channels.get(&c) else {
        return false;
    };
    match ch.overwrites.iter().find(|o| o.id == draft.id) {
        Some(o) => o != draft,
        None => ch.guild_id != Some(draft.id) || draft.allow | draft.deny != 0,
    }
}

/// The category `c` is in, if any.
pub fn category_of(chat: &ChatState, c: ChannelId) -> Option<&Channel> {
    let parent = chat.channels.get(&c)?.parent_id?;
    chat.channels
        .get(&parent)
        .filter(|p| p.kind == ChannelKind::Category)
}

/// Whether `change` takes away the user's own View Channel, Manage Channels
/// or Manage Permissions in `c`.
pub fn locks_out(chat: &ChatState, c: ChannelId, change: &PermChange) -> bool {
    let Some(ch) = chat.channels.get(&c) else {
        return false;
    };
    let Some(g) = ch.guild_id else {
        return false;
    };
    let mine = chat.my_roles.get(&g).map(Vec::as_slice).unwrap_or(&[]);
    let base = chat.guild_permissions(g);
    let mut after = ch.overwrites.clone();
    change.apply(&mut after);
    let before = permissions::in_channel(base, g, chat.me_id(), mine, &ch.overwrites);
    let after = permissions::in_channel(base, g, chat.me_id(), mine, &after);
    before & (VIEW_CHANNEL | MANAGE_CHANNELS | MANAGE_ROLES) & !after != 0
}

fn target(chat: &ChatState, g: GuildId, id: Snowflake, member: bool) -> TargetChoice {
    let name = if member {
        chat.name_in(Some(g), id).map(str::to_owned)
    } else {
        chat.guild(g)
            .and_then(|x| x.roles.iter().find(|r| r.id == id))
            .map(|r| r.name.clone())
    };
    let name = name.unwrap_or_else(|| {
        if id == g {
            "@everyone".to_owned()
        } else if member {
            tr("Unknown User").to_owned()
        } else {
            tr("Unknown role").to_owned()
        }
    });
    TargetChoice { id, member, name }
}

/// The roles and members listed in the tab: `@everyone`, then the roles with
/// an overwrite (highest first), then the members with one, then `draft` if
/// it is new.
pub fn listed_targets(
    chat: &ChatState,
    c: ChannelId,
    draft: Option<&PermissionOverwrite>,
) -> Vec<TargetChoice> {
    let Some(ch) = chat.channels.get(&c) else {
        return vec![];
    };
    let Some(g) = ch.guild_id else {
        return vec![];
    };
    let position = |id: Snowflake| {
        chat.guild(g)
            .and_then(|x| x.roles.iter().find(|r| r.id == id))
            .map_or(0, |r| r.position)
    };
    let mut roles: Vec<Snowflake> = ch
        .overwrites
        .iter()
        .filter(|o| !o.member && o.id != g)
        .map(|o| o.id)
        .collect();
    roles.sort_by_key(|id| (-position(*id), *id));
    let mut out = vec![target(chat, g, g, false)];
    out.extend(roles.into_iter().map(|id| target(chat, g, id, false)));
    out.extend(
        ch.overwrites
            .iter()
            .filter(|o| o.member)
            .map(|o| target(chat, g, o.id, true)),
    );
    if let Some(d) = draft
        && !out.iter().any(|t| t.id == d.id)
    {
        out.push(target(chat, g, d.id, d.member));
    }
    out
}

/// Most members offered by "add a role or member".
const MEMBER_CHOICES: usize = 200;

/// Roles and known members without an overwrite yet.
pub fn addable_targets(chat: &ChatState, c: ChannelId) -> Vec<TargetChoice> {
    let Some(ch) = chat.channels.get(&c) else {
        return vec![];
    };
    let Some(g) = ch.guild_id else {
        return vec![];
    };
    let taken = |id: Snowflake| id == g || ch.overwrites.iter().any(|o| o.id == id);
    let mut out: Vec<TargetChoice> = chat
        .guild(g)
        .into_iter()
        .flat_map(|x| &x.roles)
        .filter(|r| !taken(r.id))
        .map(|r| target(chat, g, r.id, false))
        .collect();
    let mut people: Vec<UserId> = chat
        .member_roles
        .keys()
        .chain(chat.member_nicks.keys())
        .filter(|(x, _)| *x == g)
        .map(|(_, u)| *u)
        .chain(chat.me_id())
        .filter(|u| !taken(*u))
        .collect();
    people.sort_unstable();
    people.dedup();
    let mut people: Vec<TargetChoice> = people
        .into_iter()
        .filter(|u| chat.name_in(Some(g), *u).is_some())
        .map(|u| target(chat, g, u, true))
        .collect();
    people.sort_by_key(|t| t.name.to_lowercase());
    people.truncate(MEMBER_CHOICES);
    out.extend(people);
    out
}

impl App {
    /// The tabs the user may open for `c`.
    pub fn channel_tabs(&self, c: ChannelId) -> Vec<ChannelTab> {
        let bits = self.chat.channel_permissions(c);
        let mut tabs = vec![ChannelTab::Overview];
        if bits & MANAGE_ROLES != 0 {
            tabs.push(ChannelTab::Permissions);
        }
        let category = self
            .chat
            .channels
            .get(&c)
            .is_some_and(|ch| ch.kind == ChannelKind::Category);
        if bits & MANAGE_CHANNELS != 0 && !category {
            tabs.push(ChannelTab::Invites);
        }
        if bits & MANAGE_WEBHOOKS != 0 && !category {
            tabs.push(ChannelTab::Integrations);
        }
        tabs
    }

    fn edit_form(&mut self) -> Option<&mut EditForm> {
        match self.channel_dialog.as_mut() {
            Some(ChannelDialog::Edit(f)) => Some(f),
            _ => None,
        }
    }

    pub(super) fn set_channel_tab(&mut self, tab: ChannelTab) -> Task<Message> {
        let Some(c) = self.edit_form().map(|f| f.channel) else {
            return Task::none();
        };
        if !self.channel_tabs(c).contains(&tab) {
            return Task::none();
        }
        let everyone = self
            .chat
            .channels
            .get(&c)
            .and_then(|ch| ch.guild_id)
            .map(|g| stored(&self.chat, c, g, false));
        if let Some(f) = self.edit_form()
            && !f.busy
        {
            f.tab = tab;
            f.error = None;
            f.confirm = None;
            if tab == ChannelTab::Permissions && f.draft.is_none() {
                f.draft = everyone;
            }
            if tab == ChannelTab::Invites && f.invites == Fetch::Idle {
                f.invites = Fetch::Loading;
                return self.load_invites(c, false);
            }
            if tab == ChannelTab::Integrations && f.hooks == Fetch::Idle {
                f.hooks = Fetch::Loading;
                return self.load_webhooks(c);
            }
        }
        Task::none()
    }

    /// Fetches the invites of `c`, after making one when `create` is set.
    fn load_invites(&self, c: ChannelId, create: bool) -> Task<Message> {
        let done = move |r| {
            Message::Done(Done::Channel(ChannelDone::Invites {
                channel: c,
                done: InviteDone::List(r),
            }))
        };
        if self.cfg.mock {
            return Task::done(done(Ok(mock_invites(create))));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                let made = if create {
                    rest.create_invite(c).await.map(drop)
                } else {
                    Ok(())
                };
                match made {
                    Ok(()) => rest.channel_invites(c).await,
                    Err(e) => Err(e),
                }
            },
            move |r: crate::error::Result<Vec<Invite>>| done(r.map_err(|e| admin_error_text(&e))),
        )
    }

    pub(super) fn update_channel_invites(&mut self, u: InviteUi) -> Task<Message> {
        let Some(c) = self
            .edit_form()
            .filter(|f| f.tab == ChannelTab::Invites)
            .map(|f| f.channel)
        else {
            return Task::none();
        };
        let bits = self.chat.channel_permissions(c);
        match u {
            InviteUi::Copy(code) => {
                self.toast = Some(tr("Invite link copied").to_owned());
                return iced::clipboard::write(invite_url(&code.0));
            }
            InviteUi::Create => {
                if bits & CREATE_INSTANT_INVITE != 0
                    && let Some(f) = self.edit_form()
                    && !f.busy
                {
                    f.busy = true;
                    f.error = None;
                    return self.load_invites(c, true);
                }
            }
            InviteUi::AskRevoke(code) => {
                if bits & MANAGE_CHANNELS != 0 && self.edit_form().is_some_and(|f| !f.busy) {
                    self.ask_confirm(Confirm::Revoke(code));
                }
            }
        }
        Task::none()
    }

    fn revoke_invite(&mut self, c: ChannelId, code: InviteCode) -> Task<Message> {
        if self.chat.channel_permissions(c) & MANAGE_CHANNELS == 0 {
            return Task::none();
        }
        let Some(f) = self.edit_form() else {
            return Task::none();
        };
        f.busy = true;
        f.error = None;
        let sent = code.clone();
        let done = move |result| {
            Message::Done(Done::Channel(ChannelDone::Invites {
                channel: c,
                done: InviteDone::Revoked {
                    code: code.clone(),
                    result,
                },
            }))
        };
        if self.cfg.mock {
            return Task::done(done(Ok(())));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.revoke_invite(&sent).await }, move |r| {
            done(r.map_err(|e| admin_error_text(&e)))
        })
    }

    pub(super) fn on_invite_done(&mut self, channel: ChannelId, done: InviteDone) {
        let Some(f) = self.edit_form().filter(|f| f.channel == channel) else {
            return;
        };
        f.busy = false;
        match done {
            InviteDone::List(Ok(list)) => f.invites = Fetch::Ready(list),
            InviteDone::List(Err(e)) => {
                if f.invites == Fetch::Loading {
                    f.invites = Fetch::Idle;
                }
                f.error = Some(e);
            }
            InviteDone::Revoked { code, result } => match result {
                Ok(()) => {
                    if let Fetch::Ready(list) = &mut f.invites {
                        list.retain(|i| i.code != code);
                    }
                }
                Err(e) => f.error = Some(e),
            },
        }
    }

    pub(super) fn update_channel_perms(&mut self, u: PermUi) -> Task<Message> {
        let Some((c, draft)) = self
            .edit_form()
            .filter(|f| !f.busy && f.tab == ChannelTab::Permissions)
            .map(|f| (f.channel, f.draft))
        else {
            return Task::none();
        };
        let grantable = self.chat.channel_permissions(c);
        if grantable & MANAGE_ROLES == 0 {
            return Task::none();
        }
        let Some(g) = self.chat.channels.get(&c).and_then(|ch| ch.guild_id) else {
            return Task::none();
        };
        let everyone = stored(&self.chat, c, g, false);
        match u {
            PermUi::Select(t) => {
                let o = stored(&self.chat, c, t.id, t.member);
                self.set_draft(o);
            }
            PermUi::Set(bit, t) => {
                if let Some(mut d) = draft
                    && grantable & bit != 0
                {
                    set_tri(&mut d, bit, t);
                    self.set_draft(d);
                }
            }
            PermUi::Private(on) => {
                if grantable & VIEW_CHANNEL != 0 {
                    let mut d = draft.filter(|d| d.id == g).unwrap_or(everyone);
                    let t = if on { Tri::Deny } else { Tri::Inherit };
                    set_tri(&mut d, VIEW_CHANNEL, t);
                    self.set_draft(d);
                }
            }
            PermUi::Reset => {
                if let Some(d) = draft {
                    let o = stored(&self.chat, c, d.id, d.member);
                    self.set_draft(o);
                }
            }
            PermUi::Save => {
                if let Some(d) = draft.filter(|d| dirty(&self.chat, c, d)) {
                    let change = PermChange::Put(d);
                    if locks_out(&self.chat, c, &change) {
                        self.ask_confirm(Confirm::Lockout(change));
                    } else {
                        return self.send_perm_change(c, change);
                    }
                }
            }
            PermUi::AskRemove => {
                if let Some(d) = draft.filter(|d| d.id != g) {
                    let saved = self
                        .chat
                        .channels
                        .get(&c)
                        .is_some_and(|ch| ch.overwrites.iter().any(|o| o.id == d.id));
                    if saved {
                        self.ask_confirm(Confirm::Remove(d.id));
                    } else {
                        // Never saved: nothing to remove on Discord.
                        self.set_draft(everyone);
                    }
                }
            }
            PermUi::AskSync => {
                if category_of(&self.chat, c).is_some() {
                    self.ask_confirm(Confirm::Sync);
                }
            }
        }
        Task::none()
    }

    fn set_draft(&mut self, o: PermissionOverwrite) {
        if let Some(f) = self.edit_form() {
            f.draft = Some(o);
            f.error = None;
        }
    }

    fn ask_confirm(&mut self, c: Confirm) {
        if let Some(f) = self.edit_form() {
            f.confirm = Some(c);
            f.error = None;
        }
    }

    /// The confirm button of the dialog.
    pub(super) fn confirm_channel_change(&mut self) -> Task<Message> {
        let Some(f) = self.edit_form().filter(|f| !f.busy) else {
            return Task::none();
        };
        let c = f.channel;
        let Some(confirm) = f.confirm.take() else {
            return Task::none();
        };
        match confirm {
            Confirm::Remove(id) => self.send_perm_change(c, PermChange::Remove(id)),
            Confirm::Sync => {
                let Some(all) = category_of(&self.chat, c).map(|p| p.overwrites.clone()) else {
                    return Task::none();
                };
                self.send_perm_change(c, PermChange::Replace(all))
            }
            Confirm::Lockout(change) => self.send_perm_change(c, change),
            Confirm::Revoke(code) => self.revoke_invite(c, code),
            Confirm::DeleteHook(id) => self.delete_webhook(c, id),
        }
    }

    fn send_perm_change(&mut self, channel: ChannelId, change: PermChange) -> Task<Message> {
        if self.chat.channel_permissions(channel) & MANAGE_ROLES == 0 {
            return Task::none();
        }
        let Some(f) = self.edit_form() else {
            return Task::none();
        };
        f.busy = true;
        f.error = None;
        let done = |channel, change, result| {
            Message::Done(Done::Channel(ChannelDone::Overwrites {
                channel,
                change,
                result,
            }))
        };
        if self.cfg.mock {
            return Task::done(done(channel, change, Ok(())));
        }
        let rest = self.rest.clone();
        let sent = change.clone();
        Task::perform(
            async move {
                match &sent {
                    PermChange::Put(o) => rest.put_overwrite(channel, o).await,
                    PermChange::Remove(id) => rest.delete_overwrite(channel, *id).await,
                    PermChange::Replace(all) => rest.set_overwrites(channel, all).await,
                }
            },
            move |r| done(channel, change.clone(), r.map_err(|e| admin_error_text(&e))),
        )
    }

    pub(super) fn on_overwrites_done(
        &mut self,
        channel: ChannelId,
        change: PermChange,
        result: Result<(), String>,
    ) {
        if result.is_ok()
            && let Some(mut ch) = self.chat.channels.get(&channel).cloned()
        {
            // CHANNEL_UPDATE follows; apply now so the tab shows it.
            change.apply(&mut ch.overwrites);
            let ctx = self.ctx();
            let _ = self
                .chat
                .apply_event(&Event::ChannelUpsert(Box::new(ch), vec![]), &ctx);
        }
        let guild = self.chat.channels.get(&channel).and_then(|c| c.guild_id);
        let draft = self
            .edit_form()
            .filter(|f| f.channel == channel)
            .and_then(|f| f.draft);
        let next = draft.zip(guild).map(|(d, g)| match &change {
            PermChange::Remove(id) if *id == d.id => stored(&self.chat, channel, g, false),
            _ => stored(&self.chat, channel, d.id, d.member),
        });
        if let Some(f) = self.edit_form().filter(|f| f.channel == channel) {
            f.busy = false;
            match result {
                Ok(()) => f.draft = next,
                Err(e) => f.error = Some(e),
            }
        }
    }
}

fn hook_message(channel: ChannelId, done: HookDone) -> Message {
    Message::Done(Done::Channel(ChannelDone::Webhooks { channel, done }))
}

impl App {
    fn load_webhooks(&self, c: ChannelId) -> Task<Message> {
        if self.cfg.mock {
            return Task::done(hook_message(c, HookDone::List(Ok(mock_webhooks()))));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.channel_webhooks(c).await }, move |r| {
            hook_message(c, HookDone::List(r.map_err(|e| admin_error_text(&e))))
        })
    }

    pub(super) fn update_channel_webhooks(&mut self, u: HookUi) -> Task<Message> {
        let Some(c) = self
            .edit_form()
            .filter(|f| f.tab == ChannelTab::Integrations)
            .map(|f| f.channel)
        else {
            return Task::none();
        };
        if self.chat.channel_permissions(c) & MANAGE_WEBHOOKS == 0 {
            return Task::none();
        }
        let mock = self.cfg.mock;
        let rest = self.rest.clone();
        let Some(f) = self.edit_form() else {
            return Task::none();
        };
        match u {
            HookUi::NewName(s) => {
                f.new_hook = s.chars().take(HOOK_NAME_MAX).collect();
                f.error = None;
            }
            HookUi::Create => {
                let name = f.new_hook.trim().to_owned();
                if !name.is_empty() && !f.busy {
                    f.busy = true;
                    f.error = None;
                    if mock {
                        let hook = mock_webhook(crate::mock::now_ms(), &name);
                        return Task::done(hook_message(c, HookDone::Created(Ok(hook))));
                    }
                    return Task::perform(
                        async move { rest.create_webhook(c, &name).await },
                        move |r| {
                            hook_message(c, HookDone::Created(r.map_err(|e| admin_error_text(&e))))
                        },
                    );
                }
            }
            HookUi::Edit(id) => {
                f.renaming = match (&f.hooks, id) {
                    (Fetch::Ready(list), Some(id)) => list
                        .iter()
                        .find(|h| h.id == id)
                        .map(|h| (id, h.name.clone())),
                    _ => None,
                };
                f.error = None;
            }
            HookUi::Rename(s) => {
                if let Some((_, name)) = f.renaming.as_mut() {
                    *name = s.chars().take(HOOK_NAME_MAX).collect();
                }
            }
            HookUi::SaveName => {
                let Some((id, name)) = f.renaming.as_ref() else {
                    return Task::none();
                };
                let (id, name) = (*id, name.trim().to_owned());
                if !name.is_empty() && !f.busy {
                    f.busy = true;
                    f.error = None;
                    let sent = name.clone();
                    let done = move |result| {
                        hook_message(
                            c,
                            HookDone::Renamed {
                                id,
                                name: name.clone(),
                                result,
                            },
                        )
                    };
                    if mock {
                        return Task::done(done(Ok(())));
                    }
                    return Task::perform(
                        async move { rest.rename_webhook(id, &sent).await },
                        move |r| done(r.map_err(|e| admin_error_text(&e))),
                    );
                }
            }
            HookUi::CopyUrl(id) => {
                let url = match &f.hooks {
                    Fetch::Ready(list) => list.iter().find(|h| h.id == id).and_then(Webhook::url),
                    _ => None,
                };
                if let Some(url) = url {
                    self.toast = Some(tr("Webhook URL copied. Keep it secret.").to_owned());
                    return iced::clipboard::write(url.expose().to_owned());
                }
            }
            HookUi::AskDelete(id) => {
                if !f.busy {
                    self.ask_confirm(Confirm::DeleteHook(id));
                }
            }
        }
        Task::none()
    }

    fn delete_webhook(&mut self, c: ChannelId, id: Snowflake) -> Task<Message> {
        if self.chat.channel_permissions(c) & MANAGE_WEBHOOKS == 0 {
            return Task::none();
        }
        let Some(f) = self.edit_form() else {
            return Task::none();
        };
        f.busy = true;
        f.error = None;
        let done = move |result| hook_message(c, HookDone::Deleted { id, result });
        if self.cfg.mock {
            return Task::done(done(Ok(())));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.delete_webhook(id).await }, move |r| {
            done(r.map_err(|e| admin_error_text(&e)))
        })
    }

    pub(super) fn on_hook_done(&mut self, channel: ChannelId, done: HookDone) {
        let Some(f) = self.edit_form().filter(|f| f.channel == channel) else {
            return;
        };
        f.busy = false;
        match done {
            HookDone::List(Ok(list)) => f.hooks = Fetch::Ready(list),
            HookDone::List(Err(e)) => {
                f.hooks = Fetch::Idle;
                f.error = Some(e);
            }
            HookDone::Created(Ok(hook)) => {
                f.new_hook.clear();
                if let Fetch::Ready(list) = &mut f.hooks {
                    list.push(hook);
                }
            }
            HookDone::Created(Err(e)) => f.error = Some(e),
            HookDone::Renamed { id, name, result } => match result {
                Ok(()) => {
                    f.renaming = None;
                    if let Fetch::Ready(list) = &mut f.hooks
                        && let Some(h) = list.iter_mut().find(|h| h.id == id)
                    {
                        h.name = name;
                    }
                }
                Err(e) => f.error = Some(e),
            },
            HookDone::Deleted { id, result } => match result {
                Ok(()) => {
                    if let Fetch::Ready(list) = &mut f.hooks {
                        list.retain(|h| h.id != id);
                    }
                }
                Err(e) => f.error = Some(e),
            },
        }
    }
}

/// A made-up webhook for `--mock`.
fn mock_webhook(id: u64, name: &str) -> Webhook {
    Webhook {
        id: Snowflake(id),
        name: name.to_owned(),
        follower: false,
        source: None,
        token: Some(crate::auth::secrets::Secret::new("mock-token")),
    }
}

/// The webhooks `--mock` shows.
fn mock_webhooks() -> Vec<Webhook> {
    vec![
        mock_webhook(7001, "Build Bot"),
        Webhook {
            follower: true,
            source: Some("Rust Programming #announcements".to_owned()),
            token: None,
            ..mock_webhook(7002, "Rust news")
        },
    ]
}

/// The invites `--mock` shows.
fn mock_invites(created: bool) -> Vec<Invite> {
    let invite = |code: &str, uses, max_uses, expires_ms| Invite {
        code: InviteCode(code.to_owned()),
        inviter: Some("Alice".to_owned()),
        uses,
        max_uses,
        expires_ms,
        temporary: false,
    };
    let week = crate::mock::now_ms() + 7 * 24 * 60 * 60 * 1000;
    let mut list = vec![
        invite("mockAbc", 3, 0, None),
        invite("mockXyz", 1, 10, Some(week)),
    ];
    if created {
        list.push(invite("mockNew", 0, 0, Some(week)));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Ui;
    use crate::app::channel_admin::ChannelUi;
    use crate::mock;

    const G: GuildId = mock::GUILD_GAMES;
    const CAT: ChannelId = Snowflake(410);
    const HELP: ChannelId = Snowflake(412);

    fn app() -> App {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        cu(&mut a, ChannelUi::OpenEdit(HELP));
        cu(&mut a, ChannelUi::Tab(ChannelTab::Permissions));
        a
    }

    fn cu(a: &mut App, u: ChannelUi) {
        let _ = a.update(Message::Ui(Ui::Channel(u)));
    }

    fn perm(a: &mut App, u: PermUi) {
        cu(a, ChannelUi::Perm(u));
    }

    fn form(a: &App) -> &EditForm {
        match &a.channel_dialog {
            Some(ChannelDialog::Edit(f)) => f,
            _ => panic!("no edit dialog"),
        }
    }

    fn done(a: &mut App, change: PermChange) {
        a.on_overwrites_done(HELP, change, Ok(()));
    }

    fn choice(id: Snowflake) -> TargetChoice {
        TargetChoice {
            id,
            member: false,
            name: String::new(),
        }
    }

    #[test]
    fn tri_states_and_list_comparison() {
        let mut o = PermissionOverwrite {
            id: G,
            member: false,
            allow: 0,
            deny: 0,
        };
        set_tri(&mut o, VIEW_CHANNEL, Tri::Deny);
        assert_eq!(tri(&o, VIEW_CHANNEL), Tri::Deny);
        set_tri(&mut o, VIEW_CHANNEL, Tri::Allow);
        assert_eq!((o.allow, o.deny), (VIEW_CHANNEL, 0));
        set_tri(&mut o, VIEW_CHANNEL, Tri::Inherit);
        assert_eq!(tri(&o, VIEW_CHANNEL), Tri::Inherit);
        assert!(same_overwrites(&[o], &[]), "an empty entry changes nothing");
        set_tri(&mut o, VIEW_CHANNEL, Tri::Deny);
        assert!(!same_overwrites(&[o], &[]));
    }

    #[test]
    fn nothing_is_sent_until_save_and_then_applies() {
        let mut a = app();
        let role = mock::ROLE_GAMES_PLAYERS;
        assert_eq!(form(&a).draft.map(|d| d.id), Some(G));
        assert!(!dirty(&a.chat, HELP, &form(&a).draft.unwrap()));
        assert!(addable_targets(&a.chat, HELP).iter().any(|t| t.id == role));
        perm(&mut a, PermUi::Select(choice(role)));
        perm(&mut a, PermUi::Set(VIEW_CHANNEL, Tri::Allow));
        assert!(a.chat.channels[&HELP].overwrites.is_empty());
        assert!(!form(&a).busy);
        perm(&mut a, PermUi::Save);
        assert!(form(&a).busy);
        let change = PermChange::Put(form(&a).draft.unwrap());
        done(&mut a, change);
        assert!(!form(&a).busy);
        assert_eq!(a.chat.channels[&HELP].overwrites.len(), 1);
        // Removing asks first.
        perm(&mut a, PermUi::AskRemove);
        assert_eq!(form(&a).confirm, Some(Confirm::Remove(role)));
        assert!(!form(&a).busy);
        // Escape only backs out of the question.
        cu(&mut a, ChannelUi::Close);
        assert_eq!(form(&a).confirm, None);
        perm(&mut a, PermUi::AskRemove);
        cu(&mut a, ChannelUi::Confirm);
        assert!(form(&a).busy);
        done(&mut a, PermChange::Remove(role));
        assert!(a.chat.channels[&HELP].overwrites.is_empty());
        assert_eq!(form(&a).draft.map(|d| d.id), Some(G));
    }

    #[test]
    fn private_switch_edits_everyone() {
        let mut a = app();
        perm(&mut a, PermUi::Private(true));
        let d = form(&a).draft.unwrap();
        assert_eq!((d.id, d.deny), (G, VIEW_CHANNEL));
        // The mock user owns the server: no lock-out question.
        perm(&mut a, PermUi::Save);
        assert_eq!(form(&a).confirm, None);
        assert!(form(&a).busy);
    }

    #[test]
    fn syncing_with_the_category_asks_and_replaces() {
        let mut a = app();
        let o = PermissionOverwrite {
            id: G,
            member: false,
            allow: 0,
            deny: VIEW_CHANNEL,
        };
        a.chat.channels.get_mut(&CAT).unwrap().overwrites = vec![o];
        assert!(!same_overwrites(&a.chat.channels[&HELP].overwrites, &[o]));
        perm(&mut a, PermUi::AskSync);
        assert_eq!(form(&a).confirm, Some(Confirm::Sync));
        cu(&mut a, ChannelUi::Confirm);
        assert!(form(&a).busy);
        done(&mut a, PermChange::Replace(vec![o]));
        assert_eq!(a.chat.channels[&HELP].overwrites, vec![o]);
        assert_eq!(form(&a).draft, Some(o));
    }

    #[test]
    fn invites_load_and_revoke_after_asking() {
        let mut a = app();
        cu(&mut a, ChannelUi::Tab(ChannelTab::Invites));
        assert_eq!(form(&a).invites, Fetch::Loading);
        a.on_invite_done(HELP, InviteDone::List(Ok(mock_invites(false))));
        let code = InviteCode("mockAbc".into());
        cu(&mut a, ChannelUi::Invite(InviteUi::AskRevoke(code.clone())));
        assert_eq!(form(&a).confirm, Some(Confirm::Revoke(code.clone())));
        assert!(!form(&a).busy);
        cu(&mut a, ChannelUi::Confirm);
        assert!(form(&a).busy);
        a.on_invite_done(
            HELP,
            InviteDone::Revoked {
                code: code.clone(),
                result: Ok(()),
            },
        );
        let Fetch::Ready(list) = &form(&a).invites else {
            panic!("no list");
        };
        assert!(list.iter().all(|i| i.code != code));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn webhooks_create_rename_and_delete_after_asking() {
        let mut a = app();
        let hook = |a: &mut App, u: HookUi| cu(a, ChannelUi::Hook(u));
        cu(&mut a, ChannelUi::Tab(ChannelTab::Integrations));
        a.on_hook_done(HELP, HookDone::List(Ok(mock_webhooks())));
        // An empty name sends nothing.
        hook(&mut a, HookUi::Create);
        assert!(!form(&a).busy);
        hook(&mut a, HookUi::NewName("CI".into()));
        hook(&mut a, HookUi::Create);
        assert!(form(&a).busy);
        a.on_hook_done(HELP, HookDone::Created(Ok(mock_webhook(7003, "CI"))));
        assert!(form(&a).new_hook.is_empty());
        let id = Snowflake(7001);
        hook(&mut a, HookUi::Edit(Some(id)));
        hook(&mut a, HookUi::Rename("Builds".into()));
        assert_eq!(form(&a).renaming, Some((id, "Builds".into())));
        hook(&mut a, HookUi::SaveName);
        a.on_hook_done(
            HELP,
            HookDone::Renamed {
                id,
                name: "Builds".into(),
                result: Ok(()),
            },
        );
        hook(&mut a, HookUi::AskDelete(id));
        assert_eq!(form(&a).confirm, Some(Confirm::DeleteHook(id)));
        assert!(!form(&a).busy);
        cu(&mut a, ChannelUi::Confirm);
        assert!(form(&a).busy);
        a.on_hook_done(HELP, HookDone::Deleted { id, result: Ok(()) });
        let Fetch::Ready(list) = &form(&a).hooks else {
            panic!("no list");
        };
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|h| h.id != id));
    }

    #[test]
    fn losing_your_own_access_is_detected() {
        let mut a = app();
        let deny = PermChange::Put(PermissionOverwrite {
            id: G,
            member: false,
            allow: 0,
            deny: VIEW_CHANNEL,
        });
        assert!(!locks_out(&a.chat, HELP, &deny), "the owner keeps access");
        let guild = a.chat.guilds.iter_mut().find(|x| x.id == G).unwrap();
        guild.owner_id = None;
        assert!(locks_out(&a.chat, HELP, &deny));
    }
}
