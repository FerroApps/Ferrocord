//! Where the pointer is on a window with Ferrocord's own title bar, as the
//! answer to Windows' `WM_NCHITTEST` (`app::snap`). Pure geometry: no
//! platform calls, so it is tested everywhere.
//!
//! Answering with the system's own codes is what gives the window the
//! native behaviour a borderless iced window lacks: the Windows 11 layouts
//! flyout on the maximize button (`MaxButton`), docking by dragging to a
//! screen edge, shaking and the double click on the bar (`Caption`), and
//! resizing by the edges.
//!
//! The geometry comes from the same constants as the view
//! (`ui::theme::TITLEBAR_*`); the buttons are laid out as in
//! `ui::titlebar::bar`, from the window's right edge.

use crate::app::chrome::RESIZE_EDGE;
use crate::ui::theme::{
    TITLEBAR_BUTTON_W, TITLEBAR_BUTTONS_GAP, TITLEBAR_HEIGHT, TITLEBAR_NAV_PAD, TITLEBAR_NAV_W,
};

/// What is under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Not ours to decide: the system's default (the client area, so iced
    /// receives the mouse).
    Default,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// The drawn maximize / restore button.
    MaxButton,
    /// The bar's free area: dragging it moves the window.
    Caption,
}

/// Which bar is drawn: on the login page there are no arrows, inbox or help.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    pub main: bool,
}

/// Width taken by the window's own buttons (minimize, maximize, close).
const WINDOW_BUTTONS_W: f32 = 3.0 * TITLEBAR_BUTTON_W;
/// Width of the inbox and help buttons.
const INBOX_HELP_W: f32 = 2.0 * TITLEBAR_BUTTON_W;

/// Width of the arrows on the left (main page only).
fn left_width(bar: Bar) -> f32 {
    if bar.main {
        TITLEBAR_NAV_PAD + 2.0 * TITLEBAR_NAV_W
    } else {
        0.0
    }
}

/// Whether `x` (logical, `width` the window's) is on a button the view
/// draws: the arrows, inbox, help or the window's minimize and close.
fn on_button(x: f32, width: f32, bar: Bar) -> bool {
    let buttons_left = width - WINDOW_BUTTONS_W;
    let (max_left, max_right) = max_button_span(width);
    if x >= buttons_left && !(max_left..max_right).contains(&x) {
        return true;
    }
    if !bar.main {
        return false;
    }
    let inbox_left = buttons_left - TITLEBAR_BUTTONS_GAP - INBOX_HELP_W;
    x < left_width(bar) || (inbox_left..buttons_left - TITLEBAR_BUTTONS_GAP).contains(&x)
}

/// The logical rectangle `(left, right)` of the maximize button for a
/// window `width` wide.
pub fn max_button_span(width: f32) -> (f32, f32) {
    let right = width - TITLEBAR_BUTTON_W;
    (right - TITLEBAR_BUTTON_W, right)
}

/// Hit test of `point` (client pixels) in a window of `size` client pixels
/// at `scale` (physical per logical pixel). A maximized window has no edges
/// to resize. A point outside the window, or a window with no size (minimized),
/// is the default.
pub fn hit_test(point: (i32, i32), size: (i32, i32), scale: f32, maximized: bool, bar: Bar) -> Hit {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let (px, py) = point;
    let (w, h) = size;
    if w <= 0 || h <= 0 || px < 0 || py < 0 || px >= w || py >= h {
        return Hit::Default;
    }

    // Edges and corners first: they win over the bar. At least one pixel.
    if !maximized {
        let edge = ((RESIZE_EDGE * scale).round() as i32).max(1);
        let left = px < edge;
        let right = px >= w - edge;
        let top = py < edge;
        let bottom = py >= h - edge;
        match (left, right, top, bottom) {
            (true, _, true, _) => return Hit::TopLeft,
            (_, true, true, _) => return Hit::TopRight,
            (true, _, _, true) => return Hit::BottomLeft,
            (_, true, _, true) => return Hit::BottomRight,
            (true, ..) => return Hit::Left,
            (_, true, ..) => return Hit::Right,
            (_, _, true, _) => return Hit::Top,
            (.., true) => return Hit::Bottom,
            _ => {}
        }
    }

    // Below the bar: the page.
    let x = px as f32 / scale;
    let y = py as f32 / scale;
    let width = w as f32 / scale;
    if y >= TITLEBAR_HEIGHT {
        return Hit::Default;
    }

    // The maximize button, then everything else that is a button.
    let (max_left, max_right) = max_button_span(width);
    if (max_left..max_right).contains(&x) {
        return Hit::MaxButton;
    }
    if on_button(x, width, bar) {
        Hit::Default
    } else {
        Hit::Caption
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: Bar = Bar { main: true };
    const LOGIN: Bar = Bar { main: false };
    /// A 1280x800 window at 100 %.
    const SIZE: (i32, i32) = (1280, 800);

    fn at(p: (i32, i32)) -> Hit {
        hit_test(p, SIZE, 1.0, false, MAIN)
    }

    #[test]
    fn the_four_edges_and_corners_resize() {
        assert_eq!(at((0, 400)), Hit::Left);
        assert_eq!(at((1279, 400)), Hit::Right);
        assert_eq!(at((640, 799)), Hit::Bottom);
        assert_eq!(at((640, 0)), Hit::Top);
        assert_eq!(at((0, 0)), Hit::TopLeft);
        assert_eq!(at((1279, 0)), Hit::TopRight);
        assert_eq!(at((0, 799)), Hit::BottomLeft);
        assert_eq!(at((1279, 799)), Hit::BottomRight);
    }

    #[test]
    fn the_edge_is_five_logical_pixels_wide() {
        assert_eq!(at((4, 400)), Hit::Left);
        assert_ne!(at((5, 400)), Hit::Left);
        assert_eq!(at((1275, 400)), Hit::Right);
        assert_ne!(at((1274, 400)), Hit::Right);
        // On the bar the top five pixels still resize, the sixth is the bar.
        assert_eq!(at((640, 4)), Hit::Top);
        assert_eq!(at((640, 5)), Hit::Caption);
    }

    #[test]
    fn the_edge_follows_the_scale() {
        // 150 %: 5 logical pixels are 8 physical (7.5 rounds up).
        let hit = |p| hit_test(p, (1920, 1200), 1.5, false, MAIN);
        assert_eq!(hit((7, 600)), Hit::Left);
        assert_ne!(hit((8, 600)), Hit::Left);
        // 200 %: 10 physical pixels.
        let hit = |p| hit_test(p, (2560, 1600), 2.0, false, MAIN);
        assert_eq!(hit((9, 800)), Hit::Left);
        assert_ne!(hit((10, 800)), Hit::Left);
    }

    #[test]
    fn a_maximized_window_has_no_edges() {
        let hit = |p| hit_test(p, SIZE, 1.0, true, MAIN);
        assert_eq!(hit((0, 400)), Hit::Default);
        assert_eq!(hit((1279, 799)), Hit::Default);
        // The top row is the bar again.
        assert_eq!(hit((640, 0)), Hit::Caption);
        assert_eq!(
            hit((1279, 0)),
            Hit::Default,
            "the close button touches the corner"
        );
    }

    #[test]
    fn the_maximize_button_is_the_middle_of_the_three() {
        // Buttons from the right: close 1244..1280, maximize 1208..1244,
        // minimize 1172..1208.
        assert_eq!(at((1208, 16)), Hit::MaxButton);
        assert_eq!(at((1243, 16)), Hit::MaxButton);
        assert_eq!(at((1244, 16)), Hit::Default, "close");
        assert_eq!(at((1207, 16)), Hit::Default, "minimize");
        assert_eq!(max_button_span(1280.0), (1208.0, 1244.0));
    }

    #[test]
    fn the_maximize_button_scales_with_the_window() {
        // 200 %: the same button, twice the pixels.
        let hit = |p| hit_test(p, (2560, 1600), 2.0, false, MAIN);
        assert_eq!(hit((2416, 32)), Hit::MaxButton);
        assert_eq!(hit((2487, 32)), Hit::MaxButton);
        assert_eq!(hit((2488, 32)), Hit::Default);
        assert_eq!(hit((2415, 32)), Hit::Default);
    }

    #[test]
    fn the_button_follows_the_window_width() {
        let hit = |w| hit_test((w - 40, 16), (w, 800), 1.0, false, MAIN);
        assert_eq!(hit(940), Hit::MaxButton);
        assert_eq!(hit(1920), Hit::MaxButton);
    }

    #[test]
    fn the_free_part_of_the_bar_drags() {
        assert_eq!(at((640, 16)), Hit::Caption);
        assert_eq!(at((300, 16)), Hit::Caption);
        assert_eq!(at((900, 31)), Hit::Caption);
        // The first row below the bar is the page.
        assert_eq!(at((640, 32)), Hit::Default);
    }

    #[test]
    fn buttons_arrows_inbox_and_help_are_not_the_bar() {
        // Arrows: 4..68.
        assert_eq!(at((6, 16)), Hit::Default);
        assert_eq!(at((67, 16)), Hit::Default);
        assert_eq!(at((68, 16)), Hit::Caption);
        // Right side: minimize, gap 18, help and inbox (36 each).
        // Window buttons start at 1172; the gap 1154..1172 is free.
        assert_eq!(at((1171, 16)), Hit::Caption);
        assert_eq!(at((1154, 16)), Hit::Caption);
        assert_eq!(at((1153, 16)), Hit::Default, "help");
        assert_eq!(at((1082, 16)), Hit::Default, "inbox");
        assert_eq!(at((1081, 16)), Hit::Caption);
    }

    #[test]
    fn the_login_bar_has_only_the_window_buttons() {
        let hit = |p| hit_test(p, SIZE, 1.0, false, LOGIN);
        assert_eq!(hit((6, 16)), Hit::Caption, "no arrows");
        assert_eq!(hit((1100, 16)), Hit::Caption, "no inbox or help");
        assert_eq!(hit((1171, 16)), Hit::Caption);
        assert_eq!(hit((1172, 16)), Hit::Default, "minimize");
        assert_eq!(hit((1243, 16)), Hit::MaxButton);
        assert_eq!(hit((1244, 16)), Hit::Default, "close");
        assert_eq!(hit((1208, 16)), Hit::MaxButton);
    }

    #[test]
    fn the_page_below_the_bar_belongs_to_iced() {
        assert_eq!(at((640, 400)), Hit::Default);
        assert_eq!(at((100, 200)), Hit::Default);
    }

    #[test]
    fn nothing_outside_or_without_size_is_ours() {
        assert_eq!(hit_test((-1, 10), SIZE, 1.0, false, MAIN), Hit::Default);
        assert_eq!(hit_test((10, -1), SIZE, 1.0, false, MAIN), Hit::Default);
        assert_eq!(hit_test((1280, 10), SIZE, 1.0, false, MAIN), Hit::Default);
        assert_eq!(hit_test((10, 800), SIZE, 1.0, false, MAIN), Hit::Default);
        // A minimized window has no client area.
        assert_eq!(hit_test((0, 0), (0, 0), 1.0, false, MAIN), Hit::Default);
    }

    #[test]
    fn a_bad_scale_counts_as_one() {
        for scale in [0.0, -2.0, f32::NAN, f32::INFINITY] {
            assert_eq!(hit_test((0, 400), SIZE, scale, false, MAIN), Hit::Left);
            assert_eq!(
                hit_test((1208, 16), SIZE, scale, false, MAIN),
                Hit::MaxButton
            );
        }
    }

    #[test]
    fn the_buttons_add_up_with_the_view() {
        // The view draws arrows (4 + 2 x 32), inbox and help (2 x 36), a
        // gap of 18 and three window buttons (3 x 36).
        assert_eq!(left_width(MAIN), 68.0);
        assert_eq!(left_width(LOGIN), 0.0);
        assert_eq!(
            WINDOW_BUTTONS_W + TITLEBAR_BUTTONS_GAP + INBOX_HELP_W,
            198.0
        );
    }
}
