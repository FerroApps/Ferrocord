//! Reproducible scroll benchmark for `--mock` (`FERROCORD_BENCH_SCROLL=1`).
//!
//! The chat of `#general` gets about 200 varied messages (text, code,
//! embeds, images, avatars) and its [`smooth`](super::smooth_scroll::smooth)
//! wrapper turns wheel notches on by itself: after [`WARMUP`] one notch every
//! [`NOTCH_EVERY`], [`LEG`] up, then [`LEG`] down, for
//! `FERROCORD_BENCH_SECS` seconds (default 30), then the app quits. The
//! notches are injected inside the widget, so the driver itself sends no
//! `Message`: whatever `update`/`view` runs is what scrolling costs. Pair it
//! with `FERROCORD_FRAME_STATS=1` to log `view()`/s, messages/s and the
//! render time per frame.

use std::sync::OnceLock;
use std::time::Duration;

/// Time for the first frames and images before scrolling starts.
pub const WARMUP: Duration = Duration::from_secs(2);
/// One wheel notch this often (a brisk, steady spin of the wheel).
pub const NOTCH_EVERY: Duration = Duration::from_millis(80);
/// Scrolling in one direction this long before turning back.
pub const LEG: Duration = Duration::from_secs(3);
const DEFAULT_SECS: u64 = 30;

/// Whether the benchmark runs (only ever in `--mock`).
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("FERROCORD_BENCH_SCROLL").is_ok_and(|v| !v.is_empty() && v != "0")
    })
}

/// How long the wheel spins.
pub fn duration() -> Duration {
    static SECS: OnceLock<u64> = OnceLock::new();
    Duration::from_secs(*SECS.get_or_init(|| {
        std::env::var("FERROCORD_BENCH_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|s| *s > 0)
            .unwrap_or(DEFAULT_SECS)
    }))
}

/// When the app quits, counted from its first frame.
pub fn quit_after() -> Duration {
    WARMUP + duration() + Duration::from_secs(1)
}

/// Notches due `elapsed` after the first frame, as wheel lines (`+1` up,
/// `-1` down), given that `sent` were already sent.
pub fn notches(elapsed: Duration, sent: u64) -> impl Iterator<Item = f32> {
    let due = elapsed
        .checked_sub(WARMUP)
        .filter(|t| *t < duration())
        .map_or(0, |t| (t.as_millis() / NOTCH_EVERY.as_millis()) as u64 + 1);
    let per_leg = (LEG.as_millis() / NOTCH_EVERY.as_millis()) as u64;
    (sent.min(due)..due).map(move |k| {
        if (k / per_leg).is_multiple_of(2) {
            1.0
        } else {
            -1.0
        }
    })
}

/// Whether the driver still needs frames.
pub fn running(elapsed: Duration) -> bool {
    elapsed < WARMUP + duration()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notches_wait_for_the_warmup_then_alternate_direction() {
        assert_eq!(notches(WARMUP / 2, 0).count(), 0);
        let first: Vec<f32> = notches(WARMUP, 0).collect();
        assert_eq!(first, vec![1.0]);
        // Half a leg later: still going up, and nothing is sent twice.
        let half: Vec<f32> = notches(WARMUP + LEG / 2, 1).collect();
        assert!(!half.is_empty() && half.iter().all(|d| *d == 1.0));
        let n = 1 + half.len() as u64;
        // The next leg goes down.
        let next: Vec<f32> = notches(WARMUP + LEG + NOTCH_EVERY, n).collect();
        assert_eq!(next.first(), Some(&1.0));
        assert_eq!(next.last(), Some(&-1.0));
        // Past the end nothing more is due.
        assert_eq!(notches(WARMUP + duration() * 2, 0).count(), 0);
        assert!(!running(WARMUP + duration()));
    }
}
