//! The strip along a side panel's edge that resizes it by dragging, like
//! the official client's channel list and member list.
//!
//! It sits in the 1 px slot between two panels (and draws the divider line
//! there when asked), but grabs the mouse over a wider strip
//! ([`theme::RESIZE_GRIP_W`]) on the side given by [`Side`]. It keeps the
//! pointer and the width at the start of the drag in its own state and
//! publishes the new width while the button is down, then `on_release`.

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell};
use iced::{Background, Color, Element, Event, Length, Rectangle, Size, mouse, touch};

use super::theme;

/// Which side of the slot the grab strip extends to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Grabs to the right of the slot (the panel on its left grows with the
    /// pointer moving right).
    Right,
    /// Grabs to the left of the slot (the panel on its right grows with the
    /// pointer moving left).
    Left,
}

impl Side {
    /// Width change for a pointer move of `dx`.
    fn grow(self, dx: f32) -> f32 {
        match self {
            Side::Right => dx,
            Side::Left => -dx,
        }
    }
}

/// The strip the pointer grabs, from the slot's `bounds`.
fn grip(bounds: Rectangle, side: Side) -> Rectangle {
    let w = theme::RESIZE_GRIP_W;
    Rectangle {
        x: match side {
            Side::Right => bounds.x,
            Side::Left => bounds.x + bounds.width - w,
        },
        width: w,
        ..bounds
    }
}

pub struct ResizeHandle<'a, M> {
    side: Side,
    /// The panel's current width.
    width: f32,
    /// Divider line colour; `None` draws nothing (zero-width slot).
    line: Option<Color>,
    on_resize: Box<dyn Fn(f32) -> M + 'a>,
    on_release: M,
}

#[derive(Default)]
struct State {
    /// Pointer x and panel width when the drag started.
    drag: Option<(f32, f32)>,
}

/// A handle for a panel now `width` wide. `line` is the divider colour when
/// the slot is 1 px wide, `None` for a zero-width slot.
pub fn handle<'a, M: Clone + 'a>(
    side: Side,
    width: f32,
    line: Option<Color>,
    on_resize: impl Fn(f32) -> M + 'a,
    on_release: M,
) -> Element<'a, M> {
    Element::new(ResizeHandle {
        side,
        width,
        line,
        on_resize: Box::new(on_resize),
        on_release,
    })
}

impl<M: Clone> Widget<M, iced::Theme, iced::Renderer> for ResizeHandle<'_, M> {
    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(if self.line.is_some() { 1.0 } else { 0.0 }),
            Length::Fill,
        )
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let w = if self.line.is_some() { 1.0 } else { 0.0 };
        layout::Node::new(limits.resolve(Length::Fixed(w), Length::Fill, Size::ZERO))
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
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let strip = grip(layout.bounds(), self.side);
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                if let Some(at) = cursor.position_over(strip) {
                    state.drag = Some((at.x, self.width));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. })
            | Event::Touch(touch::Event::FingerMoved { .. }) => {
                if let (Some((x0, w0)), Some(at)) = (state.drag, cursor.land().position()) {
                    shell.publish((self.on_resize)(w0 + self.side.grow(at.x - x0)));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerLifted { .. })
            | Event::Touch(touch::Event::FingerLost { .. })
                if state.drag.take().is_some() =>
            {
                shell.publish(self.on_release.clone());
            }
            _ => {}
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        if let Some(color) = self.line {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    ..renderer::Quad::default()
                },
                Background::Color(color),
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let dragging = tree.state.downcast_ref::<State>().drag.is_some();
        if dragging || cursor.is_over(grip(layout.bounds(), self.side)) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grab_strip_lies_on_the_chosen_side_of_the_slot() {
        let slot = Rectangle {
            x: 300.0,
            y: 0.0,
            width: 1.0,
            height: 700.0,
        };
        let right = grip(slot, Side::Right);
        assert_eq!((right.x, right.width), (300.0, theme::RESIZE_GRIP_W));
        let left = grip(slot, Side::Left);
        assert_eq!(left.x + left.width, slot.x + slot.width);
        assert_eq!(left.width, theme::RESIZE_GRIP_W);
    }

    #[test]
    fn dragging_towards_the_chat_grows_the_sidebar_and_shrinks_the_members() {
        assert_eq!(Side::Right.grow(30.0), 30.0);
        assert_eq!(Side::Left.grow(30.0), -30.0);
    }
}
