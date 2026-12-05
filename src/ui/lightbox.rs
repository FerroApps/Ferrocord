//! The full-window image viewer (`app::lightbox`): the picture as large as
//! fits, centred over a dark margin that closes it when clicked.

use crate::i18n::tr;
use iced::widget::{Space, button, column, container, mouse_area, opaque, row, stack};
use iced::{ContentFit, Length, mouse};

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
    let mut framed = mouse_area(container(picture).width(w).height(h));
    if let Some(img) = &lb.image {
        framed = framed.on_right_press(ui(Ui::Media(MediaUi::OpenMenu(img.clone()))));
    }
    let centred = container(opaque(framed)).center(Length::Fill);
    let mut buttons = row![Space::new().width(Length::Fill)].spacing(4);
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
    let body = stack![
        centred,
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
