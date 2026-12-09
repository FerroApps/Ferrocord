//! The tabs of Edit Channel beyond the overview, and their confirmations.

use iced::widget::{
    Space, button, column, container, pick_list, row, scrollable, text, text_input,
};
use iced::{Alignment, Length, Padding};

use super::channel_admin::title_row;
use super::icons::{Icon, icon};
use super::servers::{card, error_line, label, primary, secondary};
use super::settings::{note, toggle};
use super::theme::{self, INTER, INTER_MEDIUM};
use super::{El, ui};
use crate::app::channel_admin::{ChannelUi, EditForm};
use crate::app::channel_settings::{
    ChannelTab, Confirm, Fetch, HookUi, InviteUi, PermChange, PermUi, TargetChoice, Tri,
    addable_targets, category_of, dirty, listed_targets, locks_out, same_overwrites, tri,
};
use crate::app::permissions::{self, CREATE_INSTANT_INVITE, VIEW_CHANNEL};
use crate::app::{App, Message, Ui};
use crate::i18n::{tr, trf};
use crate::net::model::*;
use crate::net::rest::channel_settings::{Invite, Webhook};
use crate::net::rest::guild::invite_url;

/// Height the scrolling part of a tab may take.
pub(super) const TAB_HEIGHT: f32 = 420.0;

fn cu(c: ChannelUi) -> Message {
    ui(Ui::Channel(c))
}

fn pu(u: PermUi) -> Message {
    cu(ChannelUi::Perm(u))
}

/// The tab buttons, when the user has more than the overview.
pub(super) fn tab_bar<'a>(app: &'a App, f: &'a EditForm) -> Option<El<'a>> {
    let t = &app.theme;
    let p = t.palette;
    let tabs = app.channel_tabs(f.channel);
    if tabs.len() < 2 {
        return None;
    }
    let mut r = row![].spacing(4);
    for tab in tabs {
        let name = match tab {
            ChannelTab::Overview => tr("Overview"),
            ChannelTab::Permissions => tr("Permissions"),
            ChannelTab::Invites => tr("Invites"),
            ChannelTab::Integrations => tr("Integrations"),
        };
        r = r.push(
            button(text(name).size(t.metrics.font_s).font(INTER_MEDIUM))
                .padding(Padding::from([6, 12]))
                .on_press(cu(ChannelUi::Tab(tab)))
                .style(theme::tab_button(p, f.tab == tab)),
        );
    }
    Some(r.into())
}

/// A button in the danger style; disabled while `msg` is `None`.
pub(super) fn danger<'a>(app: &App, s: &str, msg: Option<Message>) -> El<'a> {
    let t = &app.theme;
    let b = button(
        text(s.to_owned())
            .size(t.metrics.font_s)
            .font(INTER_MEDIUM)
            .color(t.palette.accent_text),
    )
    .padding(Padding::from([10, 20]))
    .style(theme::danger_button(t.palette));
    match msg {
        Some(m) => b.on_press(m),
        None => b,
    }
    .into()
}

/// The question that replaces the dialog before a destructive change.
pub(super) fn confirm<'a>(app: &'a App, f: &'a EditForm, what: &'a Confirm) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let (title, body, action, change) = match what {
        Confirm::Remove(id) => {
            let name = listed_targets(&app.chat, f.channel, None)
                .into_iter()
                .find(|x| x.id == *id)
                .map_or_else(String::new, |x| x.name);
            (
                tr("Remove Permissions"),
                trf(
                    tr("Remove every permission set for {name} in this channel?"),
                    &[("name", &name)],
                ),
                tr("Remove"),
                Some(PermChange::Remove(*id)),
            )
        }
        Confirm::Sync => (
            tr("Sync Permissions"),
            tr("The channel's permissions are replaced with the category's. This cannot be undone.")
                .to_owned(),
            tr("Sync Now"),
            category_of(&app.chat, f.channel)
                .map(|c| PermChange::Replace(c.overwrites.clone())),
        ),
        Confirm::Lockout(change) => (
            tr("Save Changes"),
            tr("Save these permissions?").to_owned(),
            tr("Save Anyway"),
            Some(change.clone()),
        ),
        Confirm::Revoke(code) => (
            tr("Revoke Invite"),
            trf(
                tr("Revoke the invite {link}? Nobody will be able to join with it."),
                &[("link", &invite_url(&code.0))],
            ),
            tr("Revoke"),
            None,
        ),
        Confirm::DeleteHook(id) => {
            let hook = match &f.hooks {
                Fetch::Ready(list) => list.iter().find(|h| h.id == *id),
                _ => None,
            };
            let name = hook.map_or_else(String::new, |h| h.name.clone());
            if hook.is_some_and(|h| h.follower) {
                (
                    tr("Unfollow Channel"),
                    trf(
                        tr("Stop receiving the announcements of {name} here?"),
                        &[("name", &name)],
                    ),
                    tr("Unfollow"),
                    None,
                )
            } else {
                (
                    tr("Delete Webhook"),
                    trf(
                        tr("Delete the webhook {name}? Anything posting with its URL stops working."),
                        &[("name", &name)],
                    ),
                    tr("Delete Webhook"),
                    None,
                )
            }
        }
    };
    let mut col = column![
        title_row(app, title.to_owned(), None),
        text(body).size(t.metrics.font_m).color(p.text_normal),
    ];
    if change.is_some_and(|c| locks_out(&app.chat, f.channel, &c)) {
        col = col.push(
            text(tr(
                "You would lose your own access to this channel or its settings.",
            ))
            .size(t.metrics.font_s)
            .color(p.danger),
        );
    }
    col = col.push(
        row![
            Space::new().width(Length::Fill),
            secondary(app, tr("Cancel"), Ui::Channel(ChannelUi::CancelConfirm)),
            danger(app, action, Some(cu(ChannelUi::Confirm))),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );
    card(app, col, 440.0)
}

pub(super) fn permissions_page<'a>(app: &'a App, f: &'a EditForm) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let Some(ch) = app.chat.channels.get(&f.channel) else {
        return note(app, "");
    };
    let Some(g) = ch.guild_id else {
        return note(app, "");
    };
    let grantable = app.chat.channel_permissions(f.channel);
    let mut col = column![].spacing(16);
    if let Some(cat) = category_of(&app.chat, f.channel) {
        let name = cat.name.clone().unwrap_or_default();
        let synced = same_overwrites(&ch.overwrites, &cat.overwrites);
        let mut r = row![
            text(if synced {
                trf(tr("Synced with category {name}"), &[("name", &name)])
            } else {
                trf(tr("Not synced with category {name}"), &[("name", &name)])
            })
            .size(t.metrics.font_s)
            .color(p.text_secondary)
            .width(Length::Fill)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if !synced && !f.busy {
            r = r.push(secondary(
                app,
                tr("Sync Now"),
                Ui::Channel(ChannelUi::Perm(PermUi::AskSync)),
            ));
        }
        col = col.push(r);
    }
    let private = f
        .draft
        .filter(|d| d.id == g)
        .unwrap_or_else(|| crate::app::channel_settings::stored(&app.chat, f.channel, g, false))
        .deny
        & VIEW_CHANNEL
        != 0;
    col = col.push(toggle(
        app,
        tr("Private Channel"),
        tr("Only the roles and members you allow can see it. Save to apply."),
        private,
        pu(PermUi::Private(!private)),
    ));

    let mut targets = column![label(app, tr("Roles and Members"))].spacing(4);
    for x in listed_targets(&app.chat, f.channel, f.draft.as_ref()) {
        let selected = f.draft.is_some_and(|d| d.id == x.id);
        let kind = if x.member {
            Icon::UserRound
        } else {
            Icon::Users
        };
        let name = x.name.clone();
        targets = targets.push(
            button(
                row![
                    icon(kind, 14.0, p.text_muted),
                    text(name).size(t.metrics.font_s),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([6, 8]))
            .on_press(pu(PermUi::Select(x)))
            .style(theme::list_row(p, selected)),
        );
    }
    let add = addable_targets(&app.chat, f.channel);
    if !add.is_empty() {
        targets = targets.push(
            pick_list(add, None::<TargetChoice>, |x| pu(PermUi::Select(x)))
                .placeholder(tr("Add…"))
                .text_size(t.metrics.font_s)
                .width(Length::Fill),
        );
    }

    let mut list = column![].spacing(6);
    if let Some(d) = f.draft {
        for (group, perms) in permissions::overwrite_groups(ch.kind) {
            list = list.push(label(app, group));
            for (bit, name) in perms {
                let now = tri(&d, bit);
                let mine = grantable & bit != 0 && !f.busy;
                let choice = |value: Tri, content: El<'a>| -> El<'a> {
                    let b = button(content)
                        .padding(Padding::from([4, 8]))
                        .style(theme::tab_button(p, now == value));
                    if mine {
                        b.on_press(pu(PermUi::Set(bit, value))).into()
                    } else {
                        b.into()
                    }
                };
                list = list.push(
                    row![
                        text(name)
                            .size(t.metrics.font_s)
                            .color(if mine { p.text_normal } else { p.text_muted })
                            .width(Length::Fill),
                        choice(Tri::Deny, icon(Icon::X, 14.0, p.danger)),
                        choice(
                            Tri::Inherit,
                            text("/").size(t.metrics.font_s).color(p.text_muted).into()
                        ),
                        choice(Tri::Allow, icon(Icon::Check, 14.0, p.accent)),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                );
            }
        }
    }
    col = col.push(row![container(targets).width(180), list.width(Length::Fill),].spacing(16));

    let changed = f.draft.is_some_and(|d| dirty(&app.chat, f.channel, &d));
    let removable = f.draft.is_some_and(|d| d.id != g);
    let mut footer = row![].spacing(8).align_y(Alignment::Center);
    if removable {
        let b = button(
            text(tr("Remove"))
                .size(t.metrics.font_s)
                .font(INTER_MEDIUM)
                .color(p.danger),
        )
        .padding(Padding::from([10, 8]))
        .style(theme::link_button(p));
        footer = footer.push(if f.busy {
            b
        } else {
            b.on_press(pu(PermUi::AskRemove))
        });
    }
    footer = footer.push(Space::new().width(Length::Fill));
    if changed {
        footer = footer.push(secondary(
            app,
            tr("Reset"),
            Ui::Channel(ChannelUi::Perm(PermUi::Reset)),
        ));
    }
    footer = footer.push(primary(
        app,
        if f.busy {
            tr("Saving…")
        } else {
            tr("Save Changes")
        },
        (changed && !f.busy).then_some(Ui::Channel(ChannelUi::Perm(PermUi::Save))),
    ));
    column![
        container(scrollable(
            container(col).padding(Padding::default().right(12))
        ))
        .max_height(TAB_HEIGHT),
        error_line(app, &f.error),
        footer,
    ]
    .spacing(12)
    .into()
}

/// A small icon button of a list row.
pub(super) fn row_button<'a>(app: &App, i: Icon, msg: Option<Message>) -> El<'a> {
    let p = app.theme.palette;
    let b = button(icon(i, 16.0, p.text_secondary))
        .padding(6)
        .style(theme::icon_button(p));
    match msg {
        Some(m) => b.on_press(m),
        None => b,
    }
    .into()
}

/// What an invite says under its link.
fn invite_details(i: &Invite, now_ms: u64) -> String {
    let mut parts = Vec::new();
    if let Some(name) = &i.inviter {
        parts.push(trf(tr("By {name}"), &[("name", name)]));
    }
    parts.push(if i.max_uses == 0 {
        trf(tr("Uses: {uses}"), &[("uses", &i.uses)])
    } else {
        trf(
            tr("Uses: {uses} of {max}"),
            &[("uses", &i.uses), ("max", &i.max_uses)],
        )
    });
    parts.push(match i.expires_ms {
        Some(ms) => trf(
            tr("Expires: {time}"),
            &[("time", &super::format_timestamp(ms, now_ms))],
        ),
        None => tr("Never expires").to_owned(),
    });
    if i.temporary {
        parts.push(tr("Temporary membership").to_owned());
    }
    parts.join(" · ")
}

pub(super) fn invites_page<'a>(app: &'a App, f: &'a EditForm) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let mut list = column![].spacing(8);
    match &f.invites {
        Fetch::Idle => {}
        Fetch::Loading => list = list.push(note(app, tr("Loading…"))),
        Fetch::Ready(invites) if invites.is_empty() => {
            list = list.push(note(app, tr("This channel has no invites.")));
        }
        Fetch::Ready(invites) => {
            let now = crate::mock::now_ms();
            for i in invites {
                let msg = |u: InviteUi| (!f.busy).then(|| cu(ChannelUi::Invite(u)));
                list = list.push(
                    row![
                        column![
                            text(invite_url(&i.code.0))
                                .size(t.metrics.font_s)
                                .color(p.text_normal),
                            note(app, invite_details(i, now)),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        row_button(app, Icon::Copy, msg(InviteUi::Copy(i.code.clone()))),
                        row_button(app, Icon::Trash, msg(InviteUi::AskRevoke(i.code.clone()))),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
        }
    }
    let can_create = app.chat.channel_permissions(f.channel) & CREATE_INSTANT_INVITE != 0;
    column![
        container(scrollable(
            container(list)
                .width(Length::Fill)
                .padding(Padding::default().right(12))
        ))
        .max_height(TAB_HEIGHT),
        error_line(app, &f.error),
        row![
            note(app, tr("New invites last 7 days with no use limit.")),
            Space::new().width(Length::Fill),
            primary(
                app,
                tr("Create Invite"),
                (can_create && !f.busy).then_some(Ui::Channel(ChannelUi::Invite(InviteUi::Create))),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(12)
    .into()
}

fn hu(u: HookUi) -> Message {
    cu(ChannelUi::Hook(u))
}

/// One webhook, or one followed channel.
fn hook_row<'a>(app: &'a App, f: &'a EditForm, h: &'a Webhook) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let msg = |u: HookUi| (!f.busy).then(|| hu(u));
    if let Some((id, name)) = &f.renaming
        && *id == h.id
    {
        return row![
            text_input(tr("Webhook name"), name)
                .on_input(|s| hu(HookUi::Rename(s)))
                .on_submit(hu(HookUi::SaveName))
                .size(t.metrics.font_s)
                .font(INTER)
                .padding(8)
                .style(theme::input(p, p.bg_app)),
            row_button(app, Icon::Check, msg(HookUi::SaveName)),
            row_button(app, Icon::X, msg(HookUi::Edit(None))),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into();
    }
    let mut info = column![
        text(h.name.clone())
            .size(t.metrics.font_s)
            .color(p.text_normal)
    ]
    .spacing(2)
    .width(Length::Fill);
    if let Some(s) = &h.source {
        info = info.push(note(app, s.clone()));
    }
    let mut r = row![info].spacing(8).align_y(Alignment::Center);
    if h.token.is_some() {
        r = r.push(row_button(app, Icon::Link, msg(HookUi::CopyUrl(h.id))));
    }
    if !h.follower {
        r = r.push(row_button(app, Icon::Pencil, msg(HookUi::Edit(Some(h.id)))));
    }
    r.push(row_button(app, Icon::Trash, msg(HookUi::AskDelete(h.id))))
        .into()
}

pub(super) fn integrations_page<'a>(app: &'a App, f: &'a EditForm) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let mut list = column![].spacing(8);
    match &f.hooks {
        Fetch::Idle => {}
        Fetch::Loading => list = list.push(note(app, tr("Loading…"))),
        Fetch::Ready(hooks) => {
            for (follower, title, empty) in [
                (false, tr("Webhooks"), tr("This channel has no webhooks.")),
                (
                    true,
                    tr("Followed Channels"),
                    tr("This channel follows no other channel."),
                ),
            ] {
                list = list.push(label(app, title));
                let mut any = false;
                for h in hooks.iter().filter(|h| h.follower == follower) {
                    any = true;
                    list = list.push(hook_row(app, f, h));
                }
                if !any {
                    list = list.push(note(app, empty));
                }
            }
        }
    }
    let ready = matches!(f.hooks, Fetch::Ready(_));
    let can_create = ready && !f.busy && !f.new_hook.trim().is_empty();
    column![
        container(scrollable(
            container(list)
                .width(Length::Fill)
                .padding(Padding::default().right(12))
        ))
        .max_height(TAB_HEIGHT),
        error_line(app, &f.error),
        note(
            app,
            tr("Anyone with a webhook URL can post in this channel.")
        ),
        row![
            text_input(tr("Webhook name"), &f.new_hook)
                .on_input(|s| hu(HookUi::NewName(s)))
                .on_submit(hu(HookUi::Create))
                .size(t.metrics.font_s)
                .font(INTER)
                .padding(10)
                .style(theme::input(p, p.bg_app)),
            primary(
                app,
                tr("Create Webhook"),
                can_create.then_some(Ui::Channel(ChannelUi::Hook(HookUi::Create))),
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(12)
    .into()
}
