//! A graphical colour picker: a sample that opens it, and a panel with the
//! saturation/value square, the hue bar and a few preset colours.
//!
//! iced's `canvas` feature is off, so the square and the bar are one small
//! widget drawn with gradient quads. It keeps the picked HSV in its own state
//! ([`Hsv::follow`]); the caller only holds the colour.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell};
use iced::gradient::Linear;
use iced::widget::{Space, button, column, container, row, text, tooltip};
use iced::{
    Background, Border, Color, Element, Event, Gradient, Length, Point, Radians, Rectangle, Size,
    mouse, touch,
};

use super::El;
use super::theme::{self, FerroTheme};
use crate::app::Message;
use crate::app::color::Hsv;
use crate::i18n::tr;

/// Room around the square and the bar for the markers on their edges.
const INSET: f32 = theme::PICKER_MARKER / 2.0;
const WIDTH: f32 = theme::PICKER_W + 2.0 * INSET;
const HEIGHT: f32 = theme::PICKER_SQUARE_H + theme::PICKER_GAP + theme::PICKER_HUE_H + 2.0 * INSET;

/// The current colour as a button that opens or closes the panel. `None`
/// draws it empty.
pub fn sample<'a>(t: &FerroTheme, color: Option<u32>, open: bool, toggle: Message) -> El<'a> {
    let p = t.palette;
    let fill = color.map_or(Color::TRANSPARENT, theme::from_int);
    let sample = button(Space::new())
        .width(theme::PICKER_SAMPLE)
        .height(theme::PICKER_SAMPLE)
        .on_press(toggle)
        .style(theme::swatch(fill, p.header_text, open));
    tooltip(
        sample,
        container(
            text(tr("Choose a color"))
                .size(t.metrics.font_s)
                .color(p.text_normal),
        )
        .padding(6)
        .style(theme::rounded_bg(p.bg_panel, 4.0)),
        tooltip::Position::Top,
    )
    .into()
}

/// The picker itself, starting at `color`. `picked` rings the matching preset.
pub fn panel<'a>(
    t: &FerroTheme,
    color: u32,
    picked: Option<u32>,
    on_change: impl Fn(u32) -> Message + 'a,
) -> El<'a> {
    let p = t.palette;
    let mut presets = row![].spacing(theme::PICKER_PRESET_GAP);
    for rgb in theme::PICKER_PRESETS {
        presets = presets.push(
            button(Space::new())
                .width(theme::PICKER_PRESET)
                .height(theme::PICKER_PRESET)
                .on_press(on_change(rgb))
                .style(theme::swatch(
                    theme::from_int(rgb),
                    p.header_text,
                    picked == Some(rgb),
                )),
        );
    }
    let area: El<'a> = Element::new(ColorArea {
        color,
        on_change: Box::new(on_change),
    });
    container(
        column![area, presets.wrap()]
            .spacing(theme::PICKER_GAP)
            .width(WIDTH),
    )
    .padding(8)
    .style(theme::rounded_bg(p.bg_elevated, t.metrics.radius_large))
    .into()
}

#[derive(Debug, Clone, Copy)]
enum Part {
    Square,
    Hue,
}

#[derive(Default)]
struct State {
    hsv: Hsv,
    drag: Option<Part>,
}

struct ColorArea<'a, M> {
    color: u32,
    on_change: Box<dyn Fn(u32) -> M + 'a>,
}

fn square(bounds: Rectangle) -> Rectangle {
    Rectangle {
        x: bounds.x + INSET,
        y: bounds.y + INSET,
        width: theme::PICKER_W,
        height: theme::PICKER_SQUARE_H,
    }
}

fn hue_bar(bounds: Rectangle) -> Rectangle {
    let square = square(bounds);
    Rectangle {
        y: square.y + square.height + theme::PICKER_GAP,
        height: theme::PICKER_HUE_H,
        ..square
    }
}

/// `hsv` after the pointer is at `at` while holding `part`.
fn moved(hsv: Hsv, part: Part, bounds: Rectangle, at: Point) -> Hsv {
    match part {
        Part::Square => {
            let r = square(bounds);
            hsv.at_square((at.x - r.x) / r.width, (at.y - r.y) / r.height)
        }
        Part::Hue => {
            let r = hue_bar(bounds);
            hsv.at_hue((at.x - r.x) / r.width)
        }
    }
}

fn fill<R: renderer::Renderer>(renderer: &mut R, bounds: Rectangle, background: Background) {
    let quad = renderer::Quad {
        bounds,
        border: Border {
            radius: theme::PICKER_RADIUS.into(),
            ..Border::default()
        },
        ..renderer::Quad::default()
    };
    renderer.fill_quad(quad, background);
}

fn gradient(angle: f32, stops: impl IntoIterator<Item = (f32, Color)>) -> Background {
    let linear = stops
        .into_iter()
        .fold(Linear::new(Radians(angle)), |g, (at, color)| {
            g.add_stop(at, color)
        });
    Background::Gradient(Gradient::Linear(linear))
}

/// A ring of `color`, dark outside and light inside so it shows on anything.
fn marker<R: renderer::Renderer>(renderer: &mut R, center: Point, color: Color) {
    let mut ring = |size: f32, width: f32, edge: Color, inside: Color| {
        let quad = renderer::Quad {
            bounds: Rectangle {
                x: center.x - size / 2.0,
                y: center.y - size / 2.0,
                width: size,
                height: size,
            },
            border: Border {
                radius: (size / 2.0).into(),
                width,
                color: edge,
            },
            ..renderer::Quad::default()
        };
        renderer.fill_quad(quad, Background::Color(inside));
    };
    ring(theme::PICKER_MARKER, 1.0, Color::BLACK, Color::TRANSPARENT);
    ring(theme::PICKER_MARKER - 2.0, 2.0, Color::WHITE, color);
}

impl<M, T, R> Widget<M, T, R> for ColorArea<'_, M>
where
    R: renderer::Renderer,
{
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(WIDTH), Length::Fixed(HEIGHT))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, WIDTH, HEIGHT)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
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
        state.hsv = state.hsv.follow(self.color);
        let at = match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                let at = cursor.position_over(bounds);
                if let Some(at) = at {
                    let split = hue_bar(bounds).y - theme::PICKER_GAP / 2.0;
                    state.drag = Some(if at.y < split {
                        Part::Square
                    } else {
                        Part::Hue
                    });
                }
                at
            }
            Event::Mouse(mouse::Event::CursorMoved { .. })
            | Event::Touch(touch::Event::FingerMoved { .. }) => {
                // Followed outside the widget too: positions are clamped.
                cursor.land().position()
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. })
            | Event::Touch(touch::Event::FingerLost { .. }) => {
                if state.drag.take().is_some() {
                    shell.request_redraw();
                }
                None
            }
            _ => None,
        };
        let (Some(part), Some(at)) = (state.drag, at) else {
            return;
        };
        state.hsv = moved(state.hsv, part, bounds, at);
        let color = state.hsv.to_rgb();
        if color != self.color {
            self.color = color;
            shell.publish((self.on_change)(color));
        }
        // A grey's hue marker moves without the colour changing.
        shell.request_redraw();
        shell.capture_event();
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
        let hsv = tree.state.downcast_ref::<State>().hsv.follow(self.color);
        let pure = |h: f32| theme::from_int(Hsv { h, s: 1.0, v: 1.0 }.to_rgb());
        let (square, bar) = (square(layout.bounds()), hue_bar(layout.bounds()));
        // White to the hue from the left, then black from the bottom: the
        // two layers give exactly HSV.
        let right = std::f32::consts::FRAC_PI_2;
        let down = std::f32::consts::PI;
        fill(
            renderer,
            square,
            gradient(right, [(0.0, Color::WHITE), (1.0, pure(hsv.h))]),
        );
        let clear = Color {
            a: 0.0,
            ..Color::BLACK
        };
        fill(
            renderer,
            square,
            gradient(down, [(0.0, clear), (1.0, Color::BLACK)]),
        );
        let hues = (0..=6u8).map(|i| (f32::from(i) / 6.0, pure(f32::from(i) * 60.0)));
        fill(renderer, bar, gradient(right, hues));
        let at = Point::new(
            square.x + hsv.s * square.width,
            square.y + (1.0 - hsv.v) * square.height,
        );
        marker(renderer, at, theme::from_int(self.color));
        let at = Point::new(bar.x + hsv.h / 360.0 * bar.width, bar.center_y());
        marker(renderer, at, pure(hsv.h));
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
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_positions_are_clamped_to_their_part() {
        let bounds = Rectangle {
            x: 100.0,
            y: 50.0,
            width: WIDTH,
            height: HEIGHT,
        };
        let start = Hsv::from_rgb(0x5865f2);
        let outside = Point::new(0.0, 1000.0);
        let picked = moved(start, Part::Square, bounds, outside);
        assert_eq!((picked.h, picked.s, picked.v), (start.h, 0.0, 0.0));
        let picked = moved(start, Part::Hue, bounds, Point::new(5000.0, 0.0));
        assert_eq!((picked.h, picked.s, picked.v), (360.0, start.s, start.v));
    }
}
