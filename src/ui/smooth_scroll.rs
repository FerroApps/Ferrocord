//! Smooth mouse-wheel scrolling for any `scrollable`.
//!
//! iced moves a scrollable 60 px at once per wheel notch, so the view jumps.
//! [`smooth`] wraps the scrollable: wheel notches (line deltas) are taken
//! out of the event stream and handed back to the content as small pixel
//! deltas over the next frames, easing out (exponential approach, about
//! [`TAU`] per 63 % of the distance). Touchpads already send pixel deltas
//! and pass through untouched, as does Shift + wheel (horizontal).
//!
//! The wrapper itself produces no `Message`: it asks the runtime for redraws
//! while it has distance left and replays the deltas inside its own
//! `update`. The scrollable inside still moves on every frame, so its
//! `on_scroll` would run `update` and the app's whole `view` per frame: the
//! lists pass `on_scroll_maybe` and publish only the scrolls that change
//! something (`app::scroll_notify`).

use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector, keyboard, mouse, window};

/// Pixels per wheel line (iced's own factor).
pub const LINE: f32 = 60.0;
/// Time constant of the ease-out.
pub const TAU: Duration = Duration::from_millis(55);
/// Frame time assumed for the first step and the cap for a late frame.
const FIRST_FRAME: Duration = Duration::from_millis(16);
const MAX_FRAME: Duration = Duration::from_millis(50);

pub struct SmoothScroll<'a, M, T, R> {
    content: Element<'a, M, T, R>,
    bench: bool,
}

/// Wraps `content` (a scrollable) so wheel notches scroll smoothly.
pub fn smooth<'a, M, T, R>(content: impl Into<Element<'a, M, T, R>>) -> SmoothScroll<'a, M, T, R> {
    SmoothScroll {
        content: content.into(),
        bench: false,
    }
}

impl<M, T, R> SmoothScroll<'_, M, T, R> {
    /// Spins the wheel by itself when the scroll benchmark runs
    /// ([`super::bench`]).
    pub fn bench(mut self, on: bool) -> Self {
        self.bench = on;
        self
    }
}

#[derive(Debug, Default)]
struct State {
    /// Distance still to scroll, in the wheel's pixel convention.
    pending: Vector,
    /// Where the pointer was at the last notch (so the same scrollable
    /// keeps receiving the steps even if the pointer moves away).
    at: Option<Point>,
    last_frame: Option<Instant>,
    shift: bool,
    /// Scroll benchmark: its first frame and the notches it sent.
    bench_start: Option<Instant>,
    bench_sent: u64,
}

/// One animation step: how much of `pending` to scroll after `dt`.
pub fn step(pending: Vector, dt: Duration) -> Vector {
    if pending.x.abs() < 0.5 && pending.y.abs() < 0.5 {
        return pending;
    }
    let k = 1.0 - (-dt.as_secs_f32() / TAU.as_secs_f32()).exp();
    pending * k
}

impl<M, T, R> Widget<M, T, R> for SmoothScroll<'_, M, T, R>
where
    R: renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &R, limits: &layout::Limits) -> layout::Node {
        let child = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(child.size(), vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &R,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &R,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let Some(child) = layout.children().next() else {
            return;
        };
        let state = tree.state.downcast_mut::<State>();
        if self.bench
            && let Event::Window(window::Event::RedrawRequested(now)) = event
        {
            super::frame_stats::redraw(*now);
            let elapsed = now.saturating_duration_since(*state.bench_start.get_or_insert(*now));
            for lines in super::bench::notches(elapsed, state.bench_sent) {
                if state.pending == Vector::ZERO {
                    state.last_frame = None;
                }
                state.pending += Vector::new(0.0, lines * LINE);
                state.at = Some(layout.bounds().center());
                state.bench_sent += 1;
            }
            if super::bench::running(elapsed) {
                shell.request_redraw_at(*now + FIRST_FRAME);
            }
        }
        match event {
            Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => state.shift = m.shift(),
            Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x, y },
            }) if !state.shift => {
                if let Some(p) = cursor.position_over(layout.bounds()) {
                    // A new gesture after the last one finished starts its
                    // clock fresh.
                    if state.pending == Vector::ZERO {
                        state.last_frame = None;
                    }
                    state.pending += Vector::new(*x, *y) * LINE;
                    state.at = Some(p);
                    shell.request_redraw();
                    shell.capture_event();
                    return;
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) if state.pending != Vector::ZERO => {
                let dt = state
                    .last_frame
                    .map_or(FIRST_FRAME, |t| now.saturating_duration_since(t))
                    .min(MAX_FRAME);
                state.last_frame = Some(*now);
                let s = step(state.pending, dt);
                state.pending -= s;
                // The next step on the shared 60 Hz grid: asking for the
                // very next frame redraws as fast as the CPU allows where
                // nothing paces presents (X11, Windows), and every extra
                // frame is a whole draw + present.
                let next = super::anim_image::snap_to_slot(
                    super::anim_image::grid_origin(),
                    *now + super::anim_image::FRAME_SLOT / 2,
                );
                if state.pending.x.abs() < 0.01 && state.pending.y.abs() < 0.01 {
                    state.pending = Vector::ZERO;
                } else {
                    shell.request_redraw_at(next);
                }
                let at = state.at.map_or(cursor, mouse::Cursor::Available);
                // The redraw itself reaches the content first (animated
                // images inside need it)...
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    event,
                    child,
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                // ...then the step, through a shell of its own so the
                // scrollable capturing it never hides the redraw from the
                // widgets after this one.
                let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Pixels { x: s.x, y: s.y },
                });
                let mut messages = Vec::new();
                let mut inner = Shell::new(&mut messages);
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    &wheel,
                    child,
                    at,
                    renderer,
                    clipboard,
                    &mut inner,
                    viewport,
                );
                let layout_invalid = inner.is_layout_invalid();
                let widgets_invalid = inner.are_widgets_invalid();
                let redraw = inner.redraw_request();
                drop(inner);
                for m in messages {
                    shell.publish(m);
                }
                if layout_invalid {
                    shell.invalidate_layout();
                }
                if widgets_invalid {
                    shell.invalidate_widgets();
                }
                match redraw {
                    // This frame draws the step already.
                    window::RedrawRequest::NextFrame => shell.request_redraw_at(next),
                    window::RedrawRequest::At(t) => shell.request_redraw_at(t),
                    window::RedrawRequest::Wait => {}
                }
                return;
            }
            _ => {}
        }
        if shell.is_event_captured() {
            return;
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            child,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &R,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or(mouse::Interaction::None, |child| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    child,
                    cursor,
                    viewport,
                    renderer,
                )
            })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut R,
        theme: &T,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(child) = layout.children().next() {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                child,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &R,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, T, R>> {
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, M: 'a, T: 'a, R: renderer::Renderer + 'a> From<SmoothScroll<'a, M, T, R>>
    for Element<'a, M, T, R>
{
    fn from(s: SmoothScroll<'a, M, T, R>) -> Self {
        Element::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_ease_out_and_reach_the_target() {
        let mut pending = Vector::new(0.0, -LINE);
        let mut moved = 0.0f32;
        let mut first = None;
        let mut frames = 0;
        while pending != Vector::ZERO && frames < 200 {
            let s = step(pending, Duration::from_millis(16));
            first.get_or_insert(s.y);
            moved += s.y;
            pending -= s;
            if pending.y.abs() < 0.01 {
                pending = Vector::ZERO;
            }
            frames += 1;
        }
        // The whole notch is scrolled, in several frames, biggest step first.
        assert!((moved + LINE).abs() < 0.02, "{moved}");
        assert!(frames > 5 && frames < 60, "{frames}");
        assert!(first.is_some_and(|f| f.abs() < LINE / 2.0));
    }

    /// Drives a smooth-scrolled list (null renderer) through `notches`
    /// wheel notches and the frames that animate them; returns the messages
    /// published per frame.
    fn scroll_frames(edges: crate::app::scroll_notify::ChatEdges, notches: f32) -> Vec<usize> {
        use crate::app::scroll_notify::chat_wants_load;
        use iced::advanced::widget::Widget as _;
        use iced::widget::{Space, column, scrollable};

        let content = column![Space::new().height(5000.0)];
        let list = scrollable::Scrollable::<'_, (), iced::Theme, ()>::new(content)
            .height(300.0)
            .anchor_bottom()
            .on_scroll_maybe(move |vp| {
                chat_wants_load(
                    edges,
                    vp.absolute_offset_reversed().y,
                    vp.absolute_offset().y,
                )
                .then_some(())
            });
        let mut widget = smooth(list);
        let mut tree = Tree::new(&widget as &dyn Widget<(), iced::Theme, ()>);
        let node = widget.layout(
            &mut tree,
            &(),
            &layout::Limits::new(Size::ZERO, Size::new(400.0, 300.0)),
        );
        let viewport = Rectangle::new(Point::ORIGIN, Size::new(400.0, 300.0));
        let cursor = mouse::Cursor::Available(Point::new(200.0, 150.0));
        let mut clipboard = iced::advanced::clipboard::Null;
        let mut send = |event: Event| {
            let mut messages = Vec::new();
            let mut shell = Shell::new(&mut messages);
            widget.update(
                &mut tree,
                &event,
                Layout::new(&node),
                cursor,
                &(),
                &mut clipboard,
                &mut shell,
                &viewport,
            );
            drop(shell);
            messages.len()
        };
        let _ = send(Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: notches },
        }));
        let start = Instant::now();
        (1..=60)
            .map(|frame| {
                send(Event::Window(window::Event::RedrawRequested(
                    start + Duration::from_millis(16 * frame),
                )))
            })
            .collect()
    }

    /// The chat's `on_scroll_maybe`: a smooth scroll far from both ends
    /// publishes nothing (no `update`, no `view()`), frame after frame.
    #[test]
    fn a_smooth_scroll_far_from_the_edges_publishes_nothing() {
        use crate::app::scroll_notify::ChatEdges;
        // Older history to load, at the newest messages (nothing newer):
        // starts at the bottom (anchor_bottom), 3 notches up stay far from
        // the top of 5000 px.
        let attached = ChatEdges {
            older: true,
            newer: false,
        };
        let frames = scroll_frames(attached, 3.0);
        assert!(frames.iter().all(|n| *n == 0), "{frames:?}");

        // The same scroll in a detached window (newer messages to load)
        // reaches `update`: it starts within the bottom margin.
        let detached = scroll_frames(
            ChatEdges {
                older: false,
                newer: true,
            },
            3.0,
        );
        assert!(detached.iter().sum::<usize>() > 0, "{detached:?}");
        // ...but only while it is near that edge.
        assert!(
            detached.iter().filter(|n| **n > 0).count() < detached.len(),
            "{detached:?}"
        );
    }

    #[test]
    fn a_tiny_remainder_is_finished_at_once() {
        let v = Vector::new(0.0, 0.3);
        assert_eq!(step(v, Duration::from_millis(16)), v);
    }
}
