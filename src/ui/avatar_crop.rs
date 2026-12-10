//! The dialog that crops a new avatar: the picture under a circular mask,
//! dragged with the pointer and zoomed with the wheel or the slider.

use iced::advanced::image as raster;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell};
use iced::widget::image::Handle;
use iced::widget::{Space, button, column, container, opaque, row, slider, text};
use iced::{
    Background, Color, Element, Event, Length, Padding, Point, Rectangle, Size, mouse, touch,
};

use super::theme::{self, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::crop::Crop;
use crate::app::own_profile::OwnProfileUi;
use crate::app::{App, Message, Ui};
use crate::i18n::tr;

fn own(u: OwnProfileUi) -> Message {
    ui(Ui::OwnProfile(u))
}

fn label<'a>(app: &App, s: &'static str, color: Color) -> iced::widget::Text<'a> {
    text(s).size(app.theme.metrics.font_s).color(color)
}

pub(super) fn dialog(app: &App) -> Option<El<'_>> {
    use OwnProfileUi as U;
    let d = app
        .own_profile
        .crop
        .as_ref()
        .filter(|_| app.settings_open)?;
    let t = &app.theme;
    let p = t.palette;
    let stage: El<'_> = Element::new(Stage {
        picture: d.picture.clone(),
        crop: d.crop,
        back: p.bg_app,
        on_pan: Box::new(|dx, dy| own(U::CropPan(dx, dy))),
        on_wheel: Box::new(|n| own(U::CropWheel(n))),
    });
    let zoom = slider(1.0..=d.crop.max_zoom(), d.crop.zoom(), |z| {
        own(U::CropZoom(z))
    })
    .step(0.01f32);
    let reset = button(label(app, tr("Reset"), p.text_normal))
        .padding(Padding::from([8, 16]))
        .on_press_maybe((!d.busy).then(|| own(U::CropReset)))
        .style(theme::secondary_button(p));
    let cancel = button(label(app, tr("Cancel"), p.text_normal))
        .padding(Padding::from([8, 16]))
        .on_press(own(U::CropCancel))
        .style(theme::secondary_button(p));
    let apply = if d.busy {
        tr("Processing…")
    } else {
        tr("Apply")
    };
    let apply = button(label(app, apply, p.accent_text))
        .padding(Padding::from([8, 16]))
        .on_press_maybe((!d.busy).then(|| own(U::CropApply)))
        .style(theme::primary_button(p));
    let card = container(
        column![
            text(tr("Edit Image"))
                .size(t.metrics.font_l)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
            label(app, tr("Drag to move, scroll to zoom."), p.text_secondary),
            stage,
            zoom,
            row![reset, Space::new().width(Length::Fill), cancel, apply].spacing(8),
        ]
        .spacing(12),
    )
    .width(theme::CROP_CARD_W)
    .padding(16)
    .style(theme::rounded_bg(p.bg_panel, 8.0));
    Some(opaque(
        container(opaque(card))
            .center(Length::Fill)
            .style(theme::bg(theme::SCRIM)),
    ))
}

/// A `size` x `size` picture that is `shade` outside the circle of
/// `diameter` in its middle and clear inside.
fn mask(size: u32, diameter: f32, shade: Color) -> Handle {
    let [r, g, b, a] = shade.into_rgba8();
    let middle = size as f32 / 2.0;
    let mut pixels = Vec::with_capacity(size as usize * size as usize * 4);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - middle;
            let dy = y as f32 + 0.5 - middle;
            // One pixel of smoothing on the edge.
            let outside = (dx.hypot(dy) - diameter / 2.0 + 0.5).clamp(0.0, 1.0);
            pixels.extend([r, g, b, (f32::from(a) * outside).round() as u8]);
        }
    }
    Handle::from_rgba(size, size, pixels)
}

/// Where the whole picture is drawn for a stage at `stage`.
fn drawn(crop: Crop, stage: Rectangle) -> Rectangle {
    let (x, y, width, height) = crop.placement();
    let d = theme::CROP_CIRCLE;
    let inset = (theme::CROP_STAGE - d) / 2.0;
    Rectangle {
        x: stage.x + inset + x * d,
        y: stage.y + inset + y * d,
        width: width * d,
        height: height * d,
    }
}

struct State {
    mask: Handle,
    /// Where the pointer was at the last movement of a drag.
    drag: Option<Point>,
}

struct Stage<'a, M> {
    picture: Handle,
    crop: Crop,
    back: Color,
    on_pan: Box<dyn Fn(f32, f32) -> M + 'a>,
    on_wheel: Box<dyn Fn(f32) -> M + 'a>,
}

impl<M, T, R> Widget<M, T, R> for Stage<'_, M>
where
    R: raster::Renderer<Handle = Handle>,
{
    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(theme::CROP_STAGE),
            Length::Fixed(theme::CROP_STAGE),
        )
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, theme::CROP_STAGE, theme::CROP_STAGE)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            mask: mask(theme::CROP_STAGE as u32, theme::CROP_CIRCLE, theme::SCRIM),
            drag: None,
        })
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &R,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                state.drag = cursor.position_over(bounds);
                if state.drag.is_some() {
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. })
            | Event::Touch(touch::Event::FingerMoved { .. }) => {
                // Followed outside the widget too: the crop is clamped.
                let (Some(from), Some(at)) = (state.drag, cursor.land().position()) else {
                    return;
                };
                state.drag = Some(at);
                shell.publish((self.on_pan)(
                    (at.x - from.x) / theme::CROP_CIRCLE,
                    (at.y - from.y) / theme::CROP_CIRCLE,
                ));
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. })
            | Event::Touch(touch::Event::FingerLost { .. }) => {
                if state.drag.take().is_some() {
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.is_over(bounds) {
                    let notches = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => *y,
                        mouse::ScrollDelta::Pixels { y, .. } => *y / 50.0,
                    };
                    shell.publish((self.on_wheel)(notches));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut R,
        _theme: &T,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        // A radius, however small, makes tiny-skia place a scaled picture
        // exactly instead of snapping it to its own pixels.
        let image = |handle: &Handle| {
            let mut image = raster::Image::new(handle.clone());
            image.border_radius = theme::PICKER_RADIUS.into();
            image
        };
        renderer.with_layer(bounds, |renderer| {
            let quad = renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            };
            renderer.fill_quad(quad, Background::Color(self.back));
            renderer.draw_image(image(&self.picture), drawn(self.crop, bounds), bounds);
        });
        // Its own layer, above the picture.
        renderer.with_layer(bounds, |renderer| {
            renderer.draw_image(image(&state.mask), bounds, bounds);
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &R,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().drag.is_some() {
            mouse::Interaction::Grabbing
        } else if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_square_to_keep_is_drawn_under_the_circle() {
        let stage = Rectangle {
            x: 10.0,
            y: 20.0,
            width: theme::CROP_STAGE,
            height: theme::CROP_STAGE,
        };
        let r = drawn(Crop::new(400, 200), stage);
        let d = theme::CROP_CIRCLE;
        assert_eq!((r.x, r.y), (30.0 - d / 2.0, 40.0));
        assert_eq!((r.width, r.height), (2.0 * d, d));
    }
}
