//! The cards of `app::link_cards`.

use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Background, Border, Length, Padding};

use super::El;
use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_SEMIBOLD};
use super::ui;
use crate::app::link_cards::{Link, Lookup, links};
use crate::app::{App, Ui};
use crate::i18n::{tr, trf};
use crate::net::extras::InvitePreview;

/// The cards under a message with this text.
pub fn cards<'a>(app: &'a App, content: &str) -> Vec<El<'a>> {
    links(content)
        .into_iter()
        .filter_map(|l| match l {
            Link::Invite(code) => invite(app, &code),
        })
        .collect()
}

fn frame<'a>(app: &'a App, heading: &'static str, body: El<'a>) -> El<'a> {
    let p = app.theme.palette;
    container(
        column![
            text(heading)
                .size(11)
                .font(INTER_SEMIBOLD)
                .color(p.text_muted),
            body
        ]
        .spacing(8),
    )
    .width(432)
    .padding(16)
    .style(move |_| container::Style {
        background: Some(Background::Color(p.embed_bg)),
        border: Border {
            radius: 8.0.into(),
            width: 1.0,
            color: p.border,
        },
        ..Default::default()
    })
    .into()
}

fn action<'a>(app: &'a App, label: &'static str, msg: Ui) -> El<'a> {
    let p = app.theme.palette;
    button(text(label).size(14).color(p.accent_text))
        .padding(Padding::from([8, 16]))
        .on_press(ui(msg))
        .style(theme::primary_button(p))
        .into()
}

fn invite<'a>(app: &'a App, code: &str) -> Option<El<'a>> {
    let p = app.theme.palette;
    let preview: &'a InvitePreview = match app.cards.invites.get(code)? {
        Lookup::Loading => return None,
        Lookup::Gone => {
            let body = text(tr("This invite is invalid or has expired."))
                .size(14)
                .color(p.danger);
            return Some(frame(app, tr("SERVER INVITE"), body.into()));
        }
        Lookup::Ready(preview) => preview,
    };
    let face: El<'a> = match preview
        .icon_url(&app.cfg.cdn_url)
        .and_then(|u| app.image(&u))
    {
        Some(h) => iced::widget::image(h.clone())
            .width(48)
            .height(48)
            .border_radius(12.0)
            .into(),
        None => container(icon(Icon::Users, 24.0, p.text_muted))
            .center(48)
            .style(theme::rounded_bg(p.bg_panel, 12.0))
            .into(),
    };
    let mut about = column![emoji_text(
        preview.name.clone(),
        16.0,
        p.header_text,
        INTER_SEMIBOLD,
        true
    )]
    .spacing(2);
    if let (Some(online), Some(members)) = (preview.online, preview.members) {
        about = about.push(emoji_text(
            trf(
                tr("Online: {online} • Members: {members}"),
                &[("online", &online), ("members", &members)],
            ),
            12.0,
            p.text_secondary,
            INTER,
            false,
        ));
    }
    let joined = app.chat.guilds.iter().any(|g| g.id == preview.guild_id);
    let button = if joined {
        action(app, tr("Go to server"), Ui::SelectGuild(preview.guild_id))
    } else {
        // Opens the join dialog; nothing is joined without its button.
        action(app, tr("Join"), Ui::JoinFromCard(code.to_owned()))
    };
    let body = row![face, about.width(Length::Fill), button]
        .spacing(12)
        .align_y(Alignment::Center);
    Some(frame(app, tr("SERVER INVITE"), body.into()))
}
