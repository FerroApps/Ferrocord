//! Views around the message box: the autocomplete list and its dialogs.

use iced::widget::{button, column, container, row, text, text_input};
use iced::{Alignment, Length, Padding};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::App;
use crate::app::compose::{
    ComposeUi, Dialog, FileDialog, Mark, POLL_HOURS, POLL_MAX_ANSWERS, PollDraft, message_limit,
    remaining,
};
use crate::i18n::{tr, trf};
use crate::net::model::ChannelId;

/// The autocomplete list shown on top of the message box.
pub fn suggestions<'a>(app: &'a App) -> Option<El<'a>> {
    let p = app.theme.palette;
    let state = &app.compose;
    if state.suggestions.is_empty() {
        return None;
    }
    let mut col = column![].spacing(2);
    for (i, s) in state.suggestions.iter().enumerate() {
        let active = i == state.selected;
        col = col.push(
            button(
                row![
                    container(emoji_text(
                        s.label.clone(),
                        14.0,
                        p.text_normal,
                        INTER,
                        false
                    ))
                    .width(Length::Fill),
                    text(s.detail.clone()).size(12).color(p.text_muted),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([4, 8]))
            .on_press(ui(ComposeUi::Pick(i).into()))
            .style(move |t, status| {
                let mut st = theme::icon_button(p)(t, status);
                if active {
                    st.background = Some(iced::Background::Color(p.bg_selected));
                }
                st
            }),
        );
    }
    Some(
        container(col)
            .width(Length::Fill)
            .padding(8)
            .style(theme::popup(p))
            .into(),
    )
}

/// The dialog opened from the message box, if any.
pub fn dialog<'a>(app: &'a App) -> Option<El<'a>> {
    let (title, body) = match app.compose.dialog.as_ref()? {
        Dialog::File(f) => (tr("Attachment options"), file(app, f)),
        Dialog::Thread { name, .. } => (tr("Create Thread"), thread(app, name)),
        Dialog::Poll(d) => (tr("Create Poll"), poll(app, d)),
    };
    Some(super::message_actions::modal(
        app,
        title,
        body,
        ComposeUi::CloseDialog.into(),
    ))
}

/// A one-line field of a dialog.
fn field<'a>(
    app: &'a App,
    placeholder: &str,
    value: &str,
    on: impl Fn(String) -> ComposeUi + 'a,
) -> El<'a> {
    let p = app.theme.palette;
    text_input(placeholder, value)
        .on_input(move |s| ui(on(s).into()))
        .size(14)
        .font(INTER)
        .padding(10)
        .style(theme::input(p, p.bg_app))
        .into()
}

/// A checkbox-like line of a dialog.
fn toggle<'a>(app: &'a App, label: &'a str, on: bool, press: ComposeUi) -> El<'a> {
    let p = app.theme.palette;
    let mark = if on { "\u{2611}" } else { "\u{2610}" };
    button(
        row![
            text(mark).size(16).color(p.text_normal),
            text(label).size(14).color(p.text_normal),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([4, 4]))
    .on_press(ui(press.into()))
    .style(theme::icon_button(p))
    .into()
}

/// The dialog's confirm button.
fn confirm<'a>(app: &'a App, label: &'a str, press: Option<ComposeUi>) -> El<'a> {
    let p = app.theme.palette;
    container(
        button(text(label).size(14))
            .padding(Padding::from([8, 16]))
            .on_press_maybe(press.map(|m| ui(m.into())))
            .style(theme::primary_button(p)),
    )
    .align_right(Length::Fill)
    .into()
}

fn file<'a>(app: &'a App, f: &'a FileDialog) -> El<'a> {
    column![
        field(app, tr("File name"), &f.name, ComposeUi::FileName),
        field(
            app,
            tr("Description (alt text)"),
            &f.description,
            ComposeUi::FileDescription
        ),
        toggle(
            app,
            tr("Mark as spoiler"),
            f.spoiler,
            ComposeUi::FileSpoiler
        ),
        confirm(app, tr("Save"), Some(ComposeUi::SaveFile)),
    ]
    .spacing(10)
    .into()
}

fn thread<'a>(app: &'a App, name: &'a str) -> El<'a> {
    let send = (!name.trim().is_empty()).then_some(ComposeUi::CreateThread);
    column![
        field(app, tr("Thread name"), name, ComposeUi::ThreadName),
        confirm(app, tr("Create Thread"), send),
    ]
    .spacing(10)
    .into()
}

/// The "+" menu, shown on top of the message box.
pub fn plus_menu<'a>(app: &'a App, c: ChannelId) -> Option<El<'a>> {
    let p = app.theme.palette;
    if !app.compose.plus {
        return None;
    }
    let item = |i: Icon, label: &'a str, press: ComposeUi| -> El<'a> {
        button(
            row![icon(i, 18.0, p.text_secondary), text(label).size(14)]
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([6, 8]))
        .on_press(ui(press.into()))
        .style(theme::menu_item(p, false))
        .into()
    };
    let mut col = column![item(
        Icon::Upload,
        tr("Upload a File"),
        ComposeUi::UploadFiles
    )]
    .spacing(2);
    if app.can_create_thread(c) {
        col = col.push(item(
            Icon::MessageSquareText,
            tr("Create Thread"),
            ComposeUi::OpenThread,
        ));
    }
    if app.can_create_poll(c) {
        col = col.push(item(Icon::Check, tr("Create Poll"), ComposeUi::OpenPoll));
    }
    Some(
        container(col)
            .width(220)
            .padding(8)
            .style(theme::popup(p))
            .into(),
    )
}

fn poll<'a>(app: &'a App, d: &'a PollDraft) -> El<'a> {
    let p = app.theme.palette;
    let mut col = column![field(
        app,
        tr("Question"),
        &d.question,
        ComposeUi::PollQuestion
    )]
    .spacing(10);
    for (i, a) in d.answers.iter().enumerate() {
        let input = field(app, tr("Answer"), a, move |s| ComposeUi::PollAnswer(i, s));
        let mut line = row![input].spacing(6).align_y(Alignment::Center);
        if d.answers.len() > 2 {
            line = line.push(
                button(icon(Icon::Trash, 16.0, p.text_secondary))
                    .padding(4)
                    .on_press(ui(ComposeUi::PollRemoveAnswer(i).into()))
                    .style(theme::icon_button(p)),
            );
        }
        col = col.push(line);
    }
    if d.answers.len() < POLL_MAX_ANSWERS {
        col = col.push(
            button(text(tr("Add another answer")).size(14))
                .padding(Padding::from([6, 10]))
                .on_press(ui(ComposeUi::PollAddAnswer.into()))
                .style(theme::secondary_button(p)),
        );
    }
    let mut hours = row![
        text(tr("Duration (hours)"))
            .size(14)
            .color(p.text_secondary)
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    for h in POLL_HOURS {
        hours = hours.push(
            button(text(h.to_string()).size(13))
                .padding(Padding::from([4, 8]))
                .on_press(ui(ComposeUi::PollHours(h).into()))
                .style(theme::tab_button(p, d.hours == h)),
        );
    }
    let send = d.request().map(|_| ComposeUi::CreatePoll);
    col.push(hours)
        .push(toggle(
            app,
            tr("Allow multiple answers"),
            d.multiple,
            ComposeUi::PollMultiple,
        ))
        .push(confirm(app, tr("Post"), send))
        .into()
}

/// The formatting buttons, shown while text of the message box is
/// selected.
pub fn format_bar<'a>(app: &'a App) -> Option<El<'a>> {
    let p = app.theme.palette;
    app.composer
        .content()
        .selection()
        .filter(|s| !s.is_empty())?;
    let mut bar = row![].spacing(2);
    for mark in Mark::ALL {
        let label = match mark {
            Mark::Bold => "B",
            Mark::Italic => "I",
            Mark::Underline => "U",
            Mark::Strike => "S",
            Mark::Code => "</>",
            Mark::Spoiler => "||",
        };
        bar = bar.push(
            button(text(label).size(14).font(INTER_SEMIBOLD))
                .padding(Padding::from([4, 10]))
                .on_press(ui(ComposeUi::Format(mark).into()))
                .style(theme::icon_button(p)),
        );
    }
    Some(container(bar).padding(4).style(theme::popup(p)).into())
}

/// The characters left near the limit and, past it, "send as a file".
pub fn counter<'a>(app: &'a App) -> Option<El<'a>> {
    let p = app.theme.palette;
    let limit = message_limit(app.chat.premium_type);
    let left = remaining(app.composer.text().trim().chars().count(), limit)?;
    let color = if left < 0 { p.danger } else { p.text_muted };
    let mut line = row![].spacing(8).align_y(Alignment::Center);
    if left < 0 {
        line = line.push(
            button(text(tr("Send as a .txt file")).size(12))
                .padding(Padding::from([2, 8]))
                .on_press(ui(ComposeUi::SendAsFile.into()))
                .style(theme::secondary_button(p)),
        );
    }
    line = line.push(text(left.to_string()).size(12).color(color));
    Some(container(line).align_right(Length::Fill).into())
}

/// "Slow mode" above the message box, with the seconds left.
pub fn slowmode<'a>(app: &'a App, c: ChannelId) -> Option<El<'a>> {
    let p = app.theme.palette;
    let seconds = app.slowmode(c);
    if seconds == 0 {
        return None;
    }
    let label = match app.slowmode_wait(c) {
        0 => tr("Slow mode is on.").to_owned(),
        wait => trf(
            tr("Slow mode: wait {seconds} s before writing again."),
            &[("seconds", &wait)],
        ),
    };
    Some(
        container(text(label).size(12).color(p.text_muted))
            .align_right(Length::Fill)
            .into(),
    )
}
