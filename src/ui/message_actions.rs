//! Dialogs of the message actions ("Forward", "Create Thread") and the
//! extra tools the hover toolbar shows while Shift is held.

use iced::widget::{
    Space, button, column, container, mouse_area, opaque, row, scrollable, text, text_input,
};
use iced::{Alignment, Length, Padding};

use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_MEDIUM, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::message_actions::{Forward, MsgUi, ThreadDraft, forward_targets, is_regular};
use crate::app::{App, Ui};
use crate::i18n::tr;
use crate::net::model::{self, ChannelId};

/// The actions the hover toolbar adds while Shift is held, so they take one
/// click. "Delete" then skips the confirmation (`App::delete_clicked`).
pub fn shift_tools(app: &App, c: ChannelId, m: &model::Message) -> Vec<(Icon, Ui)> {
    if !is_regular(m) {
        return vec![];
    }
    let mut tools: Vec<(Icon, Ui)> = vec![
        (Icon::Link, Ui::CopyLink(m.id)),
        (Icon::Mail, MsgUi::MarkUnread(m.id).into()),
    ];
    if !m.content.is_empty() {
        tools.push((Icon::Copy, Ui::CopyText(m.id)));
    }
    if app.chat.can_pin(c) {
        tools.push((Icon::Pin, MsgUi::Pin(m.id).into()));
    }
    if Some(m.author.id) == app.chat.me_id() {
        tools.push((Icon::Trash, Ui::DeleteClicked(m.id)));
    }
    tools
}

/// A centred card over a dimmed backdrop; a click outside sends `close`.
pub(super) fn modal<'a>(app: &'a App, title: &'a str, body: El<'a>, close: Ui) -> El<'a> {
    let p = app.theme.palette;
    let header = row![
        text(title)
            .size(18)
            .font(INTER_SEMIBOLD)
            .color(p.header_text)
            .width(Length::Fill),
        button(icon(Icon::X, 18.0, p.text_secondary))
            .padding(4)
            .on_press(ui(close.clone()))
            .style(theme::icon_button(p)),
    ]
    .align_y(Alignment::Center);
    let card = container(column![header, body].spacing(12))
        .width(440)
        .padding(16)
        .style(theme::popup(p));
    opaque(
        mouse_area(
            container(opaque(card))
                .center(Length::Fill)
                .style(theme::bg(theme::SCRIM)),
        )
        .on_press(ui(close)),
    )
}

fn forward<'a>(app: &'a App, f: &'a Forward) -> El<'a> {
    let p = app.theme.palette;
    let search = text_input(tr("Search"), &f.query)
        .id(crate::app::message_actions::forward_search_id())
        .on_input(|s| ui(MsgUi::ForwardQuery(s).into()))
        .size(14)
        .font(INTER)
        .padding(10)
        .style(theme::input(p, p.bg_app));
    let mut list = column![].spacing(2);
    for hit in forward_targets(&app.chat, &f.query) {
        let sent = f.sent.contains(&hit.channel);
        let mut name = row![
            text(hit.label)
                .size(14)
                .font(INTER_MEDIUM)
                .color(p.header_text)
                .wrapping(text::Wrapping::None)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if let Some(d) = hit.detail {
            name = name.push(
                text(d)
                    .size(12)
                    .color(p.text_muted)
                    .wrapping(text::Wrapping::None),
            );
        }
        let send = button(
            text(if sent { tr("Sent") } else { tr("Send") })
                .size(13)
                .color(p.text_normal),
        )
        .padding(Padding::from([4, 12]))
        .on_press_maybe((!sent).then(|| ui(MsgUi::ForwardTo(hit.channel).into())))
        .style(theme::icon_button(p));
        list = list.push(
            row![container(name).width(Length::Fill).clip(true), send]
                .spacing(8)
                .align_y(Alignment::Center)
                .padding(Padding::from([2, 4])),
        );
    }
    let note = text_input(tr("Add an optional message"), &f.note)
        .on_input(|s| ui(MsgUi::ForwardNote(s).into()))
        .size(14)
        .font(INTER)
        .padding(10)
        .style(theme::input(p, p.bg_app));
    let body = column![
        search,
        scrollable(list)
            .style(theme::thin_scrollbar(p, false))
            .height(240),
        note,
        row![
            Space::new().width(Length::Fill),
            button(text(tr("Done")).size(14).color(p.text_normal))
                .padding(Padding::from([8, 16]))
                .on_press(ui(MsgUi::CloseDialog.into()))
                .style(theme::icon_button(p)),
        ],
    ]
    .spacing(10);
    modal(
        app,
        tr("Forward To"),
        body.into(),
        MsgUi::CloseDialog.into(),
    )
}

fn thread<'a>(app: &'a App, t: &'a ThreadDraft) -> El<'a> {
    let p = app.theme.palette;
    let create = (!t.name.trim().is_empty()).then(|| ui(MsgUi::CreateThread.into()));
    let name = text_input(tr("Thread name"), &t.name)
        .id(crate::app::message_actions::thread_name_id())
        .on_input(|s| ui(MsgUi::ThreadName(s).into()))
        .on_submit(ui(MsgUi::CreateThread.into()))
        .size(14)
        .font(INTER)
        .padding(10)
        .style(theme::input(p, p.bg_app));
    let body = column![
        name,
        row![
            Space::new().width(Length::Fill),
            button(text(tr("Cancel")).size(14).color(p.text_normal))
                .padding(Padding::from([8, 16]))
                .on_press(ui(MsgUi::CloseDialog.into()))
                .style(theme::icon_button(p)),
            button(text(tr("Create")).size(14).color(p.text_normal))
                .padding(Padding::from([8, 16]))
                .on_press_maybe(create)
                .style(theme::icon_button(p)),
        ]
        .spacing(8),
    ]
    .spacing(12);
    modal(
        app,
        tr("Create Thread"),
        body.into(),
        MsgUi::CloseDialog.into(),
    )
}

/// The open dialog, if any.
pub fn dialog(app: &App) -> Option<El<'_>> {
    if let Some(f) = app.msg.forward.as_ref() {
        return Some(forward(app, f));
    }
    app.msg.thread.as_ref().map(|t| thread(app, t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::message_actions::tests::dm;
    use crate::mock;

    #[test]
    fn shift_offers_delete_only_on_own_messages() {
        let (a, _) = dm();
        let me = a.chat.me_id();
        for m in &a.chat.messages[&mock::DM_ALICE].messages {
            let tools = shift_tools(&a, mock::DM_ALICE, m);
            let delete = tools.iter().any(|(i, _)| *i == Icon::Trash);
            assert_eq!(delete, is_regular(m) && Some(m.author.id) == me);
        }
    }
}
