//! The Super Reaction effect: sparks flying out of the emoji, generated
//! here and played by `ui::anim_image` while the pill is hovered.

use std::time::Duration;

use super::anim::{Anim, from_rgba_frames};

/// Frame size, twice the drawn box for sharpness.
const W: u32 = 56;
const H: u32 = 44;
const FRAMES: u32 = 20;
const FRAME: Duration = Duration::from_millis(40);
const SPARKS: u32 = 10;
/// When the server names no colour.
const FALLBACK: u32 = 0xffd15c;

/// A looping burst in `colors` (`0xRRGGBB`).
pub fn sparkle(colors: &[u32]) -> Anim {
    let frames = (0..FRAMES)
        .map(|f| (W, H, frame(f, colors), FRAME))
        .collect();
    from_rgba_frames(frames)
}

fn frame(f: u32, colors: &[u32]) -> Vec<u8> {
    let mut px = vec![0u8; (W * H * 4) as usize];
    for s in 0..SPARKS {
        // Each spark runs the same path, out of step with the others.
        let t = ((f + s * 7) % FRAMES) as f32 / FRAMES as f32;
        let angle = s as f32 / SPARKS as f32 * std::f32::consts::TAU;
        let reach = 0.35 + 0.65 * t;
        let x = W as f32 / 2.0 + angle.cos() * reach * (W as f32 / 2.0 - 4.0);
        let y = H as f32 / 2.0 + angle.sin() * reach * (H as f32 / 2.0 - 4.0);
        let color = match colors.len() {
            0 => FALLBACK,
            n => colors[s as usize % n],
        };
        dot(&mut px, x, y, 3.5 * (1.0 - t) + 0.5, color, 1.0 - t);
    }
    px
}

/// A four-point star of radius `r`.
fn dot(px: &mut [u8], cx: f32, cy: f32, r: f32, color: u32, alpha: f32) {
    let [_, red, green, blue] = color.to_be_bytes();
    let reach = r.ceil() as i32;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (x, y) = (cx as i32 + dx, cy as i32 + dy);
            if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 {
                continue;
            }
            let (ax, ay) = (dx.abs() as f32, dy.abs() as f32);
            if ax + ay + 2.0 * ax.min(ay) > r {
                continue;
            }
            let i = ((y as u32 * W + x as u32) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[red, green, blue, (alpha * 255.0) as u8]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_burst_moves_and_uses_the_colours() {
        let a = sparkle(&[0xff0000]);
        assert_eq!(a.frames.len(), FRAMES as usize);
        assert_eq!(a.total, FRAME * FRAMES);
        assert_ne!(frame(0, &[]), frame(5, &[]));
        let px = frame(0, &[0xff0000]);
        assert!(px.chunks(4).any(|p| p[3] > 0));
        assert!(
            px.chunks(4)
                .filter(|p| p[3] > 0)
                .all(|p| p[..3] == [255, 0, 0])
        );
    }
}
