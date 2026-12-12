//! A poll in a message: question, answers with their share of the votes.
//! A click on an answer of an open poll votes for it.

use iced::widget::{button, column, container, progress_bar, row, text};
use iced::{Alignment, Background, Border, Length, Padding};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::compose::ComposeUi;
use crate::app::{App, emoji_url};
use crate::i18n::{tr, trf};
use crate::net::content::{Poll, PollAnswer};
use crate::net::model::MessageId;

pub fn view<'a>(app: &'a App, message: MessageId, poll: &'a Poll, now_ms: u64) -> El<'a> {
    let p = app.theme.palette;
    let mut col = column![emoji_text(
        poll.question.clone(),
        16.0,
        p.header_text,
        INTER_SEMIBOLD,
        true,
    )]
    .spacing(8);
    let open = !poll.closed(now_ms);
    for a in &poll.answers {
        let line = answer(app, poll, a);
        col = col.push(if open {
            button(line)
                .width(Length::Fill)
                .padding(Padding::from([0, 4]))
                .on_press(ui(ComposeUi::Vote(message, a.id).into()))
                .style(theme::icon_button(p))
                .into()
        } else {
            line
        });
    }
    let votes = trf(tr("Votes: {count}"), &[("count", &poll.total())]);
    let state = if poll.closed(now_ms) {
        tr("Poll closed")
    } else if poll.multiselect {
        tr("Multiple answers allowed")
    } else {
        tr("One answer")
    };
    col = col.push(
        text(format!("{votes} \u{2022} {state}"))
            .size(12)
            .color(p.text_muted),
    );
    container(col)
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

fn answer<'a>(app: &'a App, poll: &'a Poll, a: &'a PollAnswer) -> El<'a> {
    let p = app.theme.palette;
    let mut line = row![].spacing(6).align_y(Alignment::Center);
    if let Some(e) = &a.emoji {
        let face: El<'a> = match e.id {
            Some(id) => match app.image(&emoji_url(&app.cfg.cdn_url, id)) {
                Some(h) => iced::widget::image(h.clone()).width(18).height(18).into(),
                None => text(format!(":{}:", e.name))
                    .size(14)
                    .color(p.text_muted)
                    .into(),
            },
            None => emoji_text(e.name.clone(), 16.0, p.text_normal, INTER, false),
        };
        line = line.push(face);
    }
    line = line.push(
        container(emoji_text(a.text.clone(), 14.0, p.text_normal, INTER, true)).width(Length::Fill),
    );
    if a.me {
        line = line.push(icon(Icon::Check, 16.0, p.accent));
    }
    let percent = poll.percent(a);
    line = line.push(
        text(trf(
            tr("{percent}% ({count})"),
            &[("percent", &percent), ("count", &a.count)],
        ))
        .size(12)
        .color(p.text_secondary),
    );
    let accent = if a.me { p.accent } else { p.text_muted };
    let bar = progress_bar(0.0..=100.0, percent as f32)
        .girth(4)
        .style(move |_| progress_bar::Style {
            background: Background::Color(p.border),
            bar: Background::Color(accent),
            border: Border {
                radius: 2.0.into(),
                ..Default::default()
            },
        });
    column![line, bar]
        .spacing(4)
        .padding(Padding::from([2, 0]))
        .into()
}
