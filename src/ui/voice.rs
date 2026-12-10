//! Voice views: users under voice channels, the "Voice Connected" panel,
//! the DM call area, the incoming call overlay, the per-user volume menu,
//! call service messages and the voice settings section.

use crate::i18n::{tr, trf};
use iced::widget::{button, column, container, mouse_area, opaque, row, slider, text};
use iced::{Alignment, Color, Length, Padding, Point, Size};

use super::icons::{Icon, icon};
use super::theme::{self, INTER_MEDIUM, INTER_SEMIBOLD};
use super::{El, avatar, initials_circle, ui};
use crate::app::people::PeopleUi;
use crate::app::voice::{Phase, VoiceUi};
use crate::app::{App, Ui, input};
use crate::net::model::*;

const USER_MENU_W: f32 = 220.0;
const USER_MENU_H: f32 = 132.0;
const DETAILS_W: f32 = 280.0;
const DETAILS_H: f32 = 170.0;
/// Height one server-moderation row adds to the user menu.
const MOD_ROW_H: f32 = 40.0;

fn vui(v: VoiceUi) -> crate::app::Message {
    ui(Ui::Voice(v))
}

/// Avatar with the green speaking ring of the official client.
pub fn speaking_avatar<'a>(app: &'a App, user: &User, size: f32, speaking: bool) -> El<'a> {
    let p = app.theme.palette;
    let ring = if speaking {
        p.success
    } else {
        Color::TRANSPARENT
    };
    container(avatar(app, user, size))
        .padding(2)
        .style(move |_| container::Style {
            border: iced::Border {
                color: ring,
                width: 2.0,
                radius: ((size + 4.0) / 2.0).into(),
            },
            ..Default::default()
        })
        .into()
}

fn member_user(app: &App, v: &VoiceState) -> User {
    app.chat
        .users
        .get(&v.user_id)
        .cloned()
        .or_else(|| v.user.clone())
        .unwrap_or(User {
            id: v.user_id,
            username: v.user_id.to_string(),
            global_name: None,
            ..Default::default()
        })
}

/// Mute / deafen glyphs after a name (server state red, self state grey).
fn state_icons<'a>(app: &App, v: &VoiceState) -> El<'a> {
    let p = app.theme.palette;
    let mut r = row![].spacing(4).align_y(Alignment::Center);
    if v.mute || v.self_mute {
        r = r.push(icon(
            Icon::MicOff,
            14.0,
            if v.mute { p.danger } else { p.text_muted },
        ));
    }
    if v.deaf || v.self_deaf {
        r = r.push(icon(
            Icon::HeadphoneOff,
            14.0,
            if v.deaf { p.danger } else { p.text_muted },
        ));
    }
    if app.voice.user_volume(v.user_id).1 {
        r = r.push(icon(Icon::VolumeX, 14.0, p.danger));
    }
    r.into()
}

/// The line under a voice channel with its text status; in the channel we
/// are in, clicking it edits the status.
pub fn channel_status<'a>(app: &'a App, channel: ChannelId) -> Option<El<'a>> {
    let p = app.theme.palette;
    let status = app.voice.statuses.get(&channel);
    let editable = app.can_set_voice_status(channel);
    let indent = Padding::ZERO.left(36).right(8).bottom(2);
    if let Some((c, draft)) = &app.voice.status_draft
        && *c == channel
        && editable
    {
        let input = iced::widget::text_input(tr("Set a channel status"), draft)
            .on_input(|s| vui(VoiceUi::StatusInput(s)))
            .on_submit(vui(VoiceUi::SubmitStatus))
            .size(12)
            .padding(4)
            .style(theme::input(p, p.bg_app));
        return Some(container(input).padding(indent).into());
    }
    if status.is_none() && !editable {
        return None;
    }
    let shown = status.map_or_else(|| tr("Set a channel status"), String::as_str);
    let line = text(super::ellipsize(shown, 170.0, 12.0, false))
        .size(12)
        .color(p.text_muted)
        .wrapping(text::Wrapping::None);
    let mut b = button(line)
        .padding(Padding::from([2, 4]))
        .width(Length::Fill)
        .style(theme::list_row(p, false));
    if editable {
        b = b.on_press(vui(VoiceUi::EditStatus(channel)));
    }
    Some(container(b).padding(indent).into())
}

/// Users connected to a voice channel, listed under it in the sidebar.
pub fn channel_members<'a>(app: &'a App, channel: ChannelId) -> Option<El<'a>> {
    let p = app.theme.palette;
    let members = app.voice.channel_members(channel);
    if members.is_empty() {
        return None;
    }
    let guild = app.chat.channels.get(&channel).and_then(|c| c.guild_id);
    let mut col = column![].spacing(2);
    for v in members {
        let u = member_user(app, v);
        let speaking = app.voice.is_speaking(u.id);
        let name = app.chat.display_name(guild, &u).to_owned();
        let row_el = row![
            speaking_avatar(app, &u, 20.0, speaking),
            text(super::ellipsize(&name, 120.0, 14.0, false))
                .size(14)
                .font(INTER_MEDIUM)
                .color(if speaking {
                    p.header_text
                } else {
                    p.channel_icon
                })
                .wrapping(text::Wrapping::None)
                .width(Length::Fill),
            state_icons(app, v),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let b = button(row_el)
            .padding(Padding::from([3, 8]))
            .width(Length::Fill)
            .style(theme::list_row(p, false));
        col = col.push(mouse_area(b).on_right_press(vui(VoiceUi::UserMenu(u.id))));
    }
    Some(
        container(col)
            .padding(Padding::ZERO.left(36).right(8).bottom(4))
            .into(),
    )
}

fn location(app: &App) -> Option<(String, String)> {
    let c = app.voice.conn.as_ref()?;
    let ch = app.chat.channels.get(&c.channel)?;
    let name = match ch.kind {
        ChannelKind::Dm | ChannelKind::GroupDm => ch.label(|u| app.chat.user_name(u)),
        _ => ch.name.clone().unwrap_or_default(),
    };
    let place = match c.guild.and_then(|g| app.chat.guild(g)) {
        Some(g) => format!("{name} / {}", g.name),
        None => name,
    };
    Some((place, String::new()))
}

/// Connection quality from the voice gateway round trip.
pub fn quality(ping: Option<u32>) -> (&'static str, Quality) {
    match ping {
        None => (tr("Connecting"), Quality::Pending),
        Some(ms) if ms < 150 => (tr("Voice Connected"), Quality::Good),
        Some(ms) if ms < 400 => (tr("Voice Connected"), Quality::Fair),
        Some(_) => (tr("Voice Connected"), Quality::Poor),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Pending,
    Good,
    Fair,
    Poor,
}

/// The "Voice Connected" panel above the user panel.
pub fn connected_panel(app: &App) -> Option<El<'_>> {
    let c = app.voice.conn.as_ref()?;
    let t = &app.theme;
    let p = t.palette;
    let (place, _) = location(app)?;
    let (label, q) = match c.phase {
        Phase::Requesting | Phase::Connecting => ("RTC Connecting", Quality::Pending),
        Phase::Reconnecting => (tr("Reconnecting"), Quality::Pending),
        Phase::Connected => quality(c.ping),
    };
    let color = match q {
        Quality::Good => p.success,
        Quality::Fair | Quality::Pending => p.status_idle,
        Quality::Poor => p.danger,
    };
    let mut status = row![
        icon(Icon::Signal, 16.0, color),
        text(label).size(14).font(INTER_SEMIBOLD).color(color),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if let Some(ms) = c.ping.filter(|_| c.phase == Phase::Connected) {
        status = status.push(text(format!("{ms} ms")).size(12).color(p.text_muted));
    }
    let mut sub = row![].spacing(4).align_y(Alignment::Center);
    if c.e2ee {
        sub = sub.push(icon(Icon::ShieldCheck, 12.0, p.success));
    }
    sub = sub.push(
        text(super::ellipsize(&place, 150.0, 12.0, false))
            .size(12)
            .color(p.text_secondary)
            .wrapping(text::Wrapping::None),
    );
    let leave = button(container(icon(Icon::PhoneOff, 20.0, p.text_secondary)).center(32))
        .width(32)
        .height(32)
        .padding(0)
        .on_press(vui(VoiceUi::Leave))
        .style(theme::icon_button(p));
    let tip = iced::widget::tooltip(
        leave,
        container(text(tr("Disconnect")).size(13).color(p.header_text))
            .padding(Padding::from([6, 10]))
            .style(theme::rounded_bg(p.bg_elevated, 5.0)),
        iced::widget::tooltip::Position::Top,
    )
    .gap(6);
    let info = button(column![status, sub].spacing(2))
        .padding(0)
        .width(Length::Fill)
        .on_press(vui(VoiceUi::ToggleDetails))
        .style(button::text);
    Some(
        container(row![info, tip].align_y(Alignment::Center))
            .padding(Padding::from([8, 8]).left(12))
            .width(Length::Fill)
            .style(theme::bg(p.user_panel))
            .into(),
    )
}

fn round_button<'a>(app: &App, i: Icon, bg: Color, on: crate::app::Message, size: f32) -> El<'a> {
    let p = app.theme.palette;
    button(container(icon(i, size * 0.42, p.header_text)).center(size))
        .width(size)
        .height(size)
        .padding(0)
        .on_press(on)
        .style(move |_, status| {
            let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(iced::Background::Color(if hover {
                    Color { a: 0.85, ..bg }
                } else {
                    bg
                })),
                border: iced::Border {
                    radius: (size / 2.0).into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
        .into()
}

/// The call area shown at the top of a DM while a call is going on.
pub fn dm_call_area<'a>(app: &'a App, c: &'a Channel) -> Option<El<'a>> {
    let joined = app.voice.connected_channel() == Some(c.id);
    if !joined && !app.voice.active_call(c.id) {
        return None;
    }
    let p = app.theme.palette;
    let members = app.voice.channel_members(c.id);
    let mut faces = row![].spacing(16).align_y(Alignment::Center);
    for v in &members {
        let u = member_user(app, v);
        let speaking = app.voice.is_speaking(u.id);
        let mut face = column![speaking_avatar(app, &u, 80.0, speaking)]
            .spacing(6)
            .align_x(Alignment::Center);
        let state = state_icons(app, v);
        face = face.push(state);
        faces = faces.push(mouse_area(face).on_right_press(vui(VoiceUi::UserMenu(u.id))));
    }
    // People being rung show greyed out.
    if let Some(call) = app.voice.calls.get(&c.id) {
        for uid in &call.ringing {
            if members.iter().any(|m| m.user_id == *uid) {
                continue;
            }
            if let Some(u) = app.chat.users.get(uid) {
                faces = faces.push(
                    container(avatar(app, u, 80.0))
                        .padding(2)
                        .style(theme::rounded_bg(Color { a: 0.4, ..p.bg_app }, 42.0)),
                );
            }
        }
    }
    let controls: El<'a> = if joined {
        row![
            round_button(
                app,
                if app.voice.self_mute || app.voice.self_deaf {
                    Icon::MicOff
                } else {
                    Icon::Mic
                },
                p.bg_elevated,
                vui(VoiceUi::ToggleMute),
                48.0
            ),
            round_button(
                app,
                if app.voice.self_deaf {
                    Icon::HeadphoneOff
                } else {
                    Icon::Headphones
                },
                p.bg_elevated,
                vui(VoiceUi::ToggleDeafen),
                48.0
            ),
            round_button(app, Icon::PhoneOff, p.danger, vui(VoiceUi::Leave), 48.0),
        ]
        .spacing(16)
        .into()
    } else {
        button(
            row![
                icon(Icon::Phone, 16.0, p.header_text),
                text(tr("Join Call"))
                    .size(14)
                    .font(INTER_MEDIUM)
                    .color(p.header_text)
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([8, 16]))
        .on_press(vui(VoiceUi::StartCall(c.id)))
        .style(move |_, _| button::Style {
            background: Some(iced::Background::Color(p.success)),
            border: iced::Border {
                radius: 4.0.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
    };
    Some(
        container(
            column![faces, controls]
                .spacing(24)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([32, 16]))
        .center_x(Length::Fill)
        .style(theme::bg(p.bg_app))
        .into(),
    )
}

/// Full-window overlay for an incoming call (Join / Decline).
pub fn incoming_overlay(app: &App) -> Option<El<'_>> {
    let ch = app.voice.incoming?;
    let c = app.chat.channels.get(&ch)?;
    let p = app.theme.palette;
    let name = c.label(|u| app.chat.user_name(u));
    let pic: El<'_> = match c.recipients.first().and_then(|u| app.chat.users.get(u)) {
        Some(u) if c.kind == ChannelKind::Dm => avatar(app, u, 80.0),
        _ => initials_circle(&p, &name, theme::default_avatar_color(c.id.0), 80.0),
    };
    let card = container(
        column![
            pic,
            text(super::ellipsize(&name, 200.0, 18.0, true))
                .size(18)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
            text(tr("Incoming Call…")).size(14).color(p.text_secondary),
            row![
                round_button(
                    app,
                    Icon::PhoneOff,
                    p.danger,
                    vui(VoiceUi::DeclineCall(ch)),
                    56.0
                ),
                round_button(
                    app,
                    Icon::Phone,
                    p.success,
                    vui(VoiceUi::AcceptCall(ch)),
                    56.0
                ),
            ]
            .spacing(32),
        ]
        .spacing(12)
        .align_x(Alignment::Center),
    )
    .width(232)
    .padding(Padding::from([24, 16]))
    .style(theme::rounded_bg(p.bg_app, 8.0));
    Some(
        container(opaque(card))
            .center(Length::Fill)
            .style(theme::bg(Color {
                a: 0.6,
                ..Color::BLACK
            }))
            .into(),
    )
}

/// Right-click menu on a user in voice: volume slider and local mute.
pub fn user_menu(app: &App) -> Option<El<'_>> {
    let m = app.voice.user_menu?;
    let p = app.theme.palette;
    let me = app.chat.me_id();
    let (vol, muted) = app.voice.user_volume(m.user);
    let guild = app.voice.conn.as_ref().and_then(|c| c.guild);
    let name = app
        .chat
        .name_in(guild, m.user)
        .unwrap_or(tr("Unknown"))
        .to_owned();
    let mut menu_h = USER_MENU_H;
    let card: El<'_> = if me == Some(m.user) {
        container(
            text(tr("Your own volume is set in Voice settings."))
                .size(13)
                .color(p.text_secondary),
        )
        .width(USER_MENU_W)
        .padding(12)
        .style(theme::popup(p))
        .into()
    } else {
        let user = m.user;
        let mut col = column![
            text(super::ellipsize(&name, USER_MENU_W - 24.0, 14.0, true))
                .size(14)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
            row![
                text(tr("User Volume"))
                    .size(12)
                    .color(p.text_muted)
                    .width(Length::Fill),
                text(format!("{vol:.0}%")).size(12).color(p.text_muted),
            ],
            slider(0.0..=200.0, vol, move |v| vui(VoiceUi::UserVolume(user, v))).step(1.0_f32),
            button(
                row![
                    text(tr("Mute"))
                        .size(14)
                        .color(p.text_normal)
                        .width(Length::Fill),
                    icon(
                        if muted { Icon::Check } else { Icon::VolumeX },
                        16.0,
                        if muted { p.accent } else { p.text_muted }
                    ),
                ]
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([6, 8]))
            .width(Length::Fill)
            .on_press(vui(VoiceUi::ToggleUserMute(user)))
            .style(theme::menu_item(p, false)),
        ]
        .spacing(8);
        for change in app.voice_changes_for(user) {
            menu_h += MOD_ROW_H;
            let color = if change.danger() {
                p.danger
            } else {
                p.text_normal
            };
            col = col.push(
                button(text(change.label()).size(14).color(color))
                    .padding(Padding::from([6, 8]))
                    .width(Length::Fill)
                    .on_press(ui(Ui::People(PeopleUi::VoiceMod { user, change })))
                    .style(theme::menu_item(p, change.danger())),
            );
        }
        container(col)
            .width(USER_MENU_W)
            .padding(12)
            .style(theme::popup(p))
            .into()
    };
    let at = input::clamp_popup(m.at, Size::new(USER_MENU_W, menu_h), input::window_size());
    Some(super::popups::popup_layer(
        app,
        card,
        Point::new(at.x, at.y),
        Ui::Voice(VoiceUi::CloseUserMenu),
    ))
}

/// The privacy code in groups of five digits, like the official client.
fn grouped_code(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    chars
        .chunks(5)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Connection details: ping, packet loss and the verification code.
pub fn details_popup(app: &App) -> Option<El<'_>> {
    let at = app.voice.details?;
    let c = app.voice.conn.as_ref()?;
    let p = app.theme.palette;
    let line = |label: &'static str, value: String| {
        row![
            text(label).size(13).color(p.text_muted).width(Length::Fill),
            text(value).size(13).color(p.text_normal),
        ]
        .spacing(8)
    };
    let ms = |v: Option<u64>| v.map_or_else(|| "–".to_owned(), |v| format!("{v} ms"));
    let mut col = column![
        text(tr("Connection details"))
            .size(14)
            .font(INTER_SEMIBOLD)
            .color(p.header_text),
        line(tr("Last ping"), ms(c.ping.map(u64::from))),
        line(tr("Average ping"), ms(c.average_ping())),
        line(
            tr("Incoming packet loss"),
            format!("{:.1}%", c.stats.loss_percent()),
        ),
    ]
    .spacing(8);
    match &c.stats.privacy_code {
        Some(code) if c.e2ee => {
            col = col
                .push(text(tr("Voice privacy code")).size(13).color(p.text_muted))
                .push(text(grouped_code(code)).size(13).color(p.header_text));
        }
        _ => {
            col = col.push(
                text(tr("This call has no verification code yet."))
                    .size(13)
                    .color(p.text_muted),
            );
        }
    }
    let card: El<'_> = container(col)
        .width(DETAILS_W)
        .padding(12)
        .style(theme::popup(p))
        .into();
    let at = input::clamp_popup(at, Size::new(DETAILS_W, DETAILS_H), input::window_size());
    Some(super::popups::popup_layer(
        app,
        card,
        at,
        Ui::Voice(VoiceUi::ToggleDetails),
    ))
}

/// Call service message ("X started a call that lasted 5 minutes").
pub fn call_message<'a>(app: &'a App, m: &'a Message, now: u64) -> El<'a> {
    let p = app.theme.palette;
    let call = m.call.clone().unwrap_or_default();
    let me = app.chat.me_id();
    let who = if Some(m.author.id) == me {
        tr("You").to_owned()
    } else {
        app.chat.author_name(m.guild_id, m).to_owned()
    };
    let missed = me.is_some_and(|me| me != m.author.id && !call.participants.contains(&me));
    let line = match call.ended_ms {
        None => format!("{who} started a call."),
        Some(end) if missed => {
            let _ = end;
            trf(tr("You missed a call from {who}."), &[("who", &who)])
        }
        Some(end) => {
            let mins = end.saturating_sub(m.timestamp_ms()) / 60_000;
            let dur = match mins {
                0 => "a few seconds".to_owned(),
                1 => "a minute".to_owned(),
                n if n < 60 => format!("{n} minutes"),
                n => format!("{} hours", n / 60),
            };
            format!("{who} started a call that lasted {dur}.")
        }
    };
    let color = if missed && call.ended_ms.is_some() {
        p.danger
    } else {
        p.success
    };
    let mut r = row![
        container(icon(Icon::Phone, 16.0, color))
            .width(56)
            .align_x(Alignment::Center),
        text(line).size(15).color(p.text_secondary),
        text(super::format_timestamp(m.timestamp_ms(), now))
            .size(12)
            .color(p.text_muted),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if call.ended_ms.is_none()
        && app.voice.connected_channel() != Some(m.channel_id)
        && app.voice.active_call(m.channel_id)
    {
        r = r.push(
            button(text(tr("Join Call")).size(13).color(p.accent_text))
                .padding(Padding::from([4, 10]))
                .on_press(vui(VoiceUi::StartCall(m.channel_id)))
                .style(theme::primary_button(p)),
        );
    }
    container(r)
        .padding(Padding::from([8, 0]).left(16))
        .width(Length::Fill)
        .into()
}

/// Mic and headphone buttons for the user panel: (icon, tooltip, message,
/// active-red).
pub fn panel_buttons(app: &App) -> [(Icon, &'static str, Ui, bool); 2] {
    let v = &app.voice;
    let muted = v.self_mute || v.self_deaf;
    [
        (
            if muted { Icon::MicOff } else { Icon::Mic },
            if muted { tr("Unmute") } else { tr("Mute") },
            Ui::Voice(VoiceUi::ToggleMute),
            muted,
        ),
        (
            if v.self_deaf {
                Icon::HeadphoneOff
            } else {
                Icon::Headphones
            },
            if v.self_deaf {
                tr("Undeafen")
            } else {
                tr("Deafen")
            },
            Ui::Voice(VoiceUi::ToggleDeafen),
            v.self_deaf,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_code_is_grouped() {
        assert_eq!(grouped_code("1234567890123"), "12345 67890 123");
    }

    #[test]
    fn quality_thresholds() {
        assert_eq!(quality(None).1, Quality::Pending);
        assert_eq!(quality(Some(40)).1, Quality::Good);
        assert_eq!(quality(Some(200)).1, Quality::Fair);
        assert_eq!(quality(Some(900)).1, Quality::Poor);
    }
}
