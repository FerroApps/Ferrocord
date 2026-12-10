//! The cards of `app::link_cards`.

use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Background, Border, Length, Padding};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_SEMIBOLD};
use super::ui;
use super::{El, format_timestamp};
use crate::app::link_cards::{Link, Lookup, links};
use crate::app::{App, Ui, now_ms};
use crate::i18n::{tr, trf};
use crate::net::content::ThreadInfo;
use crate::net::extras::InvitePreview;
use crate::net::model::{ChannelId, GuildId, MessageId, Snowflake};

/// The cards under a message with this text.
pub fn cards<'a>(app: &'a App, content: &str) -> Vec<El<'a>> {
    links(content)
        .into_iter()
        .filter_map(|l| match l {
            Link::Invite(code) => invite(app, &code),
            Link::Channel { channel, message } => channel_card(app, channel, message),
            Link::Event { guild, event } => event_card(app, guild, event),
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

/// A link to a channel (or a message in one) we can see.
fn channel_card<'a>(
    app: &'a App,
    channel: ChannelId,
    message: Option<MessageId>,
) -> Option<El<'a>> {
    let p = app.theme.palette;
    let c = app.chat.channels.get(&channel)?;
    let name = c.name.clone()?;
    let guild = c
        .guild_id
        .and_then(|g| app.chat.guilds.iter().find(|x| x.id == g))
        .map(|g| g.name.clone());
    let mut about = column![emoji_text(
        format!("#{name}"),
        16.0,
        p.header_text,
        INTER_SEMIBOLD,
        true
    )]
    .spacing(2);
    if let Some(guild) = guild {
        about = about.push(emoji_text(guild, 12.0, p.text_secondary, INTER, false));
    }
    let open = match message {
        Some(message) => Ui::JumpTo { channel, message },
        None => Ui::SelectChannel(channel),
    };
    let body = row![about.width(Length::Fill), action(app, tr("Open"), open)]
        .spacing(12)
        .align_y(Alignment::Center);
    let heading = if message.is_some() {
        tr("LINKED MESSAGE")
    } else {
        tr("LINKED CHANNEL")
    };
    Some(frame(app, heading, body.into()))
}

fn event_card<'a>(app: &'a App, guild: GuildId, event: Snowflake) -> Option<El<'a>> {
    let p = app.theme.palette;
    let e = match app.cards.events.get(&event)? {
        Lookup::Ready(e) => e,
        Lookup::Loading | Lookup::Gone => return None,
    };
    let mut body = column![emoji_text(
        e.name.clone(),
        16.0,
        p.header_text,
        INTER_SEMIBOLD,
        true
    )]
    .spacing(4);
    if let Some(start) = e.start_ms {
        let when = format_timestamp(start, now_ms());
        body = body.push(
            text(trf(tr("Starts: {time}"), &[("time", &when)]))
                .size(13)
                .color(p.text_secondary),
        );
    }
    let place = e
        .channel_id
        .and_then(|c| app.chat.channels.get(&c))
        .and_then(|c| c.name.clone())
        .or_else(|| e.location.clone());
    if let Some(place) = place {
        body = body.push(emoji_text(place, 13.0, p.text_secondary, INTER, false));
    }
    if let Some(users) = e.users {
        body = body.push(
            text(trf(tr("Interested: {count}"), &[("count", &users)]))
                .size(12)
                .color(p.text_muted),
        );
    }
    let url = format!("https://discord.com/events/{guild}/{event}");
    body = body.push(action(app, tr("Open"), Ui::OpenUrl(url)));
    Some(frame(app, tr("SERVER EVENT"), body.into()))
}

/// The thread started from a message. Opens in the app when the thread is
/// known, else in the browser.
pub fn thread_card<'a>(app: &'a App, guild: Option<GuildId>, thread: &'a ThreadInfo) -> El<'a> {
    let p = app.theme.palette;
    let about = column![
        emoji_text(
            thread.name.clone(),
            15.0,
            p.header_text,
            INTER_SEMIBOLD,
            true
        ),
        text(trf(
            tr("Messages: {count}"),
            &[("count", &thread.message_count)]
        ))
        .size(12)
        .color(p.text_secondary),
    ]
    .spacing(2)
    .width(Length::Fill);
    let mut line = row![icon(Icon::MessageSquareText, 20.0, p.text_muted), about]
        .spacing(12)
        .align_y(Alignment::Center);
    if app.chat.channels.contains_key(&thread.id) {
        // Known thread: it opens in the app.
        line = line.push(action(
            app,
            tr("Open"),
            Ui::Thread(crate::app::threads::ThreadUi::Open(thread.id)),
        ));
    } else if let Some(guild) = guild {
        let url = format!("https://discord.com/channels/{guild}/{}", thread.id);
        line = line.push(action(app, tr("Open"), Ui::OpenUrl(url)));
    }
    frame(app, tr("THREAD"), line.into())
}
