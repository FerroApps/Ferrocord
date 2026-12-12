//! The full-window image viewer (`app::lightbox`): the picture as large as
//! fits, centred over a dark margin that closes it when clicked.

use crate::i18n::tr;
use iced::widget::{
    Space, button, column, container, mouse_area, opaque, row, scrollable, stack, text,
};
use iced::{ContentFit, Length, Padding, mouse};

use super::anim_image::message_anim;
use super::icons::{Icon, icon};
use super::{El, theme, ui};
use crate::app::lightbox::{Lightbox, MARGIN, fill_size};
use crate::app::media_menu::MediaUi;
use crate::app::{App, Ui, input};

/// Makes a chat image clickable: a click opens it full-window.
/// A right-click opens the image menu (copy, save, link).
pub fn zoomable<'a>(content: impl Into<El<'a>>, lb: Lightbox) -> El<'a> {
    let menu = lb.image.clone();
    let mut area = mouse_area(content)
        .on_press(ui(Ui::OpenLightbox(Box::new(lb))))
        .interaction(mouse::Interaction::Pointer);
    if let Some(img) = menu {
        area = area.on_right_press(ui(Ui::Media(MediaUi::OpenMenu(img))));
    }
    area.into()
}

/// The viewer layer, `None` while closed.
pub fn view(app: &App) -> Option<El<'_>> {
    let lb = app.lightbox.as_ref()?;
    let p = app.theme.palette;
    let win = input::window_size();
    let (w, h) = fill_size(
        lb.width,
        lb.height,
        win.width - 2.0 * MARGIN,
        win.height - 2.0 * MARGIN,
    );
    let zoom = app.lightbox_zoom;
    let (view_w, view_h) = (w, h);
    let (w, h) = (w * zoom, h * zoom);
    let picture: El<'_> = if let Some(a) = app.media_anim(&lb.key) {
        message_anim(app, a, w, h)
            .content_fit(ContentFit::Contain)
            .into()
    } else if let Some(handle) = lb
        .full
        .as_deref()
        .and_then(|f| app.image(f))
        .or_else(|| app.image(&lb.key))
    {
        iced::widget::image(handle.clone())
            .width(w)
            .height(h)
            .content_fit(ContentFit::Contain)
            .into()
    } else {
        container(icon(Icon::Image, 48.0, theme::video_fg_dim()))
            .center_x(w)
            .center_y(h)
            .into()
    };
    // The picture swallows its clicks; only the margin closes. A
    // right-click on it opens the image menu.
    let mut framed = mouse_area(container(picture).width(w).height(h)).on_scroll(|delta| {
        let y = match delta {
            mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. } => y,
        };
        ui(Ui::LightboxZoom(y > 0.0))
    });
    if let Some(img) = &lb.image {
        framed = framed.on_right_press(ui(Ui::Media(MediaUi::OpenMenu(img.clone()))));
    }
    // Zoomed in, the picture scrolls inside the room it had.
    let framed: El<'_> = if zoom > 1.0 {
        let room_w = (win.width - 2.0 * MARGIN).max(1.0).min(w);
        let room_h = (win.height - 2.0 * MARGIN).max(1.0).min(h);
        scrollable(framed)
            .direction(scrollable::Direction::Both {
                vertical: scrollable::Scrollbar::new(),
                horizontal: scrollable::Scrollbar::new(),
            })
            .width(room_w.max(view_w))
            .height(room_h.max(view_h))
            .into()
    } else {
        framed.into()
    };
    let centred = container(opaque(framed)).center(Length::Fill);
    let zoom_button = |label: &'static str, closer: bool| {
        button(text(label).size(20).color(theme::video_fg()))
            .padding(Padding::from([4, 12]))
            .style(theme::video_control(p))
            .on_press(ui(Ui::LightboxZoom(closer)))
    };
    let mut buttons = row![
        Space::new().width(Length::Fill),
        zoom_button("\u{2212}", false),
        zoom_button("+", true),
    ]
    .spacing(4);
    if let Some(img) = &lb.image {
        let control = |glyph, action| {
            button(icon(glyph, 22.0, theme::video_fg()))
                .padding(8)
                .style(theme::video_control(p))
                .on_press(ui(Ui::Media(action)))
        };
        buttons = buttons
            .push(control(Icon::Copy, MediaUi::Copy(img.clone())))
            .push(control(Icon::Download, MediaUi::Save(img.clone())))
            .push(control(Icon::ExternalLink, MediaUi::Open(img.link.clone())));
    }
    buttons = buttons.push(
        button(icon(Icon::X, 22.0, theme::video_fg()))
            .padding(8)
            .style(theme::video_control(p))
            .on_press(ui(Ui::CloseLightbox)),
    );
    let neighbour = |delta| {
        let w = app.chat.messages.get(&app.open_channel()?)?;
        crate::app::lightbox::neighbour(&w.messages, &lb.key, delta)
    };
    let arrow = |glyph, delta: i32| -> El<'_> {
        if neighbour(delta).is_none() {
            return Space::new().into();
        }
        button(icon(glyph, 26.0, theme::video_fg()))
            .padding(10)
            .style(theme::video_control(p))
            .on_press(ui(Ui::LightboxStep(delta)))
            .into()
    };
    let arrows = container(
        row![
            arrow(Icon::ChevronLeft, -1),
            Space::new().width(Length::Fill),
            arrow(Icon::ChevronRight, 1),
        ]
        .padding(4),
    )
    .center_y(Length::Fill);
    let body = stack![
        centred,
        arrows,
        column![buttons.padding(8), Space::new().height(Length::Fill)],
    ];
    Some(opaque(
        mouse_area(
            container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .style(theme::bg(theme::lightbox_scrim())),
        )
        .on_press(ui(Ui::CloseLightbox)),
    ))
}

/// The open image menu: Copy Image, Save Image, Copy Link, Open Link.
pub fn menu(app: &App) -> Option<El<'_>> {
    use super::context_menu::{Row, card};
    let m = app.image_menu.as_ref()?;
    let img = &m.image;
    let rows = vec![
        Row::item(
            Icon::Copy,
            tr("Copy Image"),
            Ui::Media(MediaUi::Copy(img.clone())),
        ),
        Row::item(
            Icon::Download,
            tr("Save Image"),
            Ui::Media(MediaUi::Save(img.clone())),
        ),
        Row::Separator,
        Row::item(
            Icon::Link,
            tr("Copy Link"),
            Ui::Media(MediaUi::CopyLink(img.link.clone())),
        ),
        Row::item(
            Icon::ExternalLink,
            tr("Open Link"),
            Ui::Media(MediaUi::Open(img.link.clone())),
        ),
    ];
    let (card, at) = card(app, rows, m.at);
    Some(super::popups::popup_layer(
        app,
        card,
        at,
        Ui::Media(MediaUi::CloseMenu),
    ))
}
