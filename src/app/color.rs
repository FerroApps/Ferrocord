//! Colour maths for the colour picker: `0xRRGGBB`, its hex code and HSV.

/// `#RRGGBB` (the `#` is optional).
pub fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}

/// The `#RRGGBB` code of a colour.
pub fn to_hex(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0xff_ffff)
}

/// The two profile theme colours as they will be saved. One not picked keeps
/// the saved one, or else copies the other: Discord needs both.
pub fn theme_pair(
    first: Option<u32>,
    second: Option<u32>,
    saved: Option<(u32, u32)>,
) -> Option<(u32, u32)> {
    let first = first.or(saved.map(|c| c.0));
    let second = second.or(saved.map(|c| c.1));
    first.or(second).zip(second.or(first))
}

/// Hue in degrees (`0..=360`), saturation and value (`0..=1`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    /// Greys get hue 0, and black also saturation 0.
    pub fn from_rgb(rgb: u32) -> Self {
        let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
        let (r, g, b) = (channel(16), channel(8), channel(0));
        let max = r.max(g).max(b);
        let d = max - r.min(g).min(b);
        let h = if d <= 0.0 {
            0.0
        } else if max <= r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max <= g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        Self {
            h: h * 60.0,
            s: if max <= 0.0 { 0.0 } else { d / max },
            v: max,
        }
    }

    pub fn to_rgb(self) -> u32 {
        let h = self.h.rem_euclid(360.0) / 60.0;
        let c = self.v * self.s;
        let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
        let m = self.v - c;
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let byte = |q: f32| ((q + m).clamp(0.0, 1.0) * 255.0).round() as u32;
        (byte(r) << 16) | (byte(g) << 8) | byte(b)
    }

    /// The picker position for `rgb`, coming from this one. A colour does not
    /// always say where it was picked (a grey has no hue, black no saturation
    /// either), so what it cannot tell is kept and the markers do not jump.
    pub fn follow(self, rgb: u32) -> Self {
        if self.to_rgb() == rgb {
            return self;
        }
        let mut next = Self::from_rgb(rgb);
        if next.v <= 0.0 {
            next.h = self.h;
            next.s = self.s;
        } else if next.s <= 0.0 {
            next.h = self.h;
        }
        next
    }

    /// A point of the saturation/value square, as fractions from its top left.
    pub fn at_square(self, x: f32, y: f32) -> Self {
        Self {
            s: x.clamp(0.0, 1.0),
            v: 1.0 - y.clamp(0.0, 1.0),
            ..self
        }
    }

    /// A point of the hue bar, as a fraction from its left.
    pub fn at_hue(self, x: f32) -> Self {
        Self {
            h: x.clamp(0.0, 1.0) * 360.0,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_six_hex_digits() {
        assert_eq!(parse_hex("#5865F2"), Some(0x5865F2));
        assert_eq!(parse_hex(" 000000 "), Some(0));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("+12345"), None);
        assert_eq!(parse_hex("zzzzzz"), None);
        assert_eq!(to_hex(0x00_0aff), "#000AFF");
        assert_eq!(parse_hex(&to_hex(0xEB459E)), Some(0xEB459E));
    }

    #[test]
    fn a_theme_always_has_both_colors() {
        assert_eq!(theme_pair(None, None, None), None);
        assert_eq!(theme_pair(None, None, Some((1, 2))), Some((1, 2)));
        assert_eq!(theme_pair(Some(3), None, Some((1, 2))), Some((3, 2)));
        assert_eq!(theme_pair(None, Some(4), None), Some((4, 4)));
    }

    #[test]
    fn primaries_have_their_hue() {
        for (rgb, h) in [(0xff0000, 0.0), (0x00ff00, 120.0), (0x0000ff, 240.0)] {
            assert_eq!(Hsv::from_rgb(rgb), Hsv { h, s: 1.0, v: 1.0 });
            assert_eq!(Hsv { h, s: 1.0, v: 1.0 }.to_rgb(), rgb);
        }
        // Both ends of the hue bar are red.
        assert_eq!(Hsv::from_rgb(0xff0000).at_hue(1.0).to_rgb(), 0xff0000);
    }

    #[test]
    fn rgb_survives_the_round_trip() {
        for r in (0..=255u32).step_by(15) {
            for g in (0..=255u32).step_by(15) {
                for b in (0..=255u32).step_by(15) {
                    let rgb = (r << 16) | (g << 8) | b;
                    assert_eq!(Hsv::from_rgb(rgb).to_rgb(), rgb, "{rgb:06x}");
                }
            }
        }
    }

    #[test]
    fn greys_and_black_keep_the_picked_hue() {
        let blue = Hsv {
            h: 200.0,
            s: 0.5,
            v: 0.8,
        };
        let grey = blue.follow(0x808080);
        assert_eq!((grey.h, grey.s), (200.0, 0.0));
        let black = blue.follow(0x000000);
        assert_eq!((black.h, black.s, black.v), (200.0, 0.5, 0.0));
        // Another colour replaces everything.
        assert_eq!(blue.follow(0xff0000), Hsv::from_rgb(0xff0000));
    }

    #[test]
    fn dragging_through_grey_and_black_does_not_move_the_markers() {
        let start = Hsv::from_rgb(0x5865f2);
        for (x, y) in [(0.0, 0.3), (0.7, 1.0), (0.0, 1.0)] {
            let picked = start.at_square(x, y);
            // The app hands back the colour the picker sent.
            assert_eq!(picked.follow(picked.to_rgb()), picked);
        }
        // The hue bar moves on a grey even though the colour does not.
        let grey = start.at_square(0.0, 0.5).at_hue(0.25);
        assert_eq!(grey.follow(grey.to_rgb()).h, 90.0);
    }
}
