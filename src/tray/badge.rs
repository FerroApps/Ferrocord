//! The mention count drawn over the Windows taskbar button: a red disc with
//! `1`..`9` or `9+`, as straight-alpha BGRA pixels.

const RED: [u8; 4] = [0x43, 0x3f, 0xf2, 0xff];
const WHITE: [u8; 4] = [0xff; 4];

/// 3x5 glyphs, one row per byte, bit 2 on the left.
const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];
const PLUS: [u8; 5] = [0, 2, 7, 2, 0];

fn glyphs(count: u32) -> Vec<[u8; 5]> {
    match DIGITS.get(count as usize) {
        Some(d) => vec![*d],
        None => vec![DIGITS[9], PLUS],
    }
}

/// `size` x `size` BGRA pixels of the badge for `count`.
pub fn bgra(count: u32, size: u32) -> Vec<u8> {
    let text = glyphs(count);
    // Glyphs are 3 cells wide with one cell between them.
    let cells = text.len() as u32 * 4 - 1;
    let scale = (size / 8).max(1);
    let left = size.saturating_sub(cells * scale) / 2;
    let top = size.saturating_sub(5 * scale) / 2;
    let lit = |x: u32, y: u32| {
        if x < left || y < top {
            return false;
        }
        let (cx, cy) = ((x - left) / scale, (y - top) / scale);
        let (glyph, column) = ((cx / 4) as usize, cx % 4);
        column < 3
            && text
                .get(glyph)
                .and_then(|g| g.get(cy as usize))
                .is_some_and(|row| row & (4 >> column) != 0)
    };
    let radius = size as f32 / 2.0;
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - radius, y as f32 + 0.5 - radius);
            let pixel = if dx * dx + dy * dy > radius * radius {
                [0; 4]
            } else if lit(x, y) {
                WHITE
            } else {
                RED
            };
            data.extend_from_slice(&pixel);
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(data: &[u8], size: usize, x: usize, y: usize) -> [u8; 4] {
        let o = (y * size + x) * 4;
        [data[o], data[o + 1], data[o + 2], data[o + 3]]
    }

    #[test]
    fn a_round_red_badge_with_a_white_number() {
        let one = bgra(1, 16);
        assert_eq!(one.len(), 16 * 16 * 4);
        assert_eq!(pixel(&one, 16, 0, 0), [0; 4], "corners are clear");
        assert_eq!(pixel(&one, 16, 8, 1), RED);
        // The stem of the "1": middle column of a 6x10 glyph at (5, 3).
        assert_eq!(pixel(&one, 16, 7, 7), WHITE);
        assert_ne!(bgra(2, 16), one);
    }

    #[test]
    fn large_counts_read_nine_plus() {
        assert_eq!(glyphs(9).len(), 1);
        assert_eq!(bgra(10, 32), bgra(500, 32));
        assert_eq!(glyphs(10), [DIGITS[9], PLUS]);
    }
}
