//! The dialogs of the user menu: remove a friend, block, the private note
//! and the friend / server nicknames (state in `app::people`).

use iced::widget::{Space, button, column, container, row, text, text_input};
use iced::{Alignment, Length, Padding};

use super::servers::{card, error_line, heading, label, modal, primary, secondary};
use super::theme::{self, INTER, INTER_MEDIUM};
use super::{El, ui};
use crate::app::people::{PeopleDialog, PeopleKind, PeopleUi, input_id};
use crate::app::{App, Ui};
use crate::i18n::{tr, trf};

fn danger<'a>(app: &App, s: &str, msg: Option<Ui>) -> El<'a> {
    let p = app.theme.palette;
    let b = button(
        text(s.to_owned())
            .size(app.theme.metrics.font_s)
            .font(INTER_MEDIUM)
            .color(p.accent_text),
    )
    .padding(Padding::from([10, 20]))
    .style(theme::danger_button(p));
    match msg {
        Some(m) => b.on_press(ui(m)),
        None => b,
    }
    .into()
}

fn who(app: &App, kind: &PeopleKind) -> String {
    let guild = match kind {
        PeopleKind::Nick { guild, .. } => Some(*guild),
        _ => None,
    };
    app.chat
        .name_in(guild, kind.user())
        .map_or_else(|| tr("this user").to_owned(), str::to_owned)
}

pub fn dialog(app: &App) -> Option<El<'_>> {
    let d = app.people.dialog.as_ref()?;
    let body = match &d.kind {
        PeopleKind::Block(_) => confirm(
            app,
            d,
            &trf(tr("Block {name}"), &[("name", &who(app, &d.kind))]),
            tr(
                "Blocked users cannot message you or see your status, and you will not see their messages in shared servers.",
            ),
            tr("Block"),
        ),
        PeopleKind::RemoveFriend(_) => confirm(
            app,
            d,
            &trf(tr("Remove '{name}'"), &[("name", &who(app, &d.kind))]),
            &trf(
                tr("Are you sure you want to permanently remove {name} from your friends?"),
                &[("name", &who(app, &d.kind))],
            ),
            tr("Remove Friend"),
        ),
        PeopleKind::Note(_) => input_card(
            app,
            d,
            tr("Note"),
            tr("Only you can see this note."),
            tr("Click to add a note"),
        ),
        PeopleKind::FriendNick(_) => input_card(
            app,
            d,
            tr("Edit Friend Nickname"),
            tr("Only you see this nickname."),
            tr("Nickname"),
        ),
        PeopleKind::Nick { .. } => input_card(
            app,
            d,
            tr("Change Nickname"),
            tr("Leave it empty to use the account name."),
            tr("Server nickname"),
        ),
    };
    Some(modal(body, Ui::People(PeopleUi::Close)))
}

fn buttons<'a>(app: &App, d: &PeopleDialog, ok: &str, risky: bool) -> El<'a> {
    let go = (!d.busy && !d.loading).then_some(Ui::People(PeopleUi::Confirm));
    row![
        Space::new().width(Length::Fill),
        secondary(app, tr("Cancel"), Ui::People(PeopleUi::Close)),
        if risky {
            danger(app, ok, go)
        } else {
            primary(app, ok, go)
        },
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn confirm<'a>(app: &'a App, d: &'a PeopleDialog, title: &str, body: &str, ok: &str) -> El<'a> {
    let p = app.theme.palette;
    card(
        app,
        column![
            heading(app, title, ""),
            text(body.to_owned())
                .size(app.theme.metrics.font_m)
                .color(p.text_normal),
            error_line(app, &d.error),
            buttons(app, d, ok, true),
        ],
        440.0,
    )
}

fn input_card<'a>(
    app: &'a App,
    d: &'a PeopleDialog,
    title: &str,
    hint: &str,
    placeholder: &str,
) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let mut field = text_input(placeholder, &d.text)
        .id(input_id())
        .size(t.metrics.font_m)
        .font(INTER)
        .padding(10)
        .style(theme::input(p, p.bg_app));
    if !d.loading {
        field = field
            .on_input(|s| ui(Ui::People(PeopleUi::Input(s))))
            .on_submit(ui(Ui::People(PeopleUi::Confirm)));
    }
    let name = who(app, &d.kind);
    card(
        app,
        column![
            heading(app, title, &name),
            label(app, hint),
            container(field).width(Length::Fill),
            error_line(app, &d.error),
            buttons(
                app,
                d,
                &if d.busy { tr("Saving…") } else { tr("Save") },
                false
            ),
        ],
        440.0,
    )
}
