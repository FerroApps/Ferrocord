//! The Authorized Apps and Devices settings pages.

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Length, Padding};

use super::settings::{note, page_col, title};
use super::theme::{self, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::access::{AccessUi, Confirm};
use crate::app::{App, Message, Ui};
use crate::i18n::{tr, trf};

fn access(u: AccessUi) -> Message {
    ui(Ui::Access(u))
}

/// A card with a title, grey lines under it and an optional button.
fn card<'a>(
    app: &'a App,
    name: String,
    lines: Vec<String>,
    action: Option<(&'static str, Confirm)>,
) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let mut info = column![
        text(name)
            .size(t.metrics.font_m)
            .font(INTER_SEMIBOLD)
            .color(p.header_text)
    ]
    .spacing(4);
    for line in lines.into_iter().filter(|l| !l.is_empty()) {
        info = info.push(text(line).size(t.metrics.font_s).color(p.text_muted));
    }
    let mut r = row![info.width(Length::Fill)]
        .spacing(16)
        .align_y(Alignment::Center);
    if let Some((label, confirm)) = action {
        r = r.push(
            button(text(label).size(t.metrics.font_s).color(p.danger))
                .padding(Padding::from([6, 12]))
                .on_press(access(AccessUi::Ask(confirm)))
                .style(theme::secondary_button(p)),
        );
    }
    container(r)
        .padding(16)
        .width(Length::Fill)
        .style(theme::settings_card(p))
        .into()
}

/// The question before anything is removed.
fn confirmation(app: &App) -> Option<El<'_>> {
    let t = &app.theme;
    let p = t.palette;
    let question = match app.access.confirm.as_ref()? {
        Confirm::Revoke { name, .. } => trf(
            tr("Remove {name}'s access to your account?"),
            &[("name", name)],
        ),
        Confirm::LogOut { id_hashes } if id_hashes.len() == 1 => {
            tr("Log this device out of your account?").to_owned()
        }
        Confirm::LogOut { id_hashes } => trf(
            tr("Log {n} devices out of your account?"),
            &[("n", &id_hashes.len())],
        ),
    };
    Some(
        container(
            row![
                text(question)
                    .size(t.metrics.font_m)
                    .color(p.text_normal)
                    .width(Length::Fill),
                button(
                    text(tr("Cancel"))
                        .size(t.metrics.font_s)
                        .color(p.text_normal)
                )
                .padding(Padding::from([8, 12]))
                .on_press(access(AccessUi::Cancel))
                .style(theme::link_button(p)),
                button(
                    text(tr("Confirm"))
                        .size(t.metrics.font_s)
                        .color(p.accent_text)
                )
                .padding(Padding::from([8, 16]))
                .on_press(access(AccessUi::Confirm))
                .style(theme::primary_button(p)),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([10, 16]))
        .style(theme::rounded_bg(p.bg_elevated, t.metrics.radius_large))
        .into(),
    )
}

/// Title, the pending question and the loading or error line.
fn head<'a, T>(
    app: &'a App,
    name: &'a str,
    list: &'a Option<Result<Vec<T>, String>>,
) -> iced::widget::Column<'a, Message> {
    let mut col = page_col().push(title(app, name));
    if let Some(c) = confirmation(app) {
        col = col.push(c);
    }
    match list {
        None => col.push(note(app, tr("Loading…"))),
        Some(Err(e)) => col.push(note(app, e.clone())),
        Some(Ok(_)) => col,
    }
}

pub(super) fn apps(app: &App) -> El<'_> {
    let list = &app.access.apps;
    let mut col = head(app, tr("Authorized Apps"), list);
    if let Some(Ok(apps)) = list {
        if apps.is_empty() {
            col = col.push(note(app, tr("No app has access to your account.")));
        }
        for a in apps {
            let scopes = a.scopes.join(", ");
            let permissions = trf(tr("Permissions: {list}"), &[("list", &scopes)]);
            col = col.push(card(
                app,
                a.name.clone(),
                vec![a.description.clone(), permissions],
                Some((
                    tr("Deauthorize"),
                    Confirm::Revoke {
                        id: a.id,
                        name: a.name.clone(),
                    },
                )),
            ));
        }
    }
    col.into()
}

pub(super) fn devices(app: &App) -> El<'_> {
    let state = &app.access;
    let mut col = head(app, tr("Devices"), &state.sessions);
    let Some(Ok(sessions)) = &state.sessions else {
        return col.into();
    };
    if state.current_session.is_empty() {
        col = col.push(note(
            app,
            tr("Ferrocord cannot tell which entry is this device: logging it out would close this app's session."),
        ));
    }
    for s in sessions {
        let current = s.id_hash == state.current_session;
        let name = match (s.os.is_empty(), s.platform.is_empty()) {
            (false, false) => format!("{} · {}", s.os, s.platform),
            (false, true) => s.os.clone(),
            (true, false) => s.platform.clone(),
            (true, true) => tr("Unknown device").to_owned(),
        };
        let used = s
            .last_used_ms
            .map(|ms| {
                let when = super::format_timestamp(ms, crate::app::now_ms());
                trf(tr("Last used: {when}"), &[("when", &when)])
            })
            .unwrap_or_default();
        let this = if current {
            tr("This device").to_owned()
        } else {
            String::new()
        };
        let action = (!current).then(|| {
            (
                tr("Log Out"),
                Confirm::LogOut {
                    id_hashes: vec![s.id_hash.clone()],
                },
            )
        });
        col = col.push(card(
            app,
            name,
            vec![this, s.location.clone(), used],
            action,
        ));
    }
    let others = state.other_sessions();
    if others.len() > 1 {
        let t = &app.theme;
        let p = t.palette;
        col = col.push(
            row![
                Space::new().width(Length::Fill),
                button(
                    text(tr("Log out all other devices"))
                        .size(t.metrics.font_s)
                        .color(p.danger)
                )
                .padding(Padding::from([8, 16]))
                .on_press(access(AccessUi::Ask(Confirm::LogOut { id_hashes: others })))
                .style(theme::secondary_button(p)),
            ]
            .align_y(Alignment::Center),
        );
    }
    col.into()
}
