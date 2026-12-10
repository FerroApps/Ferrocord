//! The pages of Server Settings beyond Overview and Roles, and their
//! confirmations.

use iced::widget::{Space, column, row, text, text_input};
use iced::{Alignment, Length};

use super::channel_settings::danger;
use super::servers::{card, error_line, secondary};
use super::settings::{note, title};
use super::theme::{self, INTER, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::channel_settings::Fetch;
use crate::app::guild_settings::{BanUi, Confirm, ServerUi};
use crate::app::{App, Message, Ui};
use crate::i18n::{tr, trf};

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

/// The question asked before a destructive change.
pub(super) fn confirm<'a>(app: &'a App, what: &'a Confirm) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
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
