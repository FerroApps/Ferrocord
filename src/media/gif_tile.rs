//! On-disk format of a decoded GIF-picker tile: the frames exactly as the
//! picker draws them (already scaled to the tile, already decimated to the
//! `Class::Picker` limits), deflate-compressed.
//!
//! Re-opening the picker then costs a file read and an inflate per tile
//! instead of a full GIF decode and resize (see `app::gif_anim`). The file
//! holds pixels only: no URL, name or other personal data.
//!
//! Layout (little endian): `b"FCT1"`, frame count `u32`, then per frame
//! `width u32, height u32, delay_us u32`, then one deflate stream of every
//! frame's RGBA pixels back to back.

use std::io::{Read, Write};
use std::time::Duration;

use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;

const MAGIC: &[u8; 4] = b"FCT1";
/// Frames wider or taller than this are refused (tiles are ~200 px).
const MAX_SIDE: u32 = 2048;

/// One frame: width, height, RGBA pixels, delay.
pub type TileFrame = (u32, u32, Vec<u8>, Duration);

/// Encodes frames to the tile format. `None` for no frames or a frame
/// whose pixel buffer does not match its size.
pub fn encode<'a>(
    frames: impl IntoIterator<Item = (u32, u32, &'a [u8], Duration)>,
) -> Option<Vec<u8>> {
    let frames: Vec<_> = frames.into_iter().collect();
    if frames.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(8 + frames.len() * 12);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&u32::try_from(frames.len()).ok()?.to_le_bytes());
    for (w, h, px, d) in &frames {
        if *w == 0 || *h == 0 || px.len() != (*w as usize) * (*h as usize) * 4 {
            return None;
        }
        let us = u32::try_from(d.as_micros()).unwrap_or(u32::MAX);
        for v in [*w, *h, us] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    // Level 1: tiles are written once and read often; the fastest level
    // still shrinks GIF-like pictures several times over.
    let mut z = DeflateEncoder::new(out, Compression::fast());
    for (_, _, px, _) in &frames {
        z.write_all(px).ok()?;
    }
    z.finish().ok()
}

/// Decodes a tile file. `None` when it is damaged, truncated or larger than
/// `max_frames` / `max_bytes` of pixels (a tile written under other limits
/// is a miss, never a huge allocation).
pub fn decode(bytes: &[u8], max_frames: usize, max_bytes: usize) -> Option<Vec<TileFrame>> {
    let rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let (count, mut rest) = rest.split_first_chunk::<4>()?;
    let count = u32::from_le_bytes(*count) as usize;
    if count == 0 || count > max_frames {
        return None;
    }
    let mut heads = Vec::with_capacity(count);
    let mut total = 0usize;
    for _ in 0..count {
        let (head, tail) = rest.split_first_chunk::<12>()?;
        rest = tail;
        let [w, h, us] =
            [0, 4, 8].map(|i| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]));
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
            return None;
        }
        let len = (w as usize) * (h as usize) * 4;
        total = total.checked_add(len)?;
        if total > max_bytes {
            return None;
        }
        heads.push((w, h, len, Duration::from_micros(u64::from(us))));
    }
    let mut z = DeflateDecoder::new(rest);
    let mut out = Vec::with_capacity(count);
    for (w, h, len, d) in heads {
        let mut px = vec![0u8; len];
        z.read_exact(&mut px).ok()?;
        out.push((w, h, px, d));
    }
    // Trailing pixels mean the header lied: refuse.
    let mut extra = [0u8; 1];
    if z.read(&mut extra).ok()? != 0 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames() -> Vec<TileFrame> {
        (0..3u8)
            .map(|n| {
                let px: Vec<u8> = (0..20 * 10 * 4)
                    .map(|i| (i as u8).wrapping_mul(n + 1))
                    .collect();
                (20, 10, px, Duration::from_millis(40 + u64::from(n)))
            })
            .collect()
    }

    fn enc(f: &[TileFrame]) -> Vec<u8> {
        encode(f.iter().map(|(w, h, px, d)| (*w, *h, px.as_slice(), *d))).unwrap()
    }

    #[test]
    fn round_trips_frames_and_delays() {
        let f = frames();
        let bytes = enc(&f);
        assert_eq!(decode(&bytes, 10, 1 << 20), Some(f));
    }

    #[test]
    fn flat_pictures_compress() {
        let f = vec![
            (
                200,
                150,
                vec![7u8; 200 * 150 * 4],
                Duration::from_millis(50)
            );
            10
        ];
        let bytes = enc(&f);
        assert!(bytes.len() < 200 * 150 * 4 / 20, "{}", bytes.len());
    }

    #[test]
    fn damaged_or_oversized_tiles_are_misses() {
        let bytes = enc(&frames());
        // Over the caller's limits.
        assert_eq!(decode(&bytes, 2, 1 << 20), None);
        assert_eq!(decode(&bytes, 10, 100), None);
        // Truncated pixels, wrong magic, empty.
        assert_eq!(decode(&bytes[..bytes.len() - 8], 10, 1 << 20), None);
        assert_eq!(decode(b"GIF89a....", 10, 1 << 20), None);
        assert_eq!(decode(b"", 10, 1 << 20), None);
        // Header promising fewer pixels than the stream holds.
        let mut lie = bytes.clone();
        lie[8] = 10; // first frame width 20 -> 10
        assert_eq!(decode(&lie, 10, 1 << 20), None);
        // Bad input to the encoder.
        assert_eq!(encode(std::iter::empty()), None);
        assert_eq!(encode([(2, 2, [0u8; 3].as_slice(), Duration::ZERO)]), None);
    }
}
