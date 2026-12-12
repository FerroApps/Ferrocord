//! The inline sound player: voice messages (waveform) and audio files
//! (seek bar). Playback itself is the video player's, without a picture.

use iced::widget::{Space, button, column, container, mouse_area, row, slider, text};
use iced::{Alignment, Background, Border, Length, mouse};

use super::icons::{Icon, icon};
use super::theme::{self, INTER_MEDIUM};
use super::{El, human_size, ui};
use crate::app::video::{Phase, Playback};
use crate::app::{App, Ui};
use crate::i18n::tr;
use crate::media::clip::{Clip, Sound};
use crate::media::video::format_clock;
use crate::net::model::Attachment;

/// Height of the tallest waveform bar.
const WAVE_HEIGHT: f32 = 28.0;

pub fn inline<'a>(app: &'a App, a: &'a Attachment, clip: &Clip) -> El<'a> {
    let p = app.theme.palette;
    let active = app.playback_of(&clip.id);
    let sound = clip.sound.clone().unwrap_or_default();
    let voice = !sound.waveform.is_empty();
    let failed = active.and_then(|pb| match &pb.phase {
        Phase::Failed { .. } => Some(tr("This audio could not be played.")),
        _ => None,
    });
    let busy =
        active.is_some_and(|pb| matches!(pb.phase, Phase::Downloading { .. } | Phase::Starting));
    let glyph = match active {
        Some(pb) if pb.is_playing() => Icon::Pause,
        Some(pb) if pb.is_ended() => Icon::RotateCcw,
        _ => Icon::Play,
    };
    let on_press = match active {
        Some(pb) if pb.is_active() => Some(ui(Ui::VideoToggle)),
        _ if busy => None,
        _ => Some(ui(Ui::PlayVideo(Box::new(clip.clone())))),
    };
    let play = button(container(icon(glyph, 18.0, p.accent_text)).center(36))
        .padding(0)
        .on_press_maybe(on_press)
        .style(theme::primary_button(p));

    let duration = active
        .map(|pb| pb.duration_ms)
        .filter(|d| *d > 0)
        .or(sound.duration_ms)
        .unwrap_or(0);
    let position = active.map_or(0, Playback::progress_ms);
    let clock = match (active, duration) {
        _ if busy => tr("Loading…").to_owned(),
        (Some(_), 0) => format_clock(position),
        (Some(_), d) => format!("{} / {}", format_clock(position), format_clock(d)),
        (None, 0) => human_size(a.size),
        (None, d) => format_clock(d),
    };

    let track: El<'a> = if voice {
        waveform(
            app,
            &sound,
            active.is_some_and(Playback::is_active),
            position,
            duration,
        )
    } else {
        let max = duration.max(1) as f32;
        let enabled = active.is_some_and(Playback::is_active) && duration > 0;
        let bar = slider(0.0..=max, (position as f32).min(max), move |v| {
            if enabled {
                ui(Ui::VideoSeekDrag(v.max(0.0) as u64))
            } else {
                ui(Ui::VideoSeekDrag(0))
            }
        })
        .on_release(ui(Ui::VideoSeekRelease))
        .width(220);
        column![
            button(
                text(a.filename.clone())
                    .size(14)
                    .font(INTER_MEDIUM)
                    .color(p.link)
            )
            .padding(0)
            .on_press(ui(Ui::OpenUrl(a.url.clone())))
            .style(theme::link_button(p)),
            bar,
        ]
        .spacing(4)
        .into()
    };

    let mut line = row![play, track, text(clock).size(12).color(p.text_secondary),]
        .spacing(10)
        .align_y(Alignment::Center);
    if !voice {
        line = line.push(
            button(icon(Icon::Download, 20.0, p.text_secondary))
                .padding(0)
                .on_press(ui(Ui::OpenUrl(a.url.clone())))
                .style(theme::link_button(p)),
        );
    }
    let mut col = column![line].spacing(6);
    if let Some(why) = failed {
        col = col.push(
            row![
                text(why).size(12).color(p.danger),
                button(text(tr("Open externally")).size(12).color(p.link))
                    .padding(0)
                    .on_press(ui(Ui::OpenUrl(a.url.clone())))
                    .style(theme::link_button(p)),
            ]
            .spacing(8),
        );
    }
    container(col)
        .padding(10)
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

/// The bars of a voice message; the played part is coloured and a click on
/// a bar jumps there.
fn waveform<'a>(app: &'a App, sound: &Sound, active: bool, position: u64, duration: u64) -> El<'a> {
    let p = app.theme.palette;
    let n = sound.waveform.len().max(1) as u64;
    let bars = sound.waveform.iter().enumerate().map(|(i, level)| {
        let at = duration * i as u64 / n;
        let played = active && position > at;
        let height = (f32::from(*level) / 255.0 * WAVE_HEIGHT).clamp(3.0, WAVE_HEIGHT);
        let bar = container(Space::new())
            .width(3)
            .height(height)
            .style(theme::rounded_bg(
                if played { p.accent } else { p.text_muted },
                1.5,
            ));
        let cell = container(bar)
            .height(Length::Fixed(WAVE_HEIGHT))
            .align_y(Alignment::Center);
        if active && duration > 0 {
            mouse_area(cell)
                .on_press(ui(Ui::VideoSeek(at)))
                .interaction(mouse::Interaction::Pointer)
                .into()
        } else {
            El::from(cell)
        }
    });
    row(bars).spacing(2).align_y(Alignment::Center).into()
}
