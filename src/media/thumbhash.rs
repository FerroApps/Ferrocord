//! ThumbHash decoder (https://evanw.github.io/thumbhash/, public domain
//! algorithm): Discord sends one per image / video attachment
//! (`placeholder`, base64) so a blurred preview can be drawn while the real
//! picture loads. Decodes to at most 32 x 32 RGBA pixels.

use base64::Engine;

/// Decodes a base64 ThumbHash to `(width, height, rgba)`. `None` for
/// malformed input.
pub fn decode_base64(s: &str) -> Option<(u32, u32, Vec<u8>)> {
    // Discord sends standard base64, sometimes without padding.
    let t = s.trim().trim_end_matches('=');
    let hash = base64::engine::general_purpose::STANDARD_NO_PAD
        .decode(t)
        .ok()?;
    decode(&hash)
}

/// Approximate aspect ratio (width / height) stored in the hash.
fn aspect_ratio(h: &[u8]) -> f32 {
    let has_alpha = h[2] & 0x80 != 0;
    let l_max = if has_alpha { 5.0 } else { 7.0 };
    let l_min = f32::from(h[3] & 7);
    let landscape = h[4] & 0x80 != 0;
    let (lx, ly) = if landscape {
        (l_max, l_min)
    } else {
        (l_min, l_max)
    };
    if ly == 0.0 { 1.0 } else { lx / ly }
}

/// Decodes raw ThumbHash bytes to `(width, height, rgba)`.
// Index loops mirror the reference implementation line by line (the
// triangular coefficient walks index several arrays at once).
#[allow(clippy::needless_range_loop)]
pub fn decode(h: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if h.len() < 5 {
        return None;
    }
    let header24 = u32::from(h[0]) | (u32::from(h[1]) << 8) | (u32::from(h[2]) << 16);
    let header16 = u32::from(h[3]) | (u32::from(h[4]) << 8);
    let l_dc = (header24 & 63) as f32 / 63.0;
    let p_dc = ((header24 >> 6) & 63) as f32 / 31.5 - 1.0;
    let q_dc = ((header24 >> 12) & 63) as f32 / 31.5 - 1.0;
    let l_scale = ((header24 >> 18) & 31) as f32 / 31.0;
    let has_alpha = (header24 >> 23) != 0;
    let p_scale = ((header16 >> 3) & 63) as f32 / 63.0;
    let q_scale = ((header16 >> 9) & 63) as f32 / 63.0;
    let landscape = (header16 >> 15) != 0;
    let wide = if has_alpha { 5 } else { 7 };
    let lx = 3.max(if landscape { wide } else { header16 & 7 }) as usize;
    let ly = 3.max(if landscape { header16 & 7 } else { wide }) as usize;
    let (a_dc, a_scale) = if has_alpha {
        let b = *h.get(5)?;
        (f32::from(b & 15) / 15.0, f32::from(b >> 4) / 15.0)
    } else {
        (1.0, 0.0)
    };
    let ac_start = if has_alpha { 6 } else { 5 };
    let mut ac_index = 0usize;
    let mut channel = |nx: usize, ny: usize, scale: f32| -> Option<Vec<f32>> {
        let mut ac = Vec::new();
        for cy in 0..ny {
            let mut cx = usize::from(cy == 0);
            while cx * ny < nx * (ny - cy) {
                let byte = *h.get(ac_start + (ac_index >> 1))?;
                let nibble = (byte >> ((ac_index & 1) << 2)) & 15;
                ac.push((f32::from(nibble) / 7.5 - 1.0) * scale);
                ac_index += 1;
                cx += 1;
            }
        }
        Some(ac)
    };
    let l_ac = channel(lx, ly, l_scale)?;
    let p_ac = channel(3, 3, p_scale * 1.25)?;
    let q_ac = channel(3, 3, q_scale * 1.25)?;
    let a_ac = if has_alpha {
        channel(5, 5, a_scale)?
    } else {
        Vec::new()
    };

    let ratio = aspect_ratio(h);
    let (w, hh) = if ratio > 1.0 {
        (32usize, (32.0 / ratio).round().max(1.0) as usize)
    } else {
        ((32.0 * ratio).round().max(1.0) as usize, 32usize)
    };
    let nfx = lx.max(if has_alpha { 5 } else { 3 });
    let nfy = ly.max(if has_alpha { 5 } else { 3 });
    let mut fx = vec![0f32; nfx];
    let mut fy = vec![0f32; nfy];
    let mut out = Vec::with_capacity(w * hh * 4);
    let pi = std::f32::consts::PI;
    for y in 0..hh {
        for (cy, f) in fy.iter_mut().enumerate() {
            *f = (pi / hh as f32 * (y as f32 + 0.5) * cy as f32).cos();
        }
        for x in 0..w {
            for (cx, f) in fx.iter_mut().enumerate() {
                *f = (pi / w as f32 * (x as f32 + 0.5) * cx as f32).cos();
            }
            let (mut l, mut p, mut q, mut a) = (l_dc, p_dc, q_dc, a_dc);
            let mut j = 0;
            for cy in 0..ly {
                let fy2 = fy[cy] * 2.0;
                let mut cx = usize::from(cy == 0);
                while cx * ly < lx * (ly - cy) {
                    l += l_ac[j] * fx[cx] * fy2;
                    cx += 1;
                    j += 1;
                }
            }
            j = 0;
            for cy in 0..3 {
                let fy2 = fy[cy] * 2.0;
                for cx in usize::from(cy == 0)..3 - cy {
                    let f = fx[cx] * fy2;
                    p += p_ac[j] * f;
                    q += q_ac[j] * f;
                    j += 1;
                }
            }
            if has_alpha {
                j = 0;
                for cy in 0..5 {
                    let fy2 = fy[cy] * 2.0;
                    for cx in usize::from(cy == 0)..5 - cy {
                        a += a_ac[j] * fx[cx] * fy2;
                        j += 1;
                    }
                }
            }
            let b = l - 2.0 / 3.0 * p;
            let r = (3.0 * l - b + q) / 2.0;
            let g = r - q;
            for v in [r, g, b, a] {
                out.push((255.0 * v.clamp(0.0, 1.0)) as u8);
            }
        }
    }
    Some((w as u32, hh as u32, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 16x12 gradient (red left to right, green top to bottom, blue 128)
    /// encoded with the reference encoder; the expected pixels come from
    /// the reference decoder.
    const GRADIENT: &str = "4AcKPZxwd3dweHiIiHiIiHCACPd4";

    fn px(img: &(u32, u32, Vec<u8>), x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.0 + x) * 4) as usize;
        [img.2[i], img.2[i + 1], img.2[i + 2], img.2[i + 3]]
    }

    fn close(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1)
    }

    #[test]
    fn decodes_the_reference_vector() {
        let img = decode_base64(GRADIENT).unwrap();
        assert_eq!((img.0, img.1), (32, 23));
        assert_eq!(img.2.len(), 32 * 23 * 4);
        assert!(
            close(px(&img, 0, 0), [18, 23, 161, 255]),
            "{:?}",
            px(&img, 0, 0)
        );
        assert!(close(px(&img, 1, 0), [21, 25, 163, 255]));
        assert!(close(px(&img, 16, 11), [147, 118, 133, 255]));
        assert!(close(px(&img, 31, 22), [231, 236, 91, 255]));
        // Padding is optional.
        assert_eq!(decode_base64(&format!("{GRADIENT}==")), Some(img));
    }

    #[test]
    fn malformed_hashes_are_refused() {
        assert_eq!(decode_base64("!!"), None);
        assert_eq!(decode(&[1, 2, 3]), None);
        // A header that promises more AC bytes than there are.
        assert_eq!(decode(&[224, 7, 10, 61, 156]), None);
    }
}
