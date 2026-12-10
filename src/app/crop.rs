//! Cropping a picture to a square before it is uploaded: the geometry of
//! the crop (pure) and the decoding and encoding, which the app runs in
//! `spawn_blocking`.

use std::io::Cursor;

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::FilterType;
use image::{AnimationDecoder, DynamicImage, ImageDecoder};

use crate::app::anim::{Format, sniff};
use crate::i18n::tr;
use crate::net::extras::MAX_ICON_BYTES;

/// The closest zoom: never less than this many source pixels across.
const MIN_SIDE: f32 = 32.0;
const MAX_ZOOM: f32 = 10.0;
/// Largest picture and animation sides that are decoded.
const MAX_STILL_DIM: u32 = 8192;
const MAX_ANIM_DIM: u32 = 2048;
const MAX_ALLOC: u64 = 320 * 1024 * 1024;
const MAX_FRAMES: usize = 600;
/// Decoded pixels of all the frames of an animation together.
const MAX_ANIM_PIXELS: u64 = 256 * 1024 * 1024;
/// Largest side of what is uploaded.
const STILL_OUT: u32 = 1024;
const ANIM_OUT: u32 = 512;
/// Outputs over the upload limit are halved down to this.
const SMALLEST_OUT: u32 = 64;
/// Largest side of the picture drawn in the dialog.
const SHOWN_DIM: u32 = 2048;

/// Which square of a `width` x `height` picture is kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crop {
    width: u32,
    height: u32,
    zoom: f32,
    /// Centre of the square, in source pixels.
    x: f32,
    y: f32,
}

impl Crop {
    /// The largest centred square.
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        Self {
            width,
            height,
            zoom: 1.0,
            x: width as f32 / 2.0,
            y: height as f32 / 2.0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new(self.width, self.height);
    }

    fn short(&self) -> f32 {
        self.width.min(self.height) as f32
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn max_zoom(&self) -> f32 {
        (self.short() / MIN_SIDE).clamp(1.0, MAX_ZOOM)
    }

    fn side(&self) -> f32 {
        self.short() / self.zoom
    }

    /// Zooms around the centre of the square.
    pub fn set_zoom(&mut self, zoom: f32) {
        if zoom.is_finite() {
            self.zoom = zoom.clamp(1.0, self.max_zoom());
            self.clamp();
        }
    }

    /// Moves the picture under the square by fractions of the square's side:
    /// positive values move it right and down.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        if dx.is_finite() && dy.is_finite() {
            self.x -= dx * self.side();
            self.y -= dy * self.side();
            self.clamp();
        }
    }

    /// The square never leaves the picture.
    fn clamp(&mut self) {
        let half = self.side() / 2.0;
        self.x = self.x.clamp(half, self.width as f32 - half);
        self.y = self.y.clamp(half, self.height as f32 - half);
    }

    /// `(x, y, side)` in source pixels.
    pub fn rect(&self) -> (u32, u32, u32) {
        let short = self.width.min(self.height);
        let side = (self.side().round() as u32).clamp(1, short);
        let at = |centre: f32, size: u32| {
            let start = (centre - side as f32 / 2.0).round().max(0.0) as u32;
            start.min(size - side)
        };
        (at(self.x, self.width), at(self.y, self.height), side)
    }

    /// Where the whole picture is drawn, as `(x, y, width, height)` in units
    /// of the square's side, from the square's top left corner.
    pub fn placement(&self) -> (f32, f32, f32, f32) {
        let side = self.side();
        (
            0.5 - self.x / side,
            0.5 - self.y / side,
            self.width as f32 / side,
            self.height as f32 / side,
        )
    }
}

/// A picture ready to be cropped.
#[derive(Clone)]
pub struct Opened {
    /// Size of the picture as it is shown, after its EXIF orientation.
    pub width: u32,
    pub height: u32,
    /// What the dialog draws, no larger than `SHOWN_DIM`.
    pub shown: image::RgbaImage,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Opened")
    }
}

/// A cropped picture.
pub struct Cropped {
    /// PNG, or GIF if the source was animated.
    pub bytes: Vec<u8>,
    /// The first frame of `bytes`.
    pub first: image::RgbaImage,
}

fn unreadable() -> String {
    tr("That image format could not be read.").to_owned()
}

fn too_large() -> String {
    tr("That image is too large to convert.").to_owned()
}

fn failed() -> String {
    tr("The image could not be converted.").to_owned()
}

fn check(width: u32, height: u32, max: u32) -> Result<(), String> {
    if width == 0 || height == 0 || width > max || height > max {
        return Err(too_large());
    }
    Ok(())
}

/// The frames of a GIF, APNG or animated WebP; `None` for anything else.
fn animation(bytes: &[u8]) -> Result<Option<image::Frames<'_>>, String> {
    let cur = Cursor::new(bytes);
    // JPEG is not sniffed: like junk, it is left to `still`.
    let Some(format) = sniff(bytes) else {
        return Ok(None);
    };
    match format {
        Format::Gif => {
            let d = GifDecoder::new(cur).map_err(|_| unreadable())?;
            let (w, h) = d.dimensions();
            check(w, h, MAX_ANIM_DIM)?;
            Ok(Some(d.into_frames()))
        }
        Format::Png => {
            let d = PngDecoder::new(cur).map_err(|_| unreadable())?;
            if !d.is_apng().unwrap_or(false) {
                return Ok(None);
            }
            let (w, h) = d.dimensions();
            check(w, h, MAX_ANIM_DIM)?;
            let a = d.apng().map_err(|_| unreadable())?;
            Ok(Some(a.into_frames()))
        }
        Format::Webp => {
            let d = WebPDecoder::new(cur).map_err(|_| unreadable())?;
            if !d.has_animation() {
                return Ok(None);
            }
            let (w, h) = d.dimensions();
            check(w, h, MAX_ANIM_DIM)?;
            Ok(Some(d.into_frames()))
        }
    }
}

/// A still picture, turned as its EXIF orientation says.
fn still(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| unreadable())?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| unreadable())?;
    let (w, h) = decoder.dimensions();
    check(w, h, MAX_STILL_DIM)?;
    let orientation = decoder.orientation().map_err(|_| unreadable())?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| unreadable())?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Reads a picture for the crop dialog.
pub fn open(bytes: &[u8]) -> Result<Opened, String> {
    let img = match animation(bytes)? {
        Some(mut frames) => {
            let first = frames
                .next()
                .ok_or_else(unreadable)?
                .map_err(|_| unreadable())?;
            DynamicImage::ImageRgba8(first.into_buffer())
        }
        None => still(bytes)?,
    };
    let (width, height) = (img.width(), img.height());
    let shown = if width.max(height) > SHOWN_DIM {
        img.thumbnail(SHOWN_DIM, SHOWN_DIM).into_rgba8()
    } else {
        img.into_rgba8()
    };
    Ok(Opened {
        width,
        height,
        shown,
    })
}

/// Cuts the square of `crop` out of the picture, keeping an animation
/// animated, in a file small enough to upload.
pub fn render(bytes: &[u8], crop: Crop) -> Result<Cropped, String> {
    // A GIF or APNG of one frame is a still picture.
    if let Some(mut frames) = animation(bytes)?
        && frames.next().is_some()
        && frames.next().is_some()
    {
        return render_animation(bytes, crop);
    }
    let (x, y, side) = crop.rect();
    let square = still(bytes)?.crop_imm(x, y, side, side);
    let mut size = side.min(STILL_OUT);
    loop {
        let img = if size == side {
            square.to_rgba8()
        } else {
            square
                .resize_exact(size, size, FilterType::Lanczos3)
                .into_rgba8()
        };
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)
            .map_err(|_| failed())?;
        let out = out.into_inner();
        if out.len() <= MAX_ICON_BYTES {
            return Ok(Cropped {
                bytes: out,
                first: img,
            });
        }
        if size <= SMALLEST_OUT {
            return Err(too_large());
        }
        size /= 2;
    }
}

fn render_animation(bytes: &[u8], crop: Crop) -> Result<Cropped, String> {
    let (x, y, side) = crop.rect();
    // A square GIF that is kept whole is sent as it is.
    if sniff(bytes) == Some(Format::Gif)
        && (side, side) == (crop.width, crop.height)
        && side <= STILL_OUT
        && bytes.len() <= MAX_ICON_BYTES
    {
        return Ok(Cropped {
            bytes: bytes.to_vec(),
            first: open(bytes)?.shown,
        });
    }
    let mut size = side.min(ANIM_OUT);
    loop {
        let cropped = encode_frames(bytes, (x, y, side), size)?;
        if cropped.bytes.len() <= MAX_ICON_BYTES {
            return Ok(cropped);
        }
        if size <= SMALLEST_OUT {
            return Err(too_large());
        }
        size /= 2;
    }
}

/// One frame at a time, so only one is held decoded. Delays are kept.
fn encode_frames(
    bytes: &[u8],
    (x, y, side): (u32, u32, u32),
    size: u32,
) -> Result<Cropped, String> {
    let frames = animation(bytes)?.ok_or_else(unreadable)?;
    let mut out = Vec::new();
    let mut first = None;
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 10);
        enc.set_repeat(Repeat::Infinite).map_err(|_| failed())?;
        let mut pixels = 0u64;
        for (n, frame) in frames.enumerate() {
            let frame = frame.map_err(|_| unreadable())?;
            let delay = frame.delay();
            let buf = frame.into_buffer();
            pixels += u64::from(buf.width()) * u64::from(buf.height());
            if n >= MAX_FRAMES || pixels > MAX_ANIM_PIXELS {
                return Err(too_large());
            }
            let square = image::imageops::crop_imm(&buf, x, y, side, side).to_image();
            let img = if size == side {
                square
            } else {
                image::imageops::resize(&square, size, size, FilterType::Triangle)
            };
            if first.is_none() {
                first = Some(img.clone());
            }
            enc.encode_frame(image::Frame::from_parts(img, 0, 0, delay))
                .map_err(|_| failed())?;
        }
    }
    let first = first.ok_or_else(unreadable)?;
    Ok(Cropped { bytes: out, first })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(w: u32, h: u32) -> image::RgbaImage {
        // Red on the left half, blue on the right.
        image::RgbaImage::from_fn(w, h, |x, _| {
            if x < w / 2 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            }
        })
    }

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        rgba(w, h)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn gif(w: u32, h: u32, delays: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            for ms in delays {
                let delay = image::Delay::from_numer_denom_ms(*ms, 1);
                enc.encode_frame(image::Frame::from_parts(rgba(w, h), 0, 0, delay))
                    .unwrap();
            }
        }
        out
    }

    #[test]
    fn starts_as_the_largest_centred_square() {
        assert_eq!(Crop::new(400, 200).rect(), (100, 0, 200));
        assert_eq!(Crop::new(200, 400).rect(), (0, 100, 200));
        assert_eq!(Crop::new(301, 300).rect().2, 300);
    }

    #[test]
    fn panning_stops_at_the_edges() {
        let mut wide = Crop::new(400, 200);
        wide.pan(10.0, 10.0);
        assert_eq!(wide.rect(), (0, 0, 200));
        wide.pan(-10.0, -10.0);
        assert_eq!(wide.rect(), (200, 0, 200));
        let mut tall = Crop::new(200, 400);
        tall.pan(-10.0, 0.25);
        assert_eq!(tall.rect(), (0, 50, 200));
        tall.pan(f32::NAN, 0.0);
        assert_eq!(tall.rect(), (0, 50, 200));
    }

    #[test]
    fn zoom_is_limited_and_never_leaves_the_picture() {
        let mut c = Crop::new(640, 320);
        c.set_zoom(2.0);
        assert_eq!(c.rect(), (240, 80, 160));
        c.pan(-100.0, -100.0);
        assert_eq!(c.rect(), (480, 160, 160));
        // Zooming out pulls the square back inside.
        c.set_zoom(1.0);
        assert_eq!(c.rect(), (320, 0, 320));
        c.set_zoom(0.1);
        assert_eq!(c.zoom(), 1.0);
        c.set_zoom(1000.0);
        assert_eq!(c.zoom(), 10.0);
        assert_eq!(c.rect().2, 32);
        c.reset();
        assert_eq!(c.rect(), (160, 0, 320));
        // A tiny picture cannot be zoomed.
        let mut tiny = Crop::new(20, 10);
        tiny.set_zoom(5.0);
        assert_eq!((tiny.zoom(), tiny.rect()), (1.0, (5, 0, 10)));
    }

    #[test]
    fn placement_matches_the_square() {
        let (x, y, w, h) = Crop::new(400, 200).placement();
        assert_eq!((x, y, w, h), (-0.5, 0.0, 2.0, 1.0));
    }

    #[test]
    fn a_still_picture_is_cut_where_asked() {
        let source = png(40, 20);
        let o = open(&source).unwrap();
        assert_eq!((o.width, o.height), (40, 20));
        let mut c = Crop::new(o.width, o.height);
        c.pan(-1.0, 0.0);
        let out = render(&source, c).unwrap();
        assert!(out.bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_eq!(out.first.dimensions(), (20, 20));
        assert!(out.first.pixels().all(|p| p.0 == [0, 0, 255, 255]));
    }

    #[test]
    fn an_animation_keeps_its_frames_and_delays() {
        let source = gif(40, 20, &[50, 120, 300]);
        let out = render(&source, Crop::new(40, 20)).unwrap();
        let d = GifDecoder::new(Cursor::new(&out.bytes)).unwrap();
        assert_eq!(d.dimensions(), (20, 20));
        let delays: Vec<_> = d
            .into_frames()
            .map(|f| std::time::Duration::from(f.unwrap().delay()).as_millis())
            .collect();
        assert_eq!(delays, [50, 120, 300]);
    }

    #[test]
    fn a_whole_square_gif_is_untouched() {
        let source = gif(16, 16, &[50, 50]);
        let out = render(&source, Crop::new(16, 16)).unwrap();
        assert_eq!(out.bytes, source);
    }

    #[test]
    fn junk_and_huge_animations_are_refused() {
        assert!(open(b"text").is_err());
        let wide = gif(MAX_ANIM_DIM + 1, 1, &[50, 50]);
        assert!(open(&wide).is_err());
    }
}
