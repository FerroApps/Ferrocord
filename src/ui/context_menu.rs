//! Right-click menus: users, channels / DMs (and the shared card the
//! server menu in `ui::rail` is drawn with).

use crate::i18n::{tr, trf};
use iced::widget::{Space, button, column, container, mouse_area, row, rule, scrollable, text};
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

/// One menu line.
pub enum Row {
    Item {
        /// `None` leaves the icon column empty (the unchecked choices of a
        /// submenu).
        icon: Option<Icon>,
        label: String,
        action: Ui,
        danger: bool,
    },
    /// A line that opens `rows` in a second card beside the menu.
    Sub {
        icon: Icon,
        label: String,
        rows: Vec<Row>,
    },
    Separator,
}

impl Row {
    pub fn item(icon: Icon, label: impl Into<String>, action: Ui) -> Self {
        Self::Item {
            icon: Some(icon),
            label: label.into(),
            action,
            danger: false,
        }
    }

    pub fn danger(icon: Icon, label: impl Into<String>, action: Ui) -> Self {
        Self::Item {
            icon: Some(icon),
            label: label.into(),
            action,
            danger: true,
        }
    }

    /// A line without an icon (the durations of a mute submenu).
    pub fn plain(label: impl Into<String>, action: Ui) -> Self {
        Self::Item {
            icon: None,
            label: label.into(),
            action,
            danger: false,
        }
    }

    /// A choice of a submenu: ticked when `selected`.
    pub fn choice(label: impl Into<String>, selected: bool, action: Ui) -> Self {
        Self::Item {
            icon: selected.then_some(Icon::Check),
            label: label.into(),
            action,
            danger: false,
        }
    }

    /// A line with a `›` that opens `rows` beside the menu.
    pub fn sub(icon: Icon, label: impl Into<String>, rows: Vec<Row>) -> Self {
        Self::Sub {
            icon,
            label: label.into(),
            rows,
        }
    }
}

/// Width of a submenu card and the gap between it and the menu.
pub const SUB_W: f32 = 320.0;
const SUB_GAP: f32 = 2.0;

/// A built menu card: the element, its height, and the submenu that is open
/// (its rows and the top of the row that opened it, from the card's top).
struct Built<'a> {
    el: El<'a>,
    height: f32,
    sub: Option<(f32, Vec<Row>)>,
}

fn build<'a>(app: &App, rows: Vec<Row>, open: Option<usize>, width: f32) -> Built<'a> {
    let p = app.theme.palette;
    let mut height = 16.0 - 2.0;
    let mut col = column![].spacing(2).padding(8);
    let has_sub = rows.iter().any(|r| matches!(r, Row::Sub { .. }));
    // A submenu of plain lines (the mute durations) has no icon column.
    let lead_col = rows
        .iter()
        .any(|r| matches!(r, Row::Item { icon: Some(_), .. } | Row::Sub { .. }));
    let mut opened = None;
    // Entering a plain row closes the submenu (only matters with one).
    let leave = |b: El<'a>| -> El<'a> {
        if has_sub {
            mouse_area(b).on_enter(ui(Ui::MenuSub(None))).into()
        } else {
            b
        }
    };
    for (idx, r) in rows.into_iter().enumerate() {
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
                let lead: El<'a> = match i {
                    Some(i) => icon(i, 18.0, fg),
                    None => Space::new().width(18).height(18).into(),
                };
                let label_w = if lead_col { width - 60.0 } else { width - 32.0 };
                let mut line = row![].spacing(10).align_y(Alignment::Center);
                if lead_col {
                    line = line.push(lead);
                }
                line = line.push(
                    text(super::ellipsize(&label, label_w, 14.0, false))
                        .size(14)
                        .font(INTER_MEDIUM)
                        .width(Length::Fill)
                        .wrapping(text::Wrapping::None),
                );
                col = col.push(leave(
                    button(line)
                        .padding(Padding::from([6, 8]))
                        .width(Length::Fill)
                        .on_press(ui(action))
                        .style(theme::menu_item(p, danger))
                        .into(),
                ));
            }
            Row::Sub {
                icon: i,
                label,
                rows,
            } => {
                let is_open = open == Some(idx);
                if is_open {
                    // Top of this row (the padding plus what came before), less the
                    // submenu card's own padding: its first line sits level with it.
                    opened = Some((height - 6.0 - 8.0, rows));
                }
                height += ROW_H + 2.0;
                let fg = if is_open {
                    p.accent_text
                } else {
                    p.text_secondary
                };
                col = col.push(
                    mouse_area(
                        button(
                            row![
                                icon(i, 18.0, fg),
                                text(super::ellipsize(&label, width - 84.0, 14.0, false))
                                    .size(14)
                                    .font(INTER_MEDIUM)
                                    .width(Length::Fill)
                                    .wrapping(text::Wrapping::None),
                                icon(Icon::ChevronRight, 16.0, fg),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .padding(Padding::from([6, 8]))
                        .width(Length::Fill)
                        .on_press(ui(Ui::MenuSub(Some(idx))))
                        .style(theme::menu_item_open(p, is_open)),
                    )
                    .on_enter(ui(Ui::MenuSub(Some(idx)))),
                );
            }
        }
    }
    // Taller than the window: scroll instead of running off the screen.
    let max_h = input::window_size().height - MENU_MARGIN;
    let (el, height): (El<'a>, f32) = if height > max_h {
        // The rows scroll, so where a row sits is no longer known: the
        // submenu goes to the top.
        if let Some((y, _)) = opened.as_mut() {
            *y = 0.0;
        }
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
    Built {
        el: container(el).width(width).style(theme::popup(p)).into(),
        height,
        sub: opened,
    }
}

/// The menu card for `rows`, placed at `at` (clamped to the window).
pub fn card(app: &App, rows: Vec<Row>, at: Point) -> (El<'_>, Point) {
    card_sub(app, rows, at, None)
}

/// [`card`] with the submenu of row `open` beside it: to the right, or to
/// the left when there is no room, and kept inside the window vertically.
pub fn card_sub(app: &App, rows: Vec<Row>, at: Point, open: Option<usize>) -> (El<'_>, Point) {
    let win = input::window_size();
    let main = build(app, rows, open, MENU_W);
    let at = input::clamp_popup(at, Size::new(MENU_W, main.height), win);
    let Some((row_y, sub_rows)) = main.sub else {
        return (main.el, at);
    };
    let sub = build(app, sub_rows, None, SUB_W);
    let top = placement_top(row_y, sub.height, at.y, win.height);
    let before = Space::new().width(SUB_GAP);
    let lift = || Space::new().height(top);
    if sub_fits_right(at.x, win.width) {
        let side = column![lift(), sub.el];
        (
            row![main.el, before, side].align_y(Alignment::Start).into(),
            at,
        )
    } else {
        let side = column![lift(), sub.el];
        let x = (at.x - SUB_W - SUB_GAP).max(0.0);
        (
            row![side, before, main.el].align_y(Alignment::Start).into(),
            Point::new(x, at.y),
        )
    }
}

/// A submenu goes to the right of the menu when it fits in the window.
fn sub_fits_right(menu_x: f32, window_w: f32) -> bool {
    menu_x + MENU_W + SUB_GAP + SUB_W <= window_w - 8.0
}

/// Distance from the menu's top to the submenu's: level with the row that
/// opened it, moved up so the card stays inside the window.
fn placement_top(row_y: f32, sub_h: f32, menu_y: f32, window_h: f32) -> f32 {
    row_y.min(window_h - 8.0 - sub_h - menu_y).max(0.0)
}

/// The rows of the open user / channel / server menu.
fn open_rows(app: &App) -> Option<Vec<Row>> {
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
    Some(rows)
}

/// The open user / channel / server menu.
pub fn view(app: &App) -> Option<(El<'_>, Point)> {
    let m = app.ctx_menu?;
    Some(card_sub(app, open_rows(app)?, m.at, m.sub))
}

/// Index of the `nth` row of the open menu that has a submenu (screenshots).
pub fn nth_sub(app: &App, nth: usize) -> Option<usize> {
    open_rows(app)?
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, Row::Sub { .. }))
        .map(|(i, _)| i)
        .nth(nth)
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

/// "Mute channel ›" with its durations, or "Unmute channel" when muted.
/// `what` is lowercase ("channel", "category", "conversation").
fn mute_row(app: &App, c: ChannelId, what: &str) -> Row {
    if app.chat.is_channel_muted(c) {
        return Row::item(
            Icon::Bell,
            trf(tr("Unmute {what}"), &[("what", &what)]),
            Ui::UnmuteChannel(c),
        );
    }
    let durations = MuteDuration::ALL
        .into_iter()
        .map(|d| Row::plain(d.label(), Ui::MuteChannel(c, d)))
        .collect();
    Row::sub(
        Icon::BellOff,
        trf(tr("Mute {what}"), &[("what", &what)]),
        durations,
    )
}

/// "Notification Settings ›" of a server channel: what notifies, the
/// current choice ticked.
fn notify_row(app: &App, c: ChannelId) -> Row {
    let current = app.chat.channel_notify(c).level;
    let levels = [
        NotifyLevel::Default,
        NotifyLevel::All,
        NotifyLevel::Mentions,
        NotifyLevel::Nothing,
    ]
    .into_iter()
    .map(|l| Row::choice(l.label(), l == current, Ui::SetChannelLevel(c, l)))
    .collect();
    Row::sub(Icon::Bell, tr("Notification Settings"), levels)
}

/// "Mute server ›" with its durations, or "Unmute server" when muted.
fn mute_guild_row(app: &App, g: GuildId) -> Row {
    if app.chat.is_guild_muted(g) {
        return Row::item(Icon::Bell, tr("Unmute Server"), Ui::MuteGuild(g, false));
    }
    let durations = MuteDuration::ALL
        .into_iter()
        .map(|d| {
            let action = if d == MuteDuration::Forever {
                Ui::MuteGuild(g, true)
            } else {
                Ui::MuteGuildFor(g, d)
            };
            Row::plain(d.label(), action)
        })
        .collect();
    Row::sub(Icon::BellOff, tr("Mute Server"), durations)
}

/// "Notification Settings ›" of a server: the @everyone and role-mention
/// switches, ticked while on.
fn guild_notify_row(app: &App, g: GuildId) -> Row {
    let everyone = app.chat.suppress_everyone.contains(&g);
    let roles = app.chat.suppress_roles.contains(&g);
    Row::sub(
        Icon::Bell,
        tr("Notification Settings"),
        vec![
            Row::choice(
                tr("Suppress @everyone"),
                everyone,
                Ui::SuppressEveryone(g, !everyone),
            ),
            Row::choice(
                tr("Suppress All Role @mentions"),
                roles,
                Ui::SuppressRoles(g, !roles),
            ),
        ],
    )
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
        rows.push(mute_row(app, c, &what));
        if ch.guild_id.is_some() {
            rows.push(notify_row(app, c));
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
        rows.push(mute_row(app, c, &what));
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
    rows.push(mute_guild_row(app, g));
    rows.push(guild_notify_row(app, g));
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
                Row::Item { label, .. } | Row::Sub { label, .. } => Some(label.as_str()),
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

#[cfg(test)]
mod submenu_tests {
    use super::*;
    use crate::mock;

    fn app() -> App {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        a.chat.load_ready(&mock::ready());
        a
    }

    fn subs(rows: &[Row]) -> Vec<(&str, usize)> {
        rows.iter()
            .filter_map(|r| match r {
                Row::Sub { label, rows, .. } => Some((label.as_str(), rows.len())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_channel_menu_groups_muting_and_notifications_in_submenus() {
        let app = app();
        let rows = channel_rows(&app, mock::CH_GENERAL);
        let s = subs(&rows);
        assert!(
            s.contains(&("Mute channel", MuteDuration::ALL.len())),
            "{s:?}"
        );
        assert!(s.contains(&("Notification Settings", 4)), "{s:?}");
        // No flat "Mute channel for 1 hour" left next to them.
        assert!(!rows.iter().any(|r| matches!(
            r,
            Row::Item { label, .. } if label.starts_with("Mute ")
        )));
    }

    #[test]
    fn the_server_menu_groups_muting_and_notifications_in_submenus() {
        let app = app();
        let rows = guild_rows(&app, mock::GUILD_RUST);
        let s = subs(&rows);
        assert!(
            s.contains(&("Mute Server", MuteDuration::ALL.len())),
            "{s:?}"
        );
        assert!(s.contains(&("Notification Settings", 2)), "{s:?}");
    }

    #[test]
    fn the_current_notification_level_is_ticked() {
        let app = app();
        let Row::Sub { rows, .. } = notify_row(&app, mock::CH_GENERAL) else {
            panic!("not a submenu");
        };
        let ticked = rows
            .iter()
            .filter(|r| matches!(r, Row::Item { icon: Some(_), .. }))
            .count();
        assert_eq!(ticked, 1);
    }

    #[test]
    fn a_submenu_opens_to_the_right_unless_it_would_leave_the_window() {
        assert!(sub_fits_right(100.0, 1280.0));
        assert!(!sub_fits_right(1280.0 - MENU_W, 1280.0));
    }

    #[test]
    fn a_submenu_stays_level_with_its_row_and_inside_the_window() {
        // Plenty of room: level with the row.
        assert_eq!(placement_top(100.0, 200.0, 50.0, 800.0), 100.0);
        // Near the bottom: lifted so its foot is inside the window.
        let top = placement_top(400.0, 300.0, 300.0, 800.0);
        assert!(300.0 + top + 300.0 <= 800.0);
        // Never above the menu's top.
        assert_eq!(placement_top(0.0, 900.0, 0.0, 800.0), 0.0);
    }
}
