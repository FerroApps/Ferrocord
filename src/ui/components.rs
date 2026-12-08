//! Bot message components. Link buttons open their page; the rest is drawn
//! disabled, because sending interactions is not implemented.

use iced::widget::{Space, button, column, container, row, text, tooltip};
use iced::{Alignment, Background, Border, ContentFit, Length, Padding};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_MEDIUM};
use super::{El, fit_size, markdown, ui};
use crate::app::{App, Ui, emoji_url};
use crate::i18n::tr;
use crate::net::content::Component;
use crate::net::model::{EmbedMedia, Message, Snowflake};

/// Widest a component tree is drawn (the embed card width).
const WIDTH: f32 = 520.0;

/// Pictures the components of `m` show.
pub fn media_keys(m: &Message) -> Vec<String> {
    let mut out = Vec::new();
    for c in m.components() {
        c.walk(&mut |c| {
            if let Component::Media(items) = c {
                out.extend(items.iter().map(|i| i.download_url().to_owned()));
            }
        });
    }
    out
}

/// Custom emoji on the buttons of `m`.
pub fn emoji_ids(m: &Message) -> impl Iterator<Item = Snowflake> {
    let mut out = Vec::new();
    for c in m.components() {
        c.walk(&mut |c| {
            if let Component::Button { emoji: Some(e), .. } = c {
                out.extend(e.id);
            }
        });
    }
    out.into_iter()
}

pub fn view<'a>(app: &'a App, m: &'a Message) -> El<'a> {
    column(m.components().iter().map(|c| one(app, m, c)))
        .spacing(8)
        .max_width(WIDTH)
        .into()
}

fn stack_of<'a>(app: &'a App, m: &'a Message, list: &'a [Component]) -> El<'a> {
    column(list.iter().map(|c| one(app, m, c)))
        .spacing(8)
        .into()
}

fn one<'a>(app: &'a App, m: &'a Message, c: &'a Component) -> El<'a> {
    let p = app.theme.palette;
    match c {
        Component::Row(list) => row(list.iter().map(|c| one(app, m, c)))
            .spacing(8)
            .wrap()
            .vertical_spacing(8)
            .into(),
        Component::Button {
            style,
            label,
            emoji,
            url,
            disabled,
        } => {
            let color = match style {
                1 => p.accent,
                3 => p.success,
                4 => p.danger,
                _ => p.bg_panel,
            };
            let fg = match style {
                1 | 3 | 4 => p.accent_text,
                _ => p.text_normal,
            };
            let mut face = row![].spacing(6).align_y(Alignment::Center);
            if let Some(e) = emoji {
                match e.id {
                    Some(id) => {
                        if let Some(h) = app.image(&emoji_url(&app.cfg.cdn_url, id)) {
                            face = face.push(iced::widget::image(h.clone()).width(18).height(18));
                        }
                    }
                    None => {
                        face = face.push(emoji_text(e.name.clone(), 16.0, fg, INTER, false));
                    }
                }
            }
            if !label.is_empty() {
                face = face.push(emoji_text(label.clone(), 14.0, fg, INTER_MEDIUM, false));
            }
            if *style == 5 {
                face = face.push(icon(Icon::ExternalLink, 14.0, fg));
            }
            let link = url.as_ref().filter(|_| *style == 5 && !disabled);
            let b = button(face)
                .padding(Padding::from([6, 14]))
                .on_press_maybe(link.map(|u| ui(Ui::OpenUrl(u.clone()))))
                .style(move |_, _| button::Style {
                    background: Some(Background::Color(color)),
                    text_color: fg,
                    border: Border {
                        radius: 4.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            if link.is_some() || *disabled {
                b.into()
            } else {
                unsupported(app, b.into())
            }
        }
        Component::Select { placeholder } => {
            let label = if placeholder.is_empty() {
                tr("Make a selection").to_owned()
            } else {
                placeholder.clone()
            };
            let face = container(
                row![
                    container(emoji_text(label, 14.0, p.text_muted, INTER, false))
                        .width(Length::Fill),
                    icon(Icon::ChevronDown, 16.0, p.text_muted),
                ]
                .align_y(Alignment::Center),
            )
            .width(400)
            .padding(Padding::from([8, 12]))
            .style(theme::rounded_bg(p.bg_panel, 4.0));
            unsupported(app, face.into())
        }
        Component::Section { body, accessory } => {
            let mut r = row![container(stack_of(app, m, body)).width(Length::Fill)].spacing(12);
            if let Some(a) = accessory {
                r = r.push(match a.as_ref() {
                    // A thumbnail accessory is small.
                    Component::Media(items) => match items.first() {
                        Some(i) => picture(app, i, 85, 85),
                        None => Space::new().into(),
                    },
                    other => one(app, m, other),
                });
            }
            r.into()
        }
        Component::Text(content) => {
            markdown::render(app, m.id, content, p.text_normal, app.chat_font())
        }
        Component::Media(items) => {
            let (w, h) = if items.len() > 1 {
                (160, 160)
            } else {
                (400, 300)
            };
            row(items.iter().map(|i| picture(app, i, w, h)))
                .spacing(4)
                .wrap()
                .vertical_spacing(4)
                .into()
        }
        Component::File { url, name } => row![
            icon(Icon::File, 20.0, p.accent),
            button(text(name.clone()).size(14).color(p.link))
                .padding(0)
                .on_press(ui(Ui::OpenUrl(url.clone())))
                .style(theme::link_button(p)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .into(),
        Component::Separator { divider } => {
            let line = container(Space::new()).width(Length::Fill).height(1);
            if *divider {
                line.style(theme::bg(p.border)).into()
            } else {
                line.into()
            }
        }
        Component::Container {
            accent,
            spoiler,
            children,
        } => {
            // A spoiler container opens through the original message.
            let inner: El<'a> = if *spoiler {
                text(tr("Spoiler content"))
                    .size(14)
                    .color(p.text_muted)
                    .into()
            } else {
                stack_of(app, m, children)
            };
            let bar = accent.map_or(p.border, theme::from_int);
            row![
                container(Space::new())
                    .width(4)
                    .height(Length::Fill)
                    .style(theme::bg(bar)),
                container(inner).padding(12).width(Length::Fill),
            ]
            .height(Length::Shrink)
            .into()
        }
    }
}

fn unsupported<'a>(app: &'a App, content: El<'a>) -> El<'a> {
    let p = app.theme.palette;
    tooltip(
        content,
        container(
            text(tr("Bot interactions are not supported yet"))
                .size(12)
                .color(p.text_normal),
        )
        .padding(6)
        .style(theme::rounded_bg(p.bg_panel, 4.0)),
        tooltip::Position::Top,
    )
    .into()
}

fn picture<'a>(app: &'a App, media: &EmbedMedia, max_w: u32, max_h: u32) -> El<'a> {
    let p = app.theme.palette;
    let (w, h) = fit_size(
        media.width.unwrap_or(max_w),
        media.height.unwrap_or(max_h),
        max_w,
        max_h,
    );
    match app.image(media.download_url()) {
        Some(handle) => iced::widget::image(handle.clone())
            .width(w as f32)
            .height(h as f32)
            .content_fit(ContentFit::Cover)
            .border_radius(4.0)
            .into(),
        None => container(icon(Icon::Image, 24.0, p.text_muted))
            .center_x(w as f32)
            .center_y(h as f32)
            .style(theme::rounded_bg(p.embed_bg, 4.0))
            .into(),
    }
}
