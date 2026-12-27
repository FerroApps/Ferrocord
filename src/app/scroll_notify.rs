//! Which scroll positions the app needs to hear about.
//!
//! A scrollable's `on_scroll` runs on every frame of a (smooth) scroll, and
//! each `Message` it publishes costs a full `update` + `view()` rebuild. The
//! views pass `on_scroll_maybe` a closure built from these pure decisions,
//! with the state they need captured at `view` time, so a scroll only
//! reaches `update` when it can change something: a page to load, a member
//! row window to draw or subscribe to, a GIF tile to decode or drop.

use std::ops::Range;

use super::gif_anim::{KEEP_MARGIN, LOAD_MARGIN, Tile, near_view};
use super::members::RowMetrics;

/// Load older messages when the top is this close (logical px).
pub const OLDER_MARGIN: f32 = 400.0;
/// Load newer messages (detached window) when the bottom is this close.
pub const NEWER_MARGIN: f32 = 200.0;

/// What the open channel could load at either end, as `update` would see it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChatEdges {
    /// Older history exists and no page is loading.
    pub older: bool,
    /// Newer messages exist (a jump detached the window) and no page is
    /// loading.
    pub newer: bool,
}

/// Whether a chat scrolled to `from_top` / `from_bottom` (distances to the
/// ends of the content) should reach `update` to load a page.
pub fn chat_wants_load(edges: ChatEdges, from_top: f32, from_bottom: f32) -> bool {
    (edges.older && from_top < OLDER_MARGIN) || (edges.newer && from_bottom < NEWER_MARGIN)
}

/// Whether scrolling the member list from `before` to `after` (`(offset,
/// height)`) changes the rows drawn (with `overscan`) or the rows the
/// subscription asks for.
pub fn members_changed(
    rows: RowMetrics,
    headers: &[usize],
    len: usize,
    before: (f32, f32),
    after: (f32, f32),
    overscan: usize,
) -> bool {
    let window = |(y, h): (f32, f32), overscan| -> Range<usize> {
        rows.window(headers, len, y, h, overscan)
    };
    window(before, overscan) != window(after, overscan) || window(before, 0) != window(after, 0)
}

/// Whether scrolling the GIF grid from `before` to `after` changes the
/// tiles near the view (the ones to decode or to keep).
pub fn gifs_changed(tiles: &[Tile], before: f32, after: f32) -> bool {
    [LOAD_MARGIN, KEEP_MARGIN]
        .into_iter()
        .any(|m| near_view(tiles, before, m) != near_view(tiles, after, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: RowMetrics = RowMetrics {
        top_pad: 16.0,
        member: 44.0,
        header: 40.0,
    };

    #[test]
    fn the_chat_reaches_update_only_near_an_edge_with_something_to_load() {
        let both = ChatEdges {
            older: true,
            newer: true,
        };
        // Far from both ends: nothing to do, however it scrolls.
        assert!(!chat_wants_load(both, 3000.0, 2000.0));
        // Near the top with older history.
        assert!(chat_wants_load(both, OLDER_MARGIN - 1.0, 2000.0));
        // Near the top, but the start was reached or a page is loading.
        let none = ChatEdges::default();
        assert!(!chat_wants_load(none, 10.0, 2000.0));
        // Near the bottom of a detached window.
        assert!(chat_wants_load(both, 3000.0, NEWER_MARGIN - 1.0));
        // At the newest messages already (not detached).
        let older_only = ChatEdges {
            older: true,
            newer: false,
        };
        assert!(!chat_wants_load(older_only, 3000.0, 0.0));
    }

    #[test]
    fn members_notify_when_the_row_window_changes() {
        let headers = [0, 5];
        let len = 1000;
        // A few pixels inside the same rows: nothing.
        assert!(!members_changed(
            ROWS,
            &headers,
            len,
            (500.0, 600.0),
            (505.0, 600.0),
            8
        ));
        // A whole row further: the window moves.
        assert!(members_changed(
            ROWS,
            &headers,
            len,
            (500.0, 600.0),
            (500.0 + ROWS.member, 600.0),
            8
        ));
        // A taller sidebar shows more rows.
        assert!(members_changed(
            ROWS,
            &headers,
            len,
            (500.0, 600.0),
            (500.0, 900.0),
            8
        ));
        // Scrolling 100 rows 4 px a frame (1100 frames) notifies when the
        // top or the bottom edge crosses a row: about twice a row.
        let mut changes = 0;
        let mut y = 0.0;
        while y < 44.0 * 100.0 {
            if members_changed(ROWS, &headers, len, (y, 600.0), (y + 4.0, 600.0), 8) {
                changes += 1;
            }
            y += 4.0;
        }
        assert!((100..=220).contains(&changes), "{changes}");
    }

    #[test]
    fn gifs_notify_when_the_tiles_near_the_view_change() {
        let tiles: Vec<Tile> = (0..40)
            .map(|i| Tile {
                col: i % 2,
                y: (i / 2) as f32 * 120.0,
                h: 114.0,
            })
            .collect();
        assert!(!gifs_changed(&tiles, 0.0, 1.0));
        assert!(gifs_changed(&tiles, 0.0, 600.0));
        let mut changes = 0;
        let mut y = 0.0;
        while y < 1200.0 {
            if gifs_changed(&tiles, y, y + 3.0) {
                changes += 1;
            }
            y += 3.0;
        }
        // About once a tile row per margin edge, not once a frame.
        assert!(changes > 0 && changes < 40, "{changes}");
    }
}
