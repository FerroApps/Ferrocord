//! Views around the message box: the autocomplete list and its dialogs.

use iced::widget::{button, column, container, row, text, text_input};
use iced::{Alignment, Length, Padding};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER};
use super::{El, ui};
use crate::app::App;
use crate::app::compose::{ComposeUi, Dialog, FileDialog};
use crate::i18n::tr;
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
    Some(
        container(col)
            .width(220)
            .padding(8)
            .style(theme::popup(p))
            .into(),
    )
}
