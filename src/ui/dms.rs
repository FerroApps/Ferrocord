//! Dialogs of the DM list: create a group DM, add people to one (with its
//! invite link), rename it and leave it (state in `app::dms`).

use iced::widget::{Space, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Length, Padding};

use super::icons::{Icon, icon};
use super::servers::{card, error_line, heading, label, modal, primary, secondary};
use super::theme::{self, INTER, INTER_MEDIUM};
use super::{El, ui};
use crate::app::dms::{
    DmDialog, DmDialogKind, DmUi, NAME_MAX, can_confirm, candidates, input_id, room_left,
};
use crate::app::{App, Ui};
use crate::i18n::{tr, trf};

fn msg(m: DmUi) -> Ui {
    Ui::Dms(m)
}

pub fn dialog(app: &App) -> Option<El<'_>> {
    let d = app.dms.dialog.as_ref()?;
    let body = match d.kind {
        DmDialogKind::Leave(c) => leave(app, d, c),
        DmDialogKind::Rename(_) => rename(app, d),
        DmDialogKind::NewGroup | DmDialogKind::AddPeople(_) => picker(app, d),
    };
    Some(modal(body, msg(DmUi::Cancel)))
}

fn group_name(app: &App, c: crate::net::model::ChannelId) -> String {
    app.chat.channels.get(&c).map_or_else(
        || tr("this group").to_owned(),
        |ch| ch.label(|u| app.chat.user_name(u)),
    )
}

fn leave<'a>(app: &'a App, d: &'a DmDialog, c: crate::net::model::ChannelId) -> El<'a> {
    let p = app.theme.palette;
    let name = group_name(app, c);
    let go = (!d.busy).then_some(msg(DmUi::Confirm));
    let ok = {
        let b = button(
            text(tr("Leave Group"))
                .size(app.theme.metrics.font_s)
                .font(INTER_MEDIUM)
                .color(p.accent_text),
        )
        .padding(iced::Padding::from([10, 20]))
        .style(theme::danger_button(p));
        match go {
            Some(m) => b.on_press(ui(m)),
            None => b,
        }
    };
    card(
        app,
        column![
            heading(app, &trf(tr("Leave '{name}'"), &[("name", &name)]), ""),
            text(tr(
                "Are you sure you want to leave this group? You will not be able to rejoin unless someone invites you again."
            ))
            .size(app.theme.metrics.font_m)
            .color(p.text_normal),
            error_line(app, &d.error),
            row![
                Space::new().width(Length::Fill),
                secondary(app, tr("Cancel"), msg(DmUi::Cancel)),
                ok,
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ],
        440.0,
    )
}

fn rename<'a>(app: &'a App, d: &'a DmDialog) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let field = text_input(tr("Group name"), &d.text)
        .id(input_id())
        .size(t.metrics.font_m)
        .font(INTER)
        .padding(10)
        .on_input(|s| ui(msg(DmUi::Input(s))))
        .on_submit(ui(msg(DmUi::Confirm)))
        .style(theme::input(p, p.bg_app));
    let go = can_confirm(&app.chat, d).then_some(msg(DmUi::Confirm));
    let DmDialogKind::Rename(c) = d.kind else {
        return Space::new().into();
    };
    card(
        app,
        column![
            heading(app, tr("Rename Group"), ""),
            label(app, tr("Leave it empty to show the members' names.")),
            container(field).width(Length::Fill),
            text(format!("{}/{NAME_MAX}", d.text.chars().count()))
                .size(t.metrics.font_s)
                .color(p.text_muted),
            error_line(app, &d.error),
            row![
                secondary(app, tr("Change Icon"), msg(DmUi::PickIcon(c))),
                Space::new().width(Length::Fill),
                secondary(app, tr("Cancel"), msg(DmUi::Cancel)),
                primary(app, if d.busy { tr("Saving…") } else { tr("Save") }, go),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        ],
        440.0,
    )
}

fn picker<'a>(app: &'a App, d: &'a DmDialog) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let adding = matches!(d.kind, DmDialogKind::AddPeople(_));
    let title = if adding {
        tr("Add Friends to Group")
    } else {
        tr("Create Group DM")
    };
    let room = room_left(&app.chat, d);
    let sub = trf(
        tr("You can add {n} more friends."),
        &[("n", &room.saturating_sub(d.picked.len()))],
    );
    let search = text_input(tr("Search for friends"), &d.query)
        .id(input_id())
        .size(t.metrics.font_m)
        .font(INTER)
        .padding(10)
        .on_input(|s| ui(msg(DmUi::Query(s))))
        .style(theme::input(p, p.bg_app));
    let people = candidates(&app.chat, d);
    let mut list = column![].spacing(2);
    if people.is_empty() {
        list = list.push(
            text(tr("No friends to pick here."))
                .size(t.metrics.font_m)
                .color(p.text_muted),
        );
    }
    for (user, name) in people {
        let picked = d.picked.contains(&user);
        let mark: El<'a> = if picked {
            icon(Icon::Check, 18.0, p.accent)
        } else {
            Space::new().width(18).height(18).into()
        };
        list = list.push(
            button(
                row![
                    text(name)
                        .size(t.metrics.font_m)
                        .font(INTER_MEDIUM)
                        .color(p.header_text)
                        .width(Length::Fill)
                        .wrapping(text::Wrapping::None),
                    mark,
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([8, 10]))
            .on_press(ui(msg(DmUi::TogglePick(user))))
            .style(theme::list_row(p, picked)),
        );
    }
    let ok_label = if adding {
        tr("Add to Group")
    } else {
        tr("Create Group DM")
    };
    let go = can_confirm(&app.chat, d).then_some(msg(DmUi::Confirm));
    let mut col = column![
        heading(app, title, &sub),
        search,
        scrollable(list).height(Length::Fixed(240.0)),
        error_line(app, &d.error),
    ];
    if let DmDialogKind::AddPeople(c) = d.kind {
        col = col.push(match &d.invite {
            Some(link) => row![
                text(link.clone())
                    .size(t.metrics.font_s)
                    .color(p.link)
                    .width(Length::Fill),
                secondary(app, tr("Copy"), Ui::CopyToClipboard(link.clone())),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            None => row![secondary(
                app,
                tr("Create Invite Link"),
                msg(DmUi::CreateInvite(c))
            )],
        });
    }
    col = col.push(
        row![
            Space::new().width(Length::Fill),
            secondary(app, tr("Cancel"), msg(DmUi::Cancel)),
            primary(app, ok_label, go),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    );
    card(app, col, 440.0)
}
