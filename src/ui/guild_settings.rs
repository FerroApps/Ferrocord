//! The pages of Server Settings beyond Overview and Roles, and their
//! confirmations.

use iced::widget::{Space, column, container, image, pick_list, row, text, text_input};
use iced::{Alignment, Length};

use super::channel_settings::{danger, invite_details, row_button};
use super::icons::{Icon, icon};
use super::servers::{card, error_line, label, primary, secondary};
use super::settings::{note, title, toggle};
use super::theme::{self, INTER, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::channel_settings::Fetch;
use crate::app::guild_admin::{AdminUi, IconChange, InviteState, SettingsForm};
use crate::app::guild_settings::{
    AFK_TIMEOUTS, AUDIT_ACTIONS, AuditUi, AutoModUi, BanUi, Choice, Confirm, EmojiUi, INVITE_AGES,
    INVITE_USES, IntegrationUi, InviteOpt, MemberUi, OverviewUi, PRUNE_DAYS, ServerInviteUi,
    ServerUi, StickerUi,
};
use crate::app::permissions::{BAN_MEMBERS, KICK_MEMBERS};
use crate::app::role_admin::{ModKind, RoleUi};
use crate::app::{App, Message, Ui};
use crate::i18n::{tr, trf};
use crate::net::model::*;
use crate::net::rest::guild::invite_url;
use crate::net::rest::server::AuditEntry;

fn su(u: impl Into<ServerUi>) -> Message {
    ui(Ui::Server(u.into()))
}

/// Most rows a list draws; the filter narrows longer ones.
const ROWS_MAX: usize = 200;

/// A text field in the style of the pages.
fn field<'a>(
    app: &'a App,
    placeholder: &'a str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> iced::widget::TextInput<'a, Message> {
    let t = &app.theme;
    text_input(placeholder, value)
        .on_input(on_input)
        .size(t.metrics.font_s)
        .font(INTER)
        .padding(10)
        .style(theme::input(t.palette, t.palette.bg_app))
}

/// A list row: a name, details under it, and its buttons.
fn entry<'a>(app: &'a App, name: String, details: String, buttons: Vec<El<'a>>) -> El<'a> {
    let t = &app.theme;
    let mut info = column![
        text(name)
            .size(t.metrics.font_m)
            .color(t.palette.text_normal)
    ]
    .spacing(2)
    .width(Length::Fill);
    if !details.is_empty() {
        info = info.push(note(app, details));
    }
    let mut r = row![info].spacing(8).align_y(Alignment::Center);
    for b in buttons {
        r = r.push(b);
    }
    r.into()
}

/// A button of a row, disabled while a change is on its way.
fn action<'a>(app: &'a App, label: &str, msg: Message) -> El<'a> {
    danger(app, label, (!app.admin.server.busy).then_some(msg))
}

/// A labelled drop-down list.
fn select<'a, T: Clone + PartialEq + 'a>(
    app: &'a App,
    title: &str,
    options: Vec<Choice<T>>,
    current: T,
    on_select: impl Fn(T) -> Message + 'a,
) -> El<'a> {
    let selected = options.iter().find(|c| c.value == current).cloned();
    column![
        label(app, title),
        pick_list(options, selected, move |c: Choice<T>| on_select(c.value))
            .text_size(app.theme.metrics.font_s)
            .width(Length::Fill),
    ]
    .spacing(8)
    .into()
}

/// "None" and the channels of `g` of one kind, in list order.
fn channel_choices(app: &App, g: GuildId, kind: ChannelKind) -> Vec<Choice<Option<ChannelId>>> {
    let mut list: Vec<&Channel> = app
        .chat
        .channels
        .values()
        .filter(|c| c.guild_id == Some(g) && c.kind == kind)
        .collect();
    list.sort_by_key(|c| (c.position, c.id));
    let mut out = vec![Choice {
        value: None,
        label: tr("None").to_owned(),
    }];
    out.extend(list.into_iter().map(|c| Choice {
        value: Some(c.id),
        label: c.name.clone().unwrap_or_default(),
    }));
    out
}

/// A banner or splash: what is set, upload and remove.
fn image_setting<'a>(app: &'a App, f: &'a SettingsForm, splash: bool) -> El<'a> {
    let (title, hint, change, stored) = if splash {
        (
            tr("Invite Background"),
            tr("Discord only accepts it with Boost level 1."),
            &f.splash,
            f.draft.splash,
        )
    } else {
        (
            tr("Server Banner"),
            tr("Discord only accepts it with Boost level 2."),
            &f.banner,
            f.draft.banner,
        )
    };
    let (status, set) = match change {
        IconChange::Keep if stored => (tr("An image is set.").to_owned(), true),
        IconChange::Keep => (tr("No image.").to_owned(), false),
        IconChange::Remove => (tr("It will be removed.").to_owned(), false),
        IconChange::Set { path, .. } => {
            let n = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (trf(tr("New image: {n}"), &[("n", &n)]), true)
        }
    };
    let mut buttons = row![secondary(
        app,
        tr("Upload Image"),
        Ui::Server(OverviewUi::PickImage(splash).into()),
    )]
    .spacing(8);
    if set {
        buttons = buttons.push(secondary(
            app,
            tr("Remove"),
            Ui::Server(OverviewUi::RemoveImage(splash).into()),
        ));
    }
    column![
        label(app, title),
        note(app, status),
        note(app, hint),
        buttons
    ]
    .spacing(8)
    .into()
}

/// The fields of Server Overview below the name.
pub(super) fn overview_extras<'a>(app: &'a App, f: &'a SettingsForm) -> El<'a> {
    if f.info.is_none() {
        return note(
            app,
            if f.error.is_some() {
                ""
            } else {
                tr("Loading…")
            },
        );
    }
    let g = f.guild;
    let timeouts = AFK_TIMEOUTS
        .into_iter()
        .map(|(value, name)| Choice {
            value,
            label: tr(name).to_owned(),
        })
        .collect();
    let notifications = vec![
        Choice {
            value: 0,
            label: tr("All Messages").to_owned(),
        },
        Choice {
            value: 1,
            label: tr("Only @mentions").to_owned(),
        },
    ];
    column![
        column![
            label(app, tr("Description")),
            field(
                app,
                tr("What is this server about?"),
                &f.draft.description,
                |s| su(OverviewUi::Description(s)),
            ),
        ]
        .spacing(8),
        select(
            app,
            tr("Inactive Channel"),
            channel_choices(app, g, ChannelKind::Voice),
            f.draft.afk_channel,
            |c| su(OverviewUi::AfkChannel(c)),
        ),
        select(
            app,
            tr("Inactive Timeout"),
            timeouts,
            f.draft.afk_timeout,
            |s| su(OverviewUi::AfkTimeout(s)),
        ),
        select(
            app,
            tr("System Messages Channel"),
            channel_choices(app, g, ChannelKind::Text),
            f.draft.system_channel,
            |c| su(OverviewUi::SystemChannel(c)),
        ),
        select(
            app,
            tr("Default Notification Settings"),
            notifications,
            f.draft.notifications,
            |n| su(OverviewUi::Notifications(n)),
        ),
        image_setting(app, f, false),
        image_setting(app, f, true),
    ]
    .spacing(20)
    .into()
}

pub(super) fn bans_page(app: &App) -> El<'_> {
    let state = &app.admin.server.bans;
    let mut col = column![title(app, tr("Bans"))].spacing(12);
    col = col.push(field(app, tr("Search bans"), &state.filter, |s| {
        su(BanUi::Filter(s))
    }));
    col = col.push(error_line(app, &app.admin.server.error));
    match &state.list {
        Fetch::Idle => {}
        Fetch::Loading => col = col.push(note(app, tr("Loading…"))),
        Fetch::Ready(_) => {
            let shown = state.shown();
            if shown.is_empty() {
                col = col.push(note(app, tr("No bans found.")));
            }
            for b in shown.into_iter().take(ROWS_MAX) {
                let details = match &b.reason {
                    Some(r) => trf(
                        tr("{username} · Reason: {reason}"),
                        &[("username", &b.username), ("reason", r)],
                    ),
                    None => b.username.clone(),
                };
                let unban = action(app, tr("Unban"), su(BanUi::AskUnban(b.user)));
                col = col.push(entry(app, b.name.clone(), details, vec![unban]));
            }
        }
    }
    col.into()
}

/// Side of a picture in a list.
const THUMB: f32 = 32.0;

/// A small picture, or a placeholder until it is downloaded.
fn thumb<'a>(app: &'a App, handle: Option<&image::Handle>) -> El<'a> {
    match handle {
        Some(h) => image(h.clone()).width(THUMB).height(THUMB).into(),
        None => container(icon(Icon::Image, 16.0, app.theme.palette.text_muted))
            .center(THUMB)
            .into(),
    }
}

/// A row with a picture whose name can be edited in place.
fn asset_row<'a>(
    app: &'a App,
    picture: El<'a>,
    name: &str,
    renaming: Option<&str>,
    messages: [Message; 4],
    on_rename: impl Fn(String) -> Message + 'a,
) -> El<'a> {
    let t = &app.theme;
    let [edit, save, cancel, delete] = messages;
    let free = !app.admin.server.busy;
    let r = row![picture].spacing(8).align_y(Alignment::Center);
    match renaming {
        Some(new) => r
            .push(field(app, tr("Name"), new, on_rename).on_submit(save.clone()))
            .push(row_button(app, Icon::Check, free.then_some(save)))
            .push(row_button(app, Icon::X, Some(cancel))),
        None => r
            .push(
                text(name.to_owned())
                    .size(t.metrics.font_m)
                    .color(t.palette.text_normal)
                    .width(Length::Fill),
            )
            .push(row_button(app, Icon::Pencil, free.then_some(edit)))
            .push(row_button(app, Icon::Trash, free.then_some(delete))),
    }
    .into()
}

pub(super) fn emojis_page(app: &App, g: GuildId) -> El<'_> {
    let state = &app.admin.server.emojis;
    let mut col = column![
        row![
            title(app, tr("Emoji")),
            Space::new().width(Length::Fill),
            primary(
                app,
                tr("Upload Emoji"),
                (!app.admin.server.busy).then_some(Ui::Server(EmojiUi::Upload.into())),
            ),
        ]
        .align_y(Alignment::Center),
        note(app, tr("PNG, JPEG, GIF or WebP, 256 KB at most.")),
        error_line(app, &app.admin.server.error),
    ]
    .spacing(12);
    let emojis = app
        .chat
        .guild(g)
        .map(|x| x.emojis.as_slice())
        .unwrap_or(&[]);
    if emojis.is_empty() {
        col = col.push(note(app, tr("This server has no custom emoji.")));
    }
    for e in emojis.iter().take(ROWS_MAX * 2) {
        let renaming = state
            .renaming
            .as_ref()
            .filter(|(id, _)| *id == e.id)
            .map(|(_, n)| n.as_str());
        col = col.push(asset_row(
            app,
            thumb(app, app.emoji_frame(e.id)),
            &e.name,
            renaming,
            [
                su(EmojiUi::Edit(Some(e.id))),
                su(EmojiUi::SaveName),
                su(EmojiUi::Edit(None)),
                su(EmojiUi::AskDelete(e.id)),
            ],
            |s| su(EmojiUi::Rename(s)),
        ));
    }
    col.into()
}

pub(super) fn stickers_page(app: &App, g: GuildId) -> El<'_> {
    let state = &app.admin.server.stickers;
    let upload = (state.can_upload() && !app.admin.server.busy)
        .then_some(Ui::Server(StickerUi::Upload.into()));
    let mut col = column![
        title(app, tr("Stickers")),
        note(app, tr("PNG, APNG or GIF of 320×320, 512 KB at most.")),
        row![
            field(app, tr("Sticker name"), &state.name, |s| su(
                StickerUi::NewName(s)
            )),
            field(app, tr("Related emoji"), &state.tags, |s| su(
                StickerUi::NewTags(s)
            )),
            primary(app, tr("Upload Sticker"), upload),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        error_line(app, &app.admin.server.error),
    ]
    .spacing(12);
    let stickers = app
        .chat
        .guild(g)
        .map(|x| x.stickers.as_slice())
        .unwrap_or(&[]);
    if stickers.is_empty() {
        col = col.push(note(app, tr("This server has no stickers.")));
    }
    for s in stickers {
        let renaming = state
            .renaming
            .as_ref()
            .filter(|(id, _)| *id == s.id)
            .map(|(_, n)| n.as_str());
        let url = s.image_url(&app.cfg.cdn_url);
        col = col.push(asset_row(
            app,
            thumb(app, url.as_deref().and_then(|u| app.image(u))),
            &s.name,
            renaming,
            [
                su(StickerUi::Edit(Some(s.id))),
                su(StickerUi::SaveName),
                su(StickerUi::Edit(None)),
                su(StickerUi::AskDelete(s.id)),
            ],
            |new| su(StickerUi::Rename(new)),
        ));
    }
    col.into()
}

fn io(o: InviteOpt) -> Message {
    ui(Ui::Admin(AdminUi::InviteOption(o)))
}

/// What the shown link allows.
fn invite_summary(i: &InviteState) -> String {
    let age = INVITE_AGES
        .into_iter()
        .find(|(s, _)| *s == i.made.max_age)
        .map_or("", |(_, name)| tr(name));
    let uses = if i.made.max_uses == 0 {
        tr("No limit").to_owned()
    } else {
        i.made.max_uses.to_string()
    };
    trf(
        tr("Link expires after: {age} · Uses: {uses}"),
        &[("age", &age), ("uses", &uses)],
    )
}

/// Under the link of the "Invite People" dialog: send it to a friend, and
/// make another one with other options.
pub(super) fn invite_options<'a>(app: &'a App, i: &'a InviteState) -> El<'a> {
    let t = &app.theme;
    let mut col = column![note(app, invite_summary(i))].spacing(8);
    if i.code.is_some() {
        col = col.push(label(app, tr("Send to a friend")));
        col = col.push(field(app, tr("Search friends"), &i.search, |s| {
            io(InviteOpt::Search(s))
        }));
        for (user, name) in app.invite_friends(&i.search).into_iter().take(4) {
            let button: El<'a> = if i.sent.contains(&user) {
                note(app, tr("Sent"))
            } else {
                secondary(
                    app,
                    tr("Send"),
                    Ui::Admin(AdminUi::InviteOption(InviteOpt::Send(user))),
                )
            };
            col = col.push(
                row![
                    text(name)
                        .size(t.metrics.font_s)
                        .color(t.palette.text_normal)
                        .width(Length::Fill),
                    button,
                ]
                .align_y(Alignment::Center),
            );
        }
    }
    let ages = INVITE_AGES
        .into_iter()
        .map(|(value, name)| Choice {
            value,
            label: tr(name).to_owned(),
        })
        .collect();
    let uses = INVITE_USES
        .into_iter()
        .map(|value| Choice {
            value,
            label: if value == 0 {
                tr("No limit").to_owned()
            } else {
                value.to_string()
            },
        })
        .collect();
    col = col.push(
        row![
            select(app, tr("Expire after"), ages, i.options.max_age, |s| io(
                InviteOpt::MaxAge(s)
            )),
            select(app, tr("Max uses"), uses, i.options.max_uses, |n| io(
                InviteOpt::MaxUses(n)
            )),
        ]
        .spacing(8),
    );
    col = col.push(toggle(
        app,
        tr("Temporary membership"),
        tr("They are removed when they disconnect unless given a role."),
        i.options.temporary,
        io(InviteOpt::Temporary(!i.options.temporary)),
    ));
    col.push(secondary(
        app,
        tr("Generate a new link"),
        Ui::Admin(AdminUi::InviteOption(InviteOpt::Generate)),
    ))
    .into()
}

pub(super) fn invites_page(app: &App) -> El<'_> {
    let mut col = column![
        title(app, tr("Invites")),
        error_line(app, &app.admin.server.error),
    ]
    .spacing(12);
    match &app.admin.server.invites.list {
        Fetch::Idle => {}
        Fetch::Loading => col = col.push(note(app, tr("Loading…"))),
        Fetch::Ready(list) => {
            if list.is_empty() {
                col = col.push(note(app, tr("This server has no invites.")));
            }
            let now = crate::mock::now_ms();
            for i in list.iter().take(ROWS_MAX) {
                let code = &i.invite.code;
                let copy = row_button(
                    app,
                    Icon::Copy,
                    Some(su(ServerInviteUi::Copy(code.clone()))),
                );
                let revoke = action(
                    app,
                    tr("Revoke"),
                    su(ServerInviteUi::AskRevoke(code.clone())),
                );
                col = col.push(entry(
                    app,
                    invite_url(&code.0),
                    format!("#{} · {}", i.channel, invite_details(&i.invite, now)),
                    vec![copy, revoke],
                ));
            }
        }
    }
    col.into()
}

pub(super) fn members_page(app: &App, g: GuildId) -> El<'_> {
    let state = &app.admin.server.members;
    let roles: Vec<&Role> = app
        .chat
        .guild(g)
        .map(crate::app::role_admin::sorted_roles)
        .unwrap_or_default();
    let mut role_choices = vec![Choice {
        value: None,
        label: tr("All roles").to_owned(),
    }];
    role_choices.extend(roles.iter().filter(|r| r.id != g).map(|r| Choice {
        value: Some(r.id),
        label: r.name.clone(),
    }));
    let mut col = column![title(app, tr("Members"))].spacing(12);
    if app.can_prune(g) {
        let days = PRUNE_DAYS
            .into_iter()
            .map(|value| Choice {
                value,
                label: trf(tr("{days} days"), &[("days", &value)]),
            })
            .collect();
        col = col.push(
            row![
                select(app, tr("Offline for"), days, state.days, |d| su(
                    MemberUi::PruneDays(d)
                )),
                danger(
                    app,
                    tr("Prune Members"),
                    (!app.admin.server.busy).then(|| su(MemberUi::CountPrune)),
                ),
            ]
            .spacing(12)
            .align_y(Alignment::End),
        );
        col = col.push(note(
            app,
            tr("Only members without roles are removed. You see how many before confirming."),
        ));
    }
    col = col.push(
        row![
            field(app, tr("Search members"), &state.filter, |s| su(
                MemberUi::Filter(s)
            )),
            select(app, tr("Role"), role_choices, state.role, |r| su(
                MemberUi::Role(r)
            )),
        ]
        .spacing(8)
        .align_y(Alignment::End),
    );
    col = col.push(note(app, tr("The 250 newest members are listed.")));
    col = col.push(error_line(app, &app.admin.server.error));
    match &state.list {
        Fetch::Idle => {}
        Fetch::Loading => col = col.push(note(app, tr("Loading…"))),
        Fetch::Ready(_) => {
            let now = crate::mock::now_ms();
            for m in state.shown().into_iter().take(ROWS_MAX) {
                let names: Vec<&str> = roles
                    .iter()
                    .filter(|r| r.id != g && m.roles.contains(&r.id))
                    .map(|r| r.name.as_str())
                    .collect();
                let mut details = vec![m.username.clone()];
                if let Some(ms) = m.joined_ms {
                    details.push(trf(
                        tr("Joined {time}"),
                        &[("time", &super::format_timestamp(ms, now))],
                    ));
                }
                if !names.is_empty() {
                    details.push(names.join(", "));
                }
                let mut buttons = Vec::new();
                for (bit, kind, name) in [
                    (KICK_MEMBERS, ModKind::Kick, tr("Kick")),
                    (BAN_MEMBERS, ModKind::Ban, tr("Ban")),
                ] {
                    if app.can_moderate(g, m.user, bit) {
                        // The dialog of the member menu asks for the reason
                        // and confirms.
                        buttons.push(secondary(
                            app,
                            name,
                            Ui::Roles(RoleUi::OpenModeration {
                                guild: g,
                                user: m.user,
                                kind,
                            }),
                        ));
                    }
                }
                col = col.push(entry(app, m.name.clone(), details.join(" · "), buttons));
            }
        }
    }
    col.into()
}

/// What an entry changed: the user, role or channel it names.
fn audit_target(app: &App, g: GuildId, e: &AuditEntry) -> Option<String> {
    if let Some(name) = &e.target {
        return Some(name.clone());
    }
    let id = e.target_id?;
    if let Some(c) = app.chat.channels.get(&id) {
        return c.name.as_ref().map(|n| format!("#{n}"));
    }
    app.chat
        .guild(g)
        .and_then(|x| x.roles.iter().find(|r| r.id == id))
        .map(|r| r.name.clone())
}

pub(super) fn audit_page(app: &App, g: GuildId) -> El<'_> {
    let state = &app.admin.server.audit;
    let mut choices = vec![Choice {
        value: None,
        label: tr("All actions").to_owned(),
    }];
    choices.extend(AUDIT_ACTIONS.into_iter().map(|(value, name)| Choice {
        value: Some(value),
        label: tr(name).to_owned(),
    }));
    let mut col = column![
        title(app, tr("Audit Log")),
        select(app, tr("Action"), choices, state.action, |a| su(
            AuditUi::Filter(a)
        )),
        error_line(app, &app.admin.server.error),
    ]
    .spacing(12);
    let now = crate::mock::now_ms();
    for e in &state.entries {
        let action = AUDIT_ACTIONS
            .into_iter()
            .find(|(a, _)| *a == e.action)
            .map_or_else(
                || trf(tr("Action {number}"), &[("number", &e.action)]),
                |(_, name)| tr(name).to_owned(),
            );
        let heading = match audit_target(app, g, e) {
            Some(target) => format!("{action}: {target}"),
            None => action,
        };
        let mut details = vec![super::format_timestamp(e.id.timestamp_ms(), now)];
        if !e.by.is_empty() {
            details.push(trf(tr("By {name}"), &[("name", &e.by)]));
        }
        if let Some(r) = &e.reason {
            details.push(trf(tr("Reason: {reason}"), &[("reason", r)]));
        }
        col = col.push(entry(app, heading, details.join(" · "), vec![]));
    }
    if state.loading {
        col = col.push(note(app, tr("Loading…")));
    } else if state.more {
        col = col.push(secondary(
            app,
            tr("Load More"),
            Ui::Server(AuditUi::LoadMore.into()),
        ));
    } else if state.entries.is_empty() {
        col = col.push(note(app, tr("Nothing in the log.")));
    }
    col.into()
}

pub(super) fn automod_page(app: &App) -> El<'_> {
    let state = &app.admin.server.automod;
    let busy = app.admin.server.busy;
    let create = (state.can_create() && !busy).then_some(Ui::Server(AutoModUi::Create.into()));
    let mut col = column![
        title(app, tr("AutoMod")),
        note(
            app,
            tr("A new rule blocks messages with any of its words and is on right away."),
        ),
        field(app, tr("Rule name"), &state.name, |s| su(AutoModUi::Name(
            s
        ))),
        field(
            app,
            tr("Blocked words, separated by commas"),
            &state.words,
            |s| su(AutoModUi::Words(s)),
        ),
        primary(app, tr("Create Rule"), create),
        error_line(app, &app.admin.server.error),
    ]
    .spacing(12);
    match &state.list {
        Fetch::Idle => {}
        Fetch::Loading => col = col.push(note(app, tr("Loading…"))),
        Fetch::Ready(list) => {
            if list.is_empty() {
                col = col.push(note(app, tr("This server has no AutoMod rules.")));
            }
            for r in list {
                let kind = match r.trigger {
                    1 => tr("Blocked words"),
                    3 => tr("Spam"),
                    4 => tr("Preset word lists"),
                    5 => tr("Mention spam"),
                    _ => tr("Other rule"),
                };
                let state_name = if r.enabled { tr("On") } else { tr("Off") };
                let mut details = format!("{kind} · {state_name}");
                if !r.words.is_empty() {
                    details.push_str(" · ");
                    details.push_str(&super::ellipsize(
                        &r.words.join(", "),
                        300.0,
                        app.theme.metrics.font_s,
                        false,
                    ));
                }
                let flip = secondary(
                    app,
                    if r.enabled {
                        tr("Turn Off")
                    } else {
                        tr("Turn On")
                    },
                    Ui::Server(AutoModUi::Enable(r.id, !r.enabled).into()),
                );
                let delete = action(app, tr("Delete"), su(AutoModUi::AskDelete(r.id)));
                col = col.push(entry(app, r.name.clone(), details, vec![flip, delete]));
            }
        }
    }
    col.into()
}

/// Verification level, media filter and the pauses against raids.
pub(super) fn safety_page<'a>(app: &'a App, f: &'a SettingsForm) -> El<'a> {
    let mut col = column![title(app, tr("Safety Setup"))].spacing(20);
    if f.info.is_none() {
        col = col.push(error_line(app, &f.error));
        return col.push(note(app, tr("Loading…"))).into();
    }
    let choices = |names: &[&'static str]| -> Vec<Choice<u8>> {
        names
            .iter()
            .zip(0..)
            .map(|(name, value)| Choice {
                value,
                label: tr(name).to_owned(),
            })
            .collect()
    };
    col = col.push(select(
        app,
        tr("Verification Level"),
        choices(&[
            "None",
            "Low: verified email",
            "Medium: registered for 5 minutes",
            "High: member for 10 minutes",
            "Highest: verified phone",
        ]),
        f.draft.verification,
        |v| su(OverviewUi::Verification(v)),
    ));
    col = col.push(select(
        app,
        tr("Sensitive Media Filter"),
        choices(&[
            "Don't scan any media",
            "Scan members without roles",
            "Scan all members",
        ]),
        f.draft.content_filter,
        |c| su(OverviewUi::ContentFilter(c)),
    ));
    let now = crate::mock::now_ms();
    for (invites, until) in [
        (true, f.draft.invites_paused_ms),
        (false, f.draft.dms_paused_ms),
    ] {
        let paused = until.filter(|t| *t > now);
        let (name, button) = match (invites, paused.is_some()) {
            (true, false) => (tr("Invites"), tr("Pause for 24 hours")),
            (false, false) => (
                tr("Direct messages between members"),
                tr("Pause for 24 hours"),
            ),
            (true, true) => (tr("Invites"), tr("Resume")),
            (false, true) => (tr("Direct messages between members"), tr("Resume")),
        };
        let status = match paused {
            Some(t) => trf(
                tr("Paused until {time}"),
                &[("time", &super::format_timestamp(t, now))],
            ),
            None => tr("Allowed").to_owned(),
        };
        let on = paused.is_none();
        let message = if invites {
            OverviewUi::PauseInvites(on)
        } else {
            OverviewUi::PauseDms(on)
        };
        col = col.push(entry(
            app,
            name.to_owned(),
            status,
            vec![secondary(app, button, Ui::Server(message.into()))],
        ));
    }
    col.push(error_line(app, &app.admin.server.error))
        .push(error_line(app, &f.error))
        .into()
}

pub(super) fn integrations_page(app: &App) -> El<'_> {
    let state = &app.admin.server.integrations;
    let mut col = column![
        title(app, tr("Integrations")),
        error_line(app, &app.admin.server.error),
    ]
    .spacing(12);
    if state.hooks != Fetch::Idle {
        col = col.push(label(app, tr("Webhooks")));
    }
    match &state.hooks {
        Fetch::Idle => {}
        Fetch::Loading => col = col.push(note(app, tr("Loading…"))),
        Fetch::Ready(list) => {
            if list.is_empty() {
                col = col.push(note(app, tr("This server has no webhooks.")));
            }
            for h in list {
                let channel = h
                    .channel
                    .and_then(|c| app.chat.channels.get(&c))
                    .and_then(|c| c.name.as_ref())
                    .map(|n| format!("#{n}"))
                    .unwrap_or_default();
                let details = match &h.hook.source {
                    Some(source) => format!("{channel} · {source}"),
                    None => channel,
                };
                let mut buttons = Vec::new();
                if h.hook.token.is_some() {
                    buttons.push(row_button(
                        app,
                        Icon::Link,
                        Some(su(IntegrationUi::CopyUrl(h.hook.id))),
                    ));
                }
                buttons.push(action(
                    app,
                    tr("Delete"),
                    su(IntegrationUi::AskDeleteHook(h.hook.id)),
                ));
                col = col.push(entry(app, h.hook.name.clone(), details, buttons));
            }
        }
    }
    if state.apps != Fetch::Idle {
        col = col.push(label(app, tr("Bots and Apps")));
    }
    match &state.apps {
        Fetch::Idle => {}
        Fetch::Loading => col = col.push(note(app, tr("Loading…"))),
        Fetch::Ready(list) => {
            if list.is_empty() {
                col = col.push(note(app, tr("This server has no integrations.")));
            }
            for i in list {
                let remove = action(app, tr("Remove"), su(IntegrationUi::AskRemove(i.id)));
                let kind = if i.kind == "discord" {
                    tr("Discord app").to_owned()
                } else {
                    i.kind.clone()
                };
                col = col.push(entry(app, i.name.clone(), kind, vec![remove]));
            }
        }
    }
    col.into()
}

/// The question asked before a destructive change.
pub(super) fn confirm<'a>(app: &'a App, what: &'a Confirm) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let guild = app
        .admin
        .settings
        .as_ref()
        .and_then(|f| app.chat.guild(f.guild));
    let (heading, body, label) = match what {
        Confirm::Unban(user) => {
            let name = app
                .admin
                .server
                .bans
                .shown()
                .into_iter()
                .find(|b| b.user == *user)
                .map_or_else(|| user.to_string(), |b| b.name.clone());
            (
                tr("Unban"),
                trf(
                    tr("Unban {name}? They will be able to join again with an invite."),
                    &[("name", &name)],
                ),
                tr("Unban"),
            )
        }
        Confirm::DeleteEmoji(id) => {
            let name = guild
                .and_then(|g| g.emojis.iter().find(|e| e.id == *id))
                .map_or_else(String::new, |e| e.name.clone());
            (
                tr("Delete Emoji"),
                trf(
                    tr("Delete the emoji {name}? This cannot be undone."),
                    &[("name", &name)],
                ),
                tr("Delete"),
            )
        }
        Confirm::DeleteSticker(id) => {
            let name = guild
                .and_then(|g| g.stickers.iter().find(|s| s.id == *id))
                .map_or_else(String::new, |s| s.name.clone());
            (
                tr("Delete Sticker"),
                trf(
                    tr("Delete the sticker {name}? This cannot be undone."),
                    &[("name", &name)],
                ),
                tr("Delete"),
            )
        }
        Confirm::RevokeInvite(code) => (
            tr("Revoke Invite"),
            trf(
                tr("Revoke the invite {link}? Nobody will be able to join with it."),
                &[("link", &invite_url(&code.0))],
            ),
            tr("Revoke"),
        ),
        Confirm::Prune { days, count } => (
            tr("Prune Members"),
            trf(
                tr(
                    "Remove {count} members who have not been online for {days} days? They can only come back with an invite.",
                ),
                &[("count", count), ("days", days)],
            ),
            tr("Prune Members"),
        ),
        Confirm::DeleteServerHook(id) => {
            let name = match &app.admin.server.integrations.hooks {
                Fetch::Ready(list) => list
                    .iter()
                    .find(|h| h.hook.id == *id)
                    .map(|h| h.hook.name.clone()),
                _ => None,
            }
            .unwrap_or_default();
            (
                tr("Delete Webhook"),
                trf(
                    tr("Delete the webhook {name}? Anything posting with its URL stops working."),
                    &[("name", &name)],
                ),
                tr("Delete Webhook"),
            )
        }
        Confirm::RemoveIntegration(id) => {
            let name = match &app.admin.server.integrations.apps {
                Fetch::Ready(list) => list.iter().find(|i| i.id == *id).map(|i| i.name.clone()),
                _ => None,
            }
            .unwrap_or_default();
            (
                tr("Remove Integration"),
                trf(
                    tr(
                        "Remove {name} from this server? Its bot leaves and its webhooks stop working.",
                    ),
                    &[("name", &name)],
                ),
                tr("Remove"),
            )
        }
        Confirm::DeleteRule(id) => {
            let name = match &app.admin.server.automod.list {
                Fetch::Ready(list) => list.iter().find(|r| r.id == *id).map(|r| r.name.clone()),
                _ => None,
            }
            .unwrap_or_default();
            (
                tr("Delete Rule"),
                trf(
                    tr("Delete the AutoMod rule {name}? This cannot be undone."),
                    &[("name", &name)],
                ),
                tr("Delete"),
            )
        }
    };
    card(
        app,
        column![
            text(heading)
                .size(t.metrics.font_l)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
            text(body).size(t.metrics.font_m).color(p.text_normal),
            row![
                Space::new().width(Length::Fill),
                secondary(app, tr("Cancel"), Ui::Server(ServerUi::Cancel)),
                danger(app, label, Some(su(ServerUi::Confirm))),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ],
        440.0,
    )
}
