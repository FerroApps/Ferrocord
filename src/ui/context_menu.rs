//! Right-click menus: users, channels / DMs (and the shared card the
//! server menu in `ui::rail` is drawn with).

use crate::i18n::{tr, trf};
use iced::widget::{button, column, container, row, rule, scrollable, text};
use iced::{Alignment, Length, Padding, Point, Size};

use super::icons::{Icon, icon};
use super::theme::{self, INTER_MEDIUM};

use super::{El, ui};
use crate::app::channel_admin::{ChannelUi, reorder};
use crate::app::context::CtxTarget;
use crate::app::dms::{DmDialogKind, DmUi};
use crate::app::friends::FriendsUi;
use crate::app::guild_admin::AdminUi;
use crate::app::people::{PeopleKind, PeopleUi};
use crate::app::permissions::{
    BAN_MEMBERS, CHANGE_NICKNAME, KICK_MEMBERS, MANAGE_NICKNAMES, MODERATE_MEMBERS,
};
use crate::app::role_admin::{ModKind, RoleUi};
use crate::app::voice::VoiceUi;
use crate::app::{App, Ui, input};
use crate::net::extras::{MuteDuration, NotifyLevel};
use crate::net::model::*;

/// Same width and row metrics as the message menu (`ui::popups`).
pub const MENU_W: f32 = 280.0;
const ROW_H: f32 = 32.0;
const SEP_H: f32 = 7.0;
const MENU_MARGIN: f32 = 16.0;
/// Durations offered by the context menus next to the plain mute.
const TIMED_MUTES: [MuteDuration; 3] = [
    MuteDuration::Hour1,
    MuteDuration::Hours8,
    MuteDuration::Hours24,
];

/// One menu line.
pub enum Row {
    Item {
        icon: Icon,
        label: String,
        action: Ui,
        danger: bool,
    },
    Separator,
}

impl Row {
    pub fn item(icon: Icon, label: impl Into<String>, action: Ui) -> Self {
        Self::Item {
            icon,
            label: label.into(),
            action,
            danger: false,
        }
    }

    pub fn danger(icon: Icon, label: impl Into<String>, action: Ui) -> Self {
        Self::Item {
            icon,
            label: label.into(),
            action,
            danger: true,
        }
    }
}

/// The menu card for `rows`, placed at `at` (clamped to the window).
pub fn card(app: &App, rows: Vec<Row>, at: Point) -> (El<'_>, Point) {
    let p = app.theme.palette;
    let mut height = 16.0 - 2.0;
    let mut col = column![].spacing(2).padding(8);
    for r in rows {
        match r {
            Row::Separator => {
                height += SEP_H + 2.0;
                col = col.push(
                    container(rule::horizontal(1).style(move |_| rule::Style {
                        color: p.border,
                        radius: 0.0.into(),
                        fill_mode: rule::FillMode::Full,
                        snap: true,
                    }))
                    .padding(Padding::from([3, 4])),
                );
            }
            Row::Item {
                icon: i,
                label,
                action,
                danger,
            } => {
                height += ROW_H + 2.0;
                let fg = if danger { p.danger } else { p.text_secondary };
                // Icon on the left, label after it, like the message menu.
                col = col.push(
                    button(
                        row![
                            icon(i, 18.0, fg),
                            text(super::ellipsize(&label, MENU_W - 60.0, 14.0, false))
                                .size(14)
                                .font(INTER_MEDIUM)
                                .width(Length::Fill)
                                .wrapping(text::Wrapping::None),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .padding(Padding::from([6, 8]))
                    .width(Length::Fill)
                    .on_press(ui(action))
                    .style(theme::menu_item(p, danger)),
                );
            }
        }
    }
    // Taller than the window: scroll instead of running off the screen.
    let max_h = input::window_size().height - MENU_MARGIN;
    let (body, height): (El<'_>, f32) = if height > max_h {
        (
            container(
                scrollable(col.width(Length::Fill))
                    .width(Length::Fill)
                    .style(theme::thin_scrollbar(p, false))
                    .height(Length::Fill),
            )
            .height(max_h)
            .into(),
            max_h,
        )
    } else {
        (col.into(), height)
    };
    let at = input::clamp_popup(at, Size::new(MENU_W, height), input::window_size());
    (
        container(body).width(MENU_W).style(theme::popup(p)).into(),
        at,
    )
}

/// The open user / channel menu.
pub fn view(app: &App) -> Option<(El<'_>, Point)> {
    let m = app.ctx_menu?;
    let rows = match m.target {
        CtxTarget::User { user, guild } => user_rows(app, user, guild),
        CtxTarget::Channel(c) => channel_rows(app, c),
        CtxTarget::Guild(g) => {
            let mut rows = guild_rows(app, g);
            // `guild_rows` ends with a separator for the rail's folder items.
            if matches!(rows.last(), Some(Row::Separator)) {
                rows.pop();
            }
            rows
        }
    };
    if rows.is_empty() {
        return None;
    }
    Some(card(app, rows, m.at))
}

#[cfg(test)]
pub(super) fn user_rows_for_tests(app: &App, user: UserId) -> Vec<Row> {
    user_rows(app, user, None)
}

fn user_rows(app: &App, user: UserId, guild: Option<GuildId>) -> Vec<Row> {
    let mut rows = vec![Row::item(
        Icon::UserRound,
        tr("Profile"),
        Ui::OpenProfile { user, guild },
    )];
    if app.open_channel().is_some() {
        rows.push(Row::item(
            Icon::AtSign,
            tr("Mention"),
            Ui::MentionUser(user),
        ));
    }
    if let Some(c) = app.open_channel()
        && app.chat.me_id() != Some(user)
        && app
            .chat
            .channels
            .get(&c)
            .is_some_and(|ch| ch.kind == ChannelKind::GroupDm && ch.recipients.contains(&user))
    {
        rows.push(Row::danger(
            Icon::X,
            tr("Remove From Group"),
            Ui::Dms(DmUi::RemoveMember(c, user)),
        ));
    }
    let people = people_rows(app, user, guild);
    if !people.is_empty() {
        rows.push(Row::Separator);
        rows.extend(people);
    }
    if let Some(g) = guild {
        rows.extend(member_rows(app, g, user));
    }
    // The dangerous ones (remove friend, block, kick, ban) go together in a
    // block of their own after the rest, as in the official client.
    let (danger, safe): (Vec<Row>, Vec<Row>) = rows
        .into_iter()
        .partition(|r| matches!(r, Row::Item { danger: true, .. }));
    let mut rows = tidy(safe);
    if !danger.is_empty() {
        separate(&mut rows);
        rows.extend(danger);
    }
    separate(&mut rows);
    if let Some(u) = app.chat.users.get(&user) {
        rows.push(Row::item(
            Icon::Copy,
            tr("Copy Username"),
            Ui::CopyToClipboard(u.username.clone()),
        ));
    }
    // "Copy ID" items exist only in Developer Mode, like the official
    // client.
    if app.developer_mode() {
        rows.push(Row::item(
            Icon::Copy,
            tr("Copy User ID"),
            Ui::CopyToClipboard(user.to_string()),
        ));
    }
    rows
}

/// Message / call / friend / block / note / nickname items of a user menu.
/// Each action starts only from its own click; the risky ones (remove a
/// friend, block) open a confirmation first.
fn people_rows(app: &App, user: UserId, guild: Option<GuildId>) -> Vec<Row> {
    let me = app.chat.me_id() == Some(user);
    let mut rows = Vec::new();
    if !me {
        rows.push(Row::item(
            Icon::MessageCircle,
            tr("Message"),
            Ui::Friends(FriendsUi::Message(user)),
        ));
        if let Some(dm) = app.dm_with(user) {
            rows.push(Row::item(
                Icon::Phone,
                tr("Call"),
                Ui::Voice(VoiceUi::StartCall(dm)),
            ));
        }
        let bot = app.chat.users.get(&user).is_some_and(|u| u.bot);
        let ask = |k: PeopleKind| Ui::People(PeopleUi::Ask(k));
        match app.chat.relationship(user) {
            Some(RelationshipKind::Friend) => {
                rows.push(Row::item(
                    Icon::Pencil,
                    tr("Edit Friend Nickname"),
                    ask(PeopleKind::FriendNick(user)),
                ));
                rows.push(Row::danger(
                    Icon::X,
                    tr("Remove Friend"),
                    ask(PeopleKind::RemoveFriend(user)),
                ));
            }
            Some(RelationshipKind::Incoming) => rows.push(Row::item(
                Icon::UserPlus,
                tr("Accept Friend Request"),
                Ui::Friends(FriendsUi::Add(user)),
            )),
            Some(RelationshipKind::Outgoing) => rows.push(Row::item(
                Icon::X,
                tr("Cancel Friend Request"),
                Ui::Friends(FriendsUi::Remove(user)),
            )),
            Some(RelationshipKind::Blocked) => {}
            Some(RelationshipKind::Implicit) | None if !bot => rows.push(Row::item(
                Icon::UserPlus,
                tr("Add Friend"),
                Ui::Friends(FriendsUi::Add(user)),
            )),
            Some(RelationshipKind::Implicit) | None => {}
        }
        if app.chat.relationship(user) == Some(RelationshipKind::Blocked) {
            rows.push(Row::item(
                Icon::UserRound,
                tr("Unblock"),
                Ui::People(PeopleUi::Unblock(user)),
            ));
        } else {
            rows.push(Row::danger(
                Icon::X,
                tr("Block"),
                ask(PeopleKind::Block(user)),
            ));
        }
        rows.push(Row::item(
            Icon::MessageSquareText,
            tr("Note"),
            ask(PeopleKind::Note(user)),
        ));
        let ignored = app.people.ignored.contains(&user);
        rows.push(Row::item(
            Icon::EyeOff,
            if ignored {
                tr("Unignore")
            } else {
                tr("Ignore")
            },
            Ui::People(PeopleUi::Ignore(user, !ignored)),
        ));
    }
    if let Some(g) = guild {
        let bit = if me {
            CHANGE_NICKNAME
        } else {
            MANAGE_NICKNAMES
        };
        let allowed = if me {
            app.chat.can_in_guild(g, bit)
        } else {
            app.can_moderate(g, user, bit)
        };
        if allowed {
            rows.push(Row::item(
                Icon::Pencil,
                tr("Change Nickname"),
                Ui::People(PeopleUi::Ask(PeopleKind::Nick { guild: g, user })),
            ));
        }
    }
    rows
}

/// Roles / Timeout / Kick / Ban items for a server member, each shown
/// only with the permission and a higher rank than the member.
fn member_rows(app: &App, g: GuildId, user: UserId) -> Vec<Row> {
    let mut rows = Vec::new();
    // Like Discord, roles below one's own can be given to anyone.
    if !app.assignable_roles(g).is_empty() {
        rows.push(Row::item(
            Icon::ShieldCheck,
            tr("Roles"),
            Ui::Roles(RoleUi::OpenMemberRoles { guild: g, user }),
        ));
    }
    let name = app
        .chat
        .name_in(Some(g), user)
        .unwrap_or(tr("Member"))
        .to_string();
    let modr = |kind| {
        Ui::Roles(RoleUi::OpenModeration {
            guild: g,
            user,
            kind,
        })
    };
    if app.can_moderate(g, user, MODERATE_MEMBERS) {
        rows.push(Row::item(
            Icon::BellOff,
            trf(tr("Timeout {name}"), &[("name", &name)]),
            modr(ModKind::Timeout),
        ));
    }
    if app.can_moderate(g, user, KICK_MEMBERS) {
        rows.push(Row::danger(
            Icon::LogOut,
            trf(tr("Kick {name}"), &[("name", &name)]),
            modr(ModKind::Kick),
        ));
    }
    if app.can_moderate(g, user, BAN_MEMBERS) {
        rows.push(Row::danger(
            Icon::X,
            trf(tr("Ban {name}"), &[("name", &name)]),
            modr(ModKind::Ban),
        ));
    }
    if !rows.is_empty() {
        rows.insert(0, Row::Separator);
    }
    rows
}

/// Drops the separators at the ends and the repeated ones.
fn tidy(rows: Vec<Row>) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::with_capacity(rows.len());
    for r in rows {
        if matches!(r, Row::Separator) && !matches!(out.last(), Some(Row::Item { .. })) {
            continue;
        }
        out.push(r);
    }
    if matches!(out.last(), Some(Row::Separator)) {
        out.pop();
    }
    out
}

/// A line between two blocks of a menu, unless one is there already or the
/// menu is still empty.
fn separate(rows: &mut Vec<Row>) {
    if !rows.is_empty() && !matches!(rows.last(), Some(Row::Separator)) {
        rows.push(Row::Separator);
    }
}

fn channel_rows(app: &App, c: ChannelId) -> Vec<Row> {
    let Some(ch) = app.chat.channels.get(&c) else {
        return vec![];
    };
    let mut rows = Vec::new();
    if ch.kind == ChannelKind::Dm
        && let Some(u) = ch.recipients.first()
    {
        rows.push(Row::item(
            Icon::UserRound,
            tr("Profile"),
            Ui::OpenProfile {
                user: *u,
                guild: None,
            },
        ));
    }
    if ch.kind.is_private() {
        if app.dms.pinned.contains(&c) {
            rows.push(Row::item(
                Icon::PinOff,
                tr("Unpin Conversation"),
                Ui::Dms(DmUi::Pin(c, false)),
            ));
        } else {
            rows.push(Row::item(
                Icon::Pin,
                tr("Pin Conversation"),
                Ui::Dms(DmUi::Pin(c, true)),
            ));
        }
    }
    if ch.kind == ChannelKind::GroupDm {
        rows.push(Row::item(
            Icon::Pencil,
            tr("Rename Group"),
            Ui::Dms(DmUi::Ask(DmDialogKind::Rename(c))),
        ));
        rows.push(Row::item(
            Icon::UserPlus,
            tr("Add Friends to Group"),
            Ui::Dms(DmUi::Ask(DmDialogKind::AddPeople(c))),
        ));
        rows.push(Row::item(
            Icon::Image,
            tr("Change Group Icon"),
            Ui::Dms(DmUi::PickIcon(c)),
        ));
    }
    if ch.kind.is_textual() {
        if app.chat.is_unread(c) || app.chat.mention_count(c) > 0 {
            rows.push(Row::item(
                Icon::Check,
                tr("Mark As Read"),
                Ui::MarkChannelRead(c),
            ));
        }
        // Lowercase: it sits in the middle of a sentence ("Silenciar canal").
        let what = if ch.guild_id.is_some() {
            tr("Channel")
        } else {
            tr("Conversation")
        }
        .to_lowercase();
        separate(&mut rows);
        if app.chat.is_channel_muted(c) {
            rows.push(Row::item(
                Icon::Bell,
                trf(tr("Unmute {what}"), &[("what", &what)]),
                Ui::UnmuteChannel(c),
            ));
        } else {
            for d in TIMED_MUTES {
                rows.push(Row::item(
                    Icon::BellOff,
                    trf(
                        tr("Mute {what} {when}"),
                        &[("what", &what), ("when", &d.label().to_lowercase())],
                    ),
                    Ui::MuteChannel(c, d),
                ));
            }
            rows.push(Row::item(
                Icon::BellOff,
                trf(tr("Mute {what}"), &[("what", &what)]),
                Ui::MuteChannel(c, MuteDuration::Forever),
            ));
        }
        if ch.guild_id.is_some() {
            separate(&mut rows);
            let current = app.chat.channel_notify(c).level;
            for level in [
                NotifyLevel::All,
                NotifyLevel::Mentions,
                NotifyLevel::Nothing,
            ] {
                if level == current {
                    continue;
                }
                rows.push(Row::item(
                    Icon::Bell,
                    trf(tr("Notifications: {level}"), &[("level", &level.label())]),
                    Ui::SetChannelLevel(c, level),
                ));
            }
        }
    }
    if ch.kind == ChannelKind::Dm {
        rows.push(Row::Separator);
        rows.push(Row::item(Icon::X, tr("Close DM"), Ui::Dms(DmUi::Close(c))));
    }
    if ch.kind == ChannelKind::GroupDm {
        rows.push(Row::Separator);
        rows.push(Row::danger(
            Icon::LogOut,
            tr("Leave Group"),
            Ui::Dms(DmUi::Ask(DmDialogKind::Leave(c))),
        ));
    }
    if ch.kind == ChannelKind::Category
        && let Some(g) = ch.guild_id
    {
        let unread = app.chat.channels.values().any(|k| {
            k.parent_id == Some(c)
                && k.kind.is_textual()
                && (app.chat.is_unread(k.id) || app.chat.mention_count(k.id) > 0)
        });
        if unread {
            rows.push(Row::item(
                Icon::Check,
                tr("Mark As Read"),
                Ui::MarkCategoryRead(c),
            ));
        }
        if app.collapsed.contains(&c) {
            rows.push(Row::item(
                Icon::ChevronDown,
                tr("Expand Category"),
                Ui::ToggleCategory(c),
            ));
        } else {
            rows.push(Row::item(
                Icon::ChevronRight,
                tr("Collapse Category"),
                Ui::ToggleCategory(c),
            ));
        }
        rows.push(Row::item(
            Icon::ChevronRight,
            tr("Collapse All Categories"),
            Ui::CollapseCategories(g, true),
        ));
        rows.push(Row::item(
            Icon::ChevronDown,
            tr("Expand All Categories"),
            Ui::CollapseCategories(g, false),
        ));
        let what = tr("Category").to_lowercase();
        separate(&mut rows);
        if app.chat.is_channel_muted(c) {
            rows.push(Row::item(
                Icon::Bell,
                trf(tr("Unmute {what}"), &[("what", &what)]),
                Ui::UnmuteChannel(c),
            ));
        } else {
            for d in TIMED_MUTES {
                rows.push(Row::item(
                    Icon::BellOff,
                    trf(
                        tr("Mute {what} {when}"),
                        &[("what", &what), ("when", &d.label().to_lowercase())],
                    ),
                    Ui::MuteChannel(c, d),
                ));
            }
            rows.push(Row::item(
                Icon::BellOff,
                trf(tr("Mute {what}"), &[("what", &what)]),
                Ui::MuteChannel(c, MuteDuration::Forever),
            ));
        }
    }
    if ch.kind != ChannelKind::Category {
        separate(&mut rows);
        if let Some(g) = ch.guild_id
            && app.chat.invite_channel(g, Some(c)) == Some(c)
        {
            rows.push(Row::item(
                Icon::Users,
                tr("Invite to Channel"),
                Ui::Admin(AdminUi::OpenInviteTo(g, c)),
            ));
        }
        let scope = ch
            .guild_id
            .map_or_else(|| "@me".to_string(), |g| g.to_string());
        rows.push(Row::item(
            Icon::Copy,
            tr("Copy Link"),
            Ui::CopyToClipboard(format!("https://discord.com/channels/{scope}/{c}")),
        ));
    }
    rows.extend(channel_admin_rows(app, ch));
    if matches!(rows.first(), Some(Row::Separator)) {
        rows.remove(0);
    }
    if !app.developer_mode() {
        return rows;
    }
    if !rows.is_empty() {
        rows.push(Row::Separator);
    }
    if ch.kind == ChannelKind::Dm
        && let Some(u) = ch.recipients.first()
    {
        rows.push(Row::item(
            Icon::Copy,
            tr("Copy User ID"),
            Ui::CopyToClipboard(u.to_string()),
        ));
    }
    rows.push(Row::item(
        Icon::Copy,
        tr("Copy Channel ID"),
        Ui::CopyToClipboard(c.to_string()),
    ));
    rows
}

/// Edit / move / delete items of a server channel or category, for users
/// with Manage Channels there.
fn channel_admin_rows(app: &App, ch: &Channel) -> Vec<Row> {
    let Some(g) = ch.guild_id else {
        return vec![];
    };
    if !app.can_manage_channel(ch.id) {
        return vec![];
    }
    let c = |u: ChannelUi| Ui::Channel(u);
    let category = ch.kind == ChannelKind::Category;
    let what = if category {
        tr("Category")
    } else {
        tr("Channel")
    }
    .to_lowercase();
    let mut rows = vec![Row::Separator];
    if category && app.can_manage_channels(g) {
        rows.push(Row::item(
            Icon::Plus,
            tr("Create Channel"),
            c(ChannelUi::OpenCreate {
                guild: g,
                parent: Some(ch.id),
                category: false,
            }),
        ));
    }
    if matches!(ch.kind, ChannelKind::Text | ChannelKind::Voice) && app.can_manage_channels(g) {
        rows.push(Row::item(
            Icon::Copy,
            tr("Duplicate Channel"),
            c(ChannelUi::Duplicate(ch.id)),
        ));
    }
    rows.push(Row::item(
        Icon::Pencil,
        trf(tr("Edit {what}"), &[("what", &what)]),
        c(ChannelUi::OpenEdit(ch.id)),
    ));
    if reorder(&app.chat, ch.id, -1).is_some() {
        rows.push(Row::item(
            Icon::ArrowUp,
            tr("Move Up"),
            c(ChannelUi::Move(ch.id, -1)),
        ));
    }
    if reorder(&app.chat, ch.id, 1).is_some() {
        rows.push(Row::item(
            Icon::ArrowDown,
            tr("Move Down"),
            c(ChannelUi::Move(ch.id, 1)),
        ));
    }
    rows.push(Row::danger(
        Icon::Trash,
        trf(tr("Delete {what}"), &[("what", &what)]),
        c(ChannelUi::AskDelete(ch.id)),
    ));
    rows
}

/// Server actions at the top of the rail menu.
pub fn guild_rows(app: &App, g: GuildId) -> Vec<Row> {
    let mut rows = Vec::new();
    let admin = |a: AdminUi| Ui::Admin(a);
    if app.can_invite(g) {
        rows.push(Row::item(
            Icon::Users,
            tr("Invite People"),
            admin(AdminUi::OpenInvite(g)),
        ));
    }
    if app.can_open_server_settings(g) {
        rows.push(Row::item(
            Icon::Settings,
            tr("Server Settings"),
            admin(AdminUi::OpenSettings(g)),
        ));
    }
    if app.can_manage_channels(g) {
        rows.push(Row::item(
            Icon::Plus,
            tr("Create Channel"),
            Ui::Channel(ChannelUi::OpenCreate {
                guild: g,
                parent: None,
                category: false,
            }),
        ));
        rows.push(Row::item(
            Icon::Folder,
            tr("Create Category"),
            Ui::Channel(ChannelUi::OpenCreate {
                guild: g,
                parent: None,
                category: true,
            }),
        ));
    }
    if !rows.is_empty() {
        rows.push(Row::Separator);
    }
    let b = app.chat.guild_badge(g);
    if b.unread || b.mentions > 0 {
        rows.push(Row::item(
            Icon::Check,
            tr("Mark As Read"),
            Ui::MarkGuildRead(g),
        ));
    }
    if app.chat.is_guild_muted(g) {
        rows.push(Row::item(
            Icon::Bell,
            tr("Unmute Server"),
            Ui::MuteGuild(g, false),
        ));
    } else {
        let what = tr("Server").to_lowercase();
        for d in TIMED_MUTES {
            rows.push(Row::item(
                Icon::BellOff,
                trf(
                    tr("Mute {what} {when}"),
                    &[("what", &what), ("when", &d.label().to_lowercase())],
                ),
                Ui::MuteGuildFor(g, d),
            ));
        }
        rows.push(Row::item(
            Icon::BellOff,
            tr("Mute Server"),
            Ui::MuteGuild(g, true),
        ));
    }
    let suppressed = app.chat.suppress_everyone.contains(&g);
    rows.push(Row::item(
        if suppressed {
            Icon::Check
        } else {
            Icon::AtSign
        },
        tr("Suppress @everyone"),
        Ui::SuppressEveryone(g, !suppressed),
    ));
    let roles = app.chat.suppress_roles.contains(&g);
    rows.push(Row::item(
        if roles { Icon::Check } else { Icon::AtSign },
        tr("Suppress All Role @mentions"),
        Ui::SuppressRoles(g, !roles),
    ));
    let hidden = app.hide_muted.contains(&g);
    rows.push(Row::item(
        Icon::BellOff,
        if hidden {
            tr("Show All Channels")
        } else {
            tr("Hide Muted Channels")
        },
        Ui::HideMuted(g, !hidden),
    ));
    if app.developer_mode() {
        rows.push(Row::Separator);
        rows.push(Row::item(
            Icon::Copy,
            tr("Copy Server ID"),
            Ui::CopyToClipboard(g.to_string()),
        ));
    }
    // The owner cannot leave (only transfer or delete the server).
    if app.chat.guild(g).is_some() && !app.chat.owns_guild(g) {
        rows.push(Row::Separator);
        rows.push(Row::danger(
            Icon::LogOut,
            tr("Leave Server"),
            admin(AdminUi::AskLeave(g)),
        ));
    }
    rows.push(Row::Separator);
    rows
}

#[cfg(test)]
mod people_tests {
    use super::*;
    use crate::mock::ME;

    fn labels(rows: &[Row]) -> Vec<&str> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Item { label, .. } => Some(label.as_str()),
                Row::Separator => None,
            })
            .collect()
    }

    fn app() -> App {
        App::boot(crate::config::Config::for_tests()).0
    }

    #[test]
    fn friend_menu_offers_message_call_remove_block_and_note() {
        let app = app();
        let rows = user_rows(&app, Snowflake(2), None);
        let l = labels(&rows);
        for want in [
            "Message",
            "Edit Friend Nickname",
            "Remove Friend",
            "Block",
            "Note",
        ] {
            assert!(l.contains(&want), "{want} missing in {l:?}");
        }
        assert!(!l.contains(&"Add Friend"));
    }

    #[test]
    fn strangers_and_requests_get_the_matching_friend_item() {
        let app = app();
        let incoming = user_rows(&app, Snowflake(7), None);
        assert!(labels(&incoming).contains(&"Accept Friend Request"));
        let outgoing = user_rows(&app, Snowflake(8), None);
        assert!(labels(&outgoing).contains(&"Cancel Friend Request"));
        let implicit = user_rows(&app, Snowflake(9), None);
        assert!(labels(&implicit).contains(&"Add Friend"));
    }

    #[test]
    fn own_menu_has_no_friend_or_block_items() {
        let app = app();
        let rows = user_rows(&app, ME, None);
        let l = labels(&rows);
        for no in ["Message", "Block", "Note", "Add Friend"] {
            assert!(!l.contains(&no), "{no} in {l:?}");
        }
    }
}
