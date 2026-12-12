//! The cards of `app::link_cards`.

use chrono::{DateTime, Local};
use iced::widget::{Space, button, column, container, row, stack, text};
use iced::{Alignment, Background, Border, Color, ContentFit, Length, Padding};

use super::emoji_font::emoji_text;

use super::theme::{self, INTER, INTER_BOLD, INTER_SEMIBOLD};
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

/// Width of the invite card (the official client's).
const INVITE_W: f32 = 300.0;
const BANNER_H: f32 = 70.0;
const INVITE_ICON: f32 = 56.0;
/// Ring of the card colour around the icon, where it overlaps the banner.
const ICON_RING: f32 = 4.0;

fn dot<'a>(color: Color) -> El<'a> {
    container(Space::new())
        .width(8)
        .height(8)
        .style(theme::rounded_bg(color, 4.0))
        .into()
}

/// The invite card: banner, the server's icon (or its letters) straddling
/// it, name, online / member counts, creation date and a full-width button.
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
    let top = iced::border::Radius::default().top(7.0);
    let banner: El<'a> = match preview
        .banner_url(&app.cfg.cdn_url)
        .and_then(|u| app.image(&u))
    {
        Some(h) => iced::widget::image(h.clone())
            .width(Length::Fill)
            .height(BANNER_H)
            .content_fit(ContentFit::Cover)
            .border_radius(top)
            .into(),
        None => container(Space::new())
            .width(Length::Fill)
            .height(BANNER_H)
            .style(move |_| container::Style {
                background: Some(Background::Color(p.bg_panel)),
                border: Border {
                    radius: top,
                    ..Default::default()
                },
                ..Default::default()
            })
            .into(),
    };
    let face: El<'a> = match preview
        .icon_url(&app.cfg.cdn_url)
        .and_then(|u| app.image(&u))
    {
        Some(h) => iced::widget::image(h.clone())
            .width(INVITE_ICON)
            .height(INVITE_ICON)
            .border_radius(14.0)
            .into(),
        None => container(
            text(preview.acronym())
                .size(18)
                .font(INTER_BOLD)
                .color(p.header_text),
        )
        .center(INVITE_ICON)
        .style(theme::rounded_bg(p.bg_app, 14.0))
        .into(),
    };
    let icon_pad = Padding {
        top: BANNER_H - INVITE_ICON / 2.0 - ICON_RING,
        left: 12.0,
        ..Padding::ZERO
    };
    let header = stack![
        banner,
        container(
            container(face)
                .padding(ICON_RING)
                .style(theme::rounded_bg(p.embed_bg, 18.0))
        )
        .padding(icon_pad)
    ]
    .width(Length::Fill);

    let mut about = column![emoji_text(
        preview.name.clone(),
        16.0,
        p.header_text,
        INTER_BOLD,
        true
    )]
    .spacing(4);
    let mut counts = row![].spacing(12).align_y(Alignment::Center);
    if let Some(online) = preview.online {
        counts = counts.push(
            row![
                dot(p.success),
                text(trf(tr("{online} online"), &[("online", &online)]))
                    .size(12)
                    .color(p.text_secondary)
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }
    if let Some(members) = preview.members {
        let template = if members == 1 {
            tr("{members} member")
        } else {
            tr("{members} members")
        };
        counts = counts.push(
            row![
                dot(p.status_offline),
                text(trf(template, &[("members", &members)]))
                    .size(12)
                    .color(p.text_secondary)
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }
    about = about.push(counts);
    if let Some(created) = DateTime::from_timestamp_millis(preview.created_ms() as i64) {
        let when = super::date_month_year(&created.with_timezone(&Local));
        about = about.push(
            text(trf(tr("Est. {date}"), &[("date", &when)]))
                .size(12)
                .color(p.text_secondary),
        );
    }
    let joined = app.chat.guilds.iter().any(|g| g.id == preview.guild_id);
    let (label, msg) = if joined {
        (tr("Go to server"), Ui::SelectGuild(preview.guild_id))
    } else {
        // Opens the join dialog; nothing is joined without its button.
        (tr("Join"), Ui::JoinFromCard(code.to_owned()))
    };
    let button = button(
        text(label)
            .size(14)
            .font(INTER_SEMIBOLD)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([8, 16]))
    .on_press(ui(msg))
    .style(theme::success_button(p));
    let body = column![about, button]
        .spacing(12)
        .padding(Padding::from([0, 16]).bottom(16));
    Some(
        container(column![header, body].spacing(4))
            .width(INVITE_W)
            .style(move |_| container::Style {
                background: Some(Background::Color(p.embed_bg)),
                border: Border {
                    radius: 8.0.into(),
                    width: 1.0,
                    color: p.border,
                },
                ..Default::default()
            })
            .into(),
    )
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

/// Height of the thread preview, so the L line of the message can end at the
/// middle of it.
pub const THREAD_PREVIEW_H: f32 = 52.0;
/// The most the last message of a thread takes in the preview.
const THREAD_SNIPPET_W: f32 = 300.0;

/// The thread started from a message, as Discord shows it: the thread's name
/// and "N messages ›", then who wrote last, what, and when. Pressing it opens
/// the thread in the app when it is known, else in the browser.
pub fn thread_preview<'a>(app: &'a App, guild: Option<GuildId>, thread: &'a ThreadInfo) -> El<'a> {
    let p = app.theme.palette;
    let channel = app.chat.channels.get(&thread.id);
    // The last message when the thread's messages are loaded; otherwise the
    // thread's starter, and the time of its last message.
    let last = app
        .chat
        .messages
        .get(&thread.id)
        .and_then(|w| w.messages.iter().rev().find(|m| !m.pending && !m.failed));
    let author = last.map(|m| m.author.clone()).or_else(|| {
        let owner = channel?.thread.as_ref()?.owner_id?;
        app.chat.users.get(&owner).cloned()
    });
    let when = last
        .map(|m| m.timestamp_ms())
        .or_else(|| Some(channel?.last_message_id?.timestamp_ms()));
    let count = if thread.message_count == 1 {
        tr("1 message").to_owned()
    } else {
        trf(tr("{count} messages"), &[("count", &thread.message_count)])
    };
    let head = row![
        emoji_text(thread.name.clone(), 13.0, p.header_text, INTER_BOLD, false),
        text(format!("{count} \u{203A}"))
            .size(13)
            .font(INTER_SEMIBOLD)
            .color(p.link),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut tail = row![].spacing(6).align_y(Alignment::Center);
    if let Some(a) = &author {
        let name = app.chat.display_name(guild, a);
        tail = tail.push(super::avatar(app, a, 16.0));
        let mut said =
            row![emoji_text(name, 13.0, p.header_text, INTER_SEMIBOLD, false),].spacing(4);
        if let Some(m) = last {
            let snippet = m.content.replace('\n', " ");
            let snippet = if snippet.is_empty() && !m.attachments.is_empty() {
                tr("Click to see attachment").to_owned()
            } else {
                snippet
            };
            said = said.push(emoji_text(snippet, 13.0, p.text_secondary, INTER, false));
        }
        tail = tail.push(container(said).max_width(THREAD_SNIPPET_W).clip(true));
    }
    if let Some(ms) = when {
        let ago = super::relative(ms as i64 - now_ms() as i64);
        tail = tail.push(text(ago).size(12).color(p.text_muted));
    }
    let open = if app.chat.channels.contains_key(&thread.id) {
        // Known thread: it opens in the app.
        Some(Ui::Thread(crate::app::threads::ThreadUi::Open(thread.id)))
    } else {
        guild.map(|g| Ui::OpenUrl(format!("https://discord.com/channels/{g}/{}", thread.id)))
    };
    button(column![head, tail].spacing(4).align_x(Alignment::Start))
        .padding(Padding::from([6, 10]))
        .height(THREAD_PREVIEW_H)
        .on_press_maybe(open.map(ui))
        .style(theme::thread_preview(p))
        .into()
}
