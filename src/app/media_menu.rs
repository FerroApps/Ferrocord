//! Right-click menu of images in the chat (attachments, embed images,
//! GIFs) and the image viewer's buttons: "Copy Image", "Save Image",
//! "Copy Link", "Open Link", like the official client.
//!
//! Copying downloads the original (Discord's CDN / media proxy through
//! the usual allowlisted media client), decodes its first frame to RGBA
//! off the UI thread and hands it to the clipboard owner thread
//! (`app::clipboard`). Saving asks for a path (portal dialog, Pictures
//! folder by default) and streams the original file there, never the
//! scaled preview the chat shows.

use std::path::{Path, PathBuf};

use iced::widget::image::Handle;
use iced::{Point, Task};

use super::clipboard::{self, Pixels};
use super::{App, Done, Message, Ui, input};
use crate::i18n::{tr, trf};
use crate::net::model::Attachment;

/// Largest original downloaded for "Copy Image".
pub const MAX_COPY_BYTES: usize = 64 * 1024 * 1024;
/// Largest file "Save Image" writes (Discord's own upload cap).
pub const MAX_SAVE_BYTES: u64 = 500 * 1024 * 1024;
/// Largest picture decoded for the clipboard (RGBA, ~200 MB).
pub const MAX_COPY_PIXELS: u64 = 50_000_000;
/// Longest default file name, in bytes.
const MAX_NAME_BYTES: usize = 180;

/// An image the menu acts on.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageRef {
    /// The original file to download (CDN or media proxy, full size).
    pub download: String,
    /// What "Copy Link" / "Open Link" use.
    pub link: String,
    /// Default file name for "Save Image".
    pub name: String,
    /// Cache key of what the chat shows (fallback for copying, mock).
    pub key: String,
}

impl std::fmt::Debug for ImageRef {
    /// URLs and file names are user content: never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ImageRef")
    }
}

impl ImageRef {
    /// An image attachment: the CDN original, its own file name.
    pub fn attachment(a: &Attachment, key: &str) -> Self {
        Self {
            download: a.url.clone(),
            link: a.url.clone(),
            name: file_name(&a.filename, &a.url, a.content_type.as_deref()),
            key: key.to_owned(),
        }
    }

    /// An embed image: `download` is the media proxy's full-size copy
    /// (the original host is never contacted), `link` the original URL.
    pub fn embed(download: &str, link: Option<&str>, key: &str) -> Self {
        let link = link.filter(|l| !l.is_empty()).unwrap_or(download);
        Self {
            download: download.to_owned(),
            link: link.to_owned(),
            name: file_name("", link, None),
            key: key.to_owned(),
        }
    }
}

/// The open image menu.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageMenu {
    pub image: ImageRef,
    pub at: Point,
}

#[derive(Debug, Clone)]
pub enum MediaUi {
    OpenMenu(ImageRef),
    CloseMenu,
    Copy(ImageRef),
    Save(ImageRef),
    /// "Save as" for any attachment: (CDN URL, file name).
    SaveFile(String, String),
    CopyLink(String),
    Open(String),
}

#[derive(Debug, Clone)]
pub enum MediaDone {
    Copied(Result<(), String>),
    /// The saved file's name, or why it failed; `Ok(None)`: cancelled.
    Saved(Result<Option<String>, String>),
    FileSaved(Result<Option<String>, String>),
}

// -- pure helpers -------------------------------------------------------------

/// Decodes `%XX` escapes (invalid ones stay as they are).
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && let Ok(v) = u8::from_str_radix(hex, 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The last path segment of `url`, without query or fragment, decoded.
fn url_file_name(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    // No path at all (just a host): no name.
    let Some((_, path)) = path.split_once('/') else {
        return String::new();
    };
    percent_decode(path.rsplit('/').next().unwrap_or_default())
}

/// `name` made safe as a file name on every desktop: no separators,
/// reserved or control characters, no leading/trailing dots or spaces,
/// bounded length.
fn sanitize(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.len() <= MAX_NAME_BYTES {
        return trimmed.to_owned();
    }
    // Keep the extension when shortening.
    let (stem, ext) = split_ext(trimmed);
    let room = MAX_NAME_BYTES.saturating_sub(ext.map_or(0, |e| e.len() + 1));
    let mut cut = room.min(stem.len());
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    match ext {
        Some(e) => format!("{}.{e}", &stem[..cut]),
        None => stem[..cut].to_owned(),
    }
}

fn split_ext(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.len() <= 5 => {
            (stem, Some(ext))
        }
        _ => (name, None),
    }
}

/// Image file extensions kept as they are.
const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "gif", "webp", "avif", "bmp", "tif", "tiff", "heic", "heif",
    "svg", "apng",
];

fn has_image_ext(name: &str) -> bool {
    split_ext(name)
        .1
        .is_some_and(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The extension of an `image/*` MIME type.
pub fn ext_for_mime(mime: &str) -> Option<&'static str> {
    let essence = mime.split(';').next().unwrap_or_default().trim();
    Some(match essence.to_ascii_lowercase().as_str() {
        "image/png" | "image/apng" => "png",
        "image/jpeg" | "image/jpg" | "image/pjpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/heic" => "heic",
        _ => return None,
    })
}

/// Default file name for saving: the attachment's own name, else the last
/// segment of the URL (query stripped, decoded), sanitized; an image
/// extension from the MIME type is added when the name has none. Never
/// empty.
pub fn file_name(hint: &str, url: &str, content_type: Option<&str>) -> String {
    let mut name = sanitize(hint);
    if name.is_empty() {
        name = sanitize(&url_file_name(url));
    }
    if name.is_empty() {
        name = "image".to_owned();
    }
    if !has_image_ext(&name)
        && let Some(ext) = content_type.and_then(ext_for_mime)
    {
        name = format!("{name}.{ext}");
    }
    name
}

/// The extension for a picture's detected format.
pub fn ext_for_format(f: image::ImageFormat) -> Option<&'static str> {
    Some(match f {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Avif => "avif",
        image::ImageFormat::Bmp => "bmp",
        image::ImageFormat::Tiff => "tiff",
        _ => return None,
    })
}

/// The path to write: `chosen`, plus the detected extension when the user
/// typed a name without one.
pub fn final_path(chosen: &Path, detected: Option<&str>) -> PathBuf {
    match (chosen.extension(), detected) {
        (None, Some(ext)) => chosen.with_extension(ext),
        _ => chosen.to_path_buf(),
    }
}

/// Where the save dialog opens: Pictures, else Downloads.
pub fn default_dir() -> Option<PathBuf> {
    let dirs = directories::UserDirs::new()?;
    dirs.picture_dir()
        .or(dirs.download_dir())
        .map(Path::to_path_buf)
}

/// First frame of an encoded image (PNG, JPEG, GIF, WebP...) as RGBA,
/// refusing decompression bombs.
pub fn first_frame(bytes: &[u8]) -> Result<Pixels, String> {
    let unreadable = || tr("The image could not be read.").to_owned();
    let open = || {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| unreadable())
    };
    let (w, h) = open()?.into_dimensions().map_err(|_| unreadable())?;
    check_size(w, h)?;
    let mut reader = open()?;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(MAX_COPY_PIXELS * 4 + 64 * 1024 * 1024);
    reader.limits(lim);
    let img = reader.decode().map_err(|_| unreadable())?.into_rgba8();
    let (w, h) = img.dimensions();
    Ok(Pixels {
        width: w as usize,
        height: h as usize,
        rgba: img.into_raw(),
    })
}

fn check_size(w: u32, h: u32) -> Result<(), String> {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_COPY_PIXELS {
        return Err(tr("The image is too large to copy.").to_owned());
    }
    Ok(())
}

/// Pixels of an already decoded / downloaded handle (what the chat shows).
pub fn handle_pixels(h: &Handle) -> Result<Pixels, String> {
    match h {
        Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } => {
            check_size(*width, *height)?;
            Ok(Pixels {
                width: *width as usize,
                height: *height as usize,
                rgba: pixels.to_vec(),
            })
        }
        Handle::Bytes(_, bytes) => first_frame(bytes),
        Handle::Path(..) => Err(tr("The image could not be read.").to_owned()),
    }
}

// -- app glue -----------------------------------------------------------------

/// Streams `url` into a fresh hidden file next to `chosen`, then renames it
/// into place (with the detected extension when the name had none).
async fn save_to(
    rest: crate::net::rest::RestClient,
    url: String,
    chosen: PathBuf,
) -> Result<String, String> {
    let failed = |_| tr("The file could not be saved.").to_owned();
    let dir = chosen
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let tmp = dir.join(format!(".ferrocord-save-{:08x}.part", fastrand::u32(..)));
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(failed)?;
    let result = async {
        rest.download_file(&url, file, MAX_SAVE_BYTES, |_, _| {})
            .await
            .map_err(|e| e.user_message())?;
        let detected = image::ImageReader::open(&tmp)
            .ok()
            .and_then(|r| r.with_guessed_format().ok())
            .and_then(|r| r.format())
            .and_then(ext_for_format);
        let target = final_path(&chosen, detected);
        std::fs::rename(&tmp, &target).map_err(failed)?;
        Ok(target
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default())
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

impl App {
    /// What the chat currently shows for `key`: the image, or the first
    /// frame of its animation.
    fn shown_handle(&self, key: &str) -> Option<Handle> {
        if let Some(a) = self.anim.cache.get(key)
            && let Some(f) = a.frames.first()
        {
            return Some(f.handle.clone());
        }
        self.images.get(key).cloned()
    }

    pub(super) fn update_media(&mut self, u: MediaUi) -> Task<Message> {
        match u {
            MediaUi::OpenMenu(image) => {
                self.close_overlays();
                self.profiles.popout = None;
                self.image_menu = Some(ImageMenu {
                    image,
                    at: input::cursor(),
                });
                Task::none()
            }
            MediaUi::CloseMenu => {
                self.image_menu = None;
                Task::none()
            }
            MediaUi::CopyLink(link) => {
                self.image_menu = None;
                iced::clipboard::write(link)
            }
            MediaUi::Open(link) => {
                self.image_menu = None;
                Task::done(Message::Ui(Ui::OpenUrl(link)))
            }
            MediaUi::Copy(img) => {
                self.image_menu = None;
                self.copy_image(img)
            }
            MediaUi::Save(img) => {
                self.image_menu = None;
                self.save_image(img)
            }
            MediaUi::SaveFile(url, name) => self.save_file(url, name),
        }
    }

    fn copy_image(&mut self, img: ImageRef) -> Task<Message> {
        let shown = self.shown_handle(&img.key);
        let fetch = (!self.cfg.mock && self.rest.is_allowed_media_url(&img.download))
            .then(|| (self.rest.clone(), img.download.clone()));
        if fetch.is_none() && shown.is_none() {
            self.toast = Some(tr("The image is not loaded yet.").into());
            return Task::none();
        }
        Task::perform(
            async move {
                let original = match fetch {
                    Some((rest, url)) => {
                        match rest.fetch_bytes_capped(&url, MAX_COPY_BYTES).await {
                            Ok(b) => Some(b),
                            Err(e) => {
                                tracing::warn!(error = %e, "image download for copy failed");
                                None
                            }
                        }
                    }
                    None => None,
                };
                // Decoding is bounded CPU work: fine on the blocking pool.
                let px = tokio::task::spawn_blocking(move || match (original, shown) {
                    (Some(b), shown) => first_frame(&b).or_else(|e| match shown {
                        Some(h) => handle_pixels(&h),
                        None => Err(e),
                    }),
                    (None, Some(h)) => handle_pixels(&h),
                    (None, None) => Err(tr("The image could not be downloaded.").to_owned()),
                })
                .await
                .map_err(|_| tr("The image could not be read.").to_owned())??;
                clipboard::set_image(px).await
            },
            |r| Message::Done(Done::Media(MediaDone::Copied(r))),
        )
    }

    fn save_image(&mut self, img: ImageRef) -> Task<Message> {
        if self.cfg.mock {
            self.toast = Some(tr("File dialogs are disabled in mock mode.").into());
            return Task::none();
        }
        if !self.rest.is_allowed_media_url(&img.download) {
            self.toast = Some(tr("The image could not be saved.").into());
            return Task::none();
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_title(tr("Save Image"))
                    .set_file_name(&img.name);
                if let Some(dir) = default_dir() {
                    dialog = dialog.set_directory(dir);
                }
                let Some(picked) = dialog.save_file().await else {
                    return Ok(None);
                };
                save_to(rest, img.download, picked.path().to_path_buf())
                    .await
                    .map(Some)
            },
            |r| Message::Done(Done::Media(MediaDone::Saved(r))),
        )
    }

    fn save_file(&mut self, url: String, name: String) -> Task<Message> {
        if self.cfg.mock {
            self.toast = Some(tr("File dialogs are disabled in mock mode.").into());
            return Task::none();
        }
        if !self.rest.is_allowed_media_url(&url) {
            self.toast = Some(tr("The file could not be saved.").into());
            return Task::none();
        }
        let rest = self.rest.clone();
        let name = file_name(&name, &url, None);
        Task::perform(
            async move {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_title(tr("Save As"))
                    .set_file_name(&name);
                if let Some(dir) = directories::UserDirs::new()
                    .and_then(|d| d.download_dir().map(Path::to_path_buf))
                {
                    dialog = dialog.set_directory(dir);
                }
                let Some(picked) = dialog.save_file().await else {
                    return Ok(None);
                };
                save_to(rest, url, picked.path().to_path_buf())
                    .await
                    .map(Some)
            },
            |r| Message::Done(Done::Media(MediaDone::FileSaved(r))),
        )
    }

    pub(super) fn on_media_done(&mut self, d: MediaDone) -> Task<Message> {
        self.toast = match d {
            MediaDone::Copied(Ok(())) => Some(tr("Image copied").into()),
            MediaDone::Copied(Err(e)) => Some(trf(
                tr("Could not copy the image: {error}"),
                &[("error", &e)],
            )),
            MediaDone::Saved(Ok(Some(name))) => {
                Some(trf(tr("Image saved as {name}"), &[("name", &name)]))
            }
            MediaDone::Saved(Ok(None)) | MediaDone::FileSaved(Ok(None)) => return Task::none(),
            MediaDone::FileSaved(Ok(Some(name))) => {
                Some(trf(tr("Saved as {name}"), &[("name", &name)]))
            }
            MediaDone::FileSaved(Err(e)) => Some(trf(
                tr("Could not save the file: {error}"),
                &[("error", &e)],
            )),
            MediaDone::Saved(Err(e)) => Some(trf(
                tr("Could not save the image: {error}"),
                &[("error", &e)],
            )),
        };
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_names_are_kept() {
        assert_eq!(
            file_name(
                "cat.png",
                "https://cdn.discordapp.com/attachments/1/2/cat.png?ex=a&is=b",
                Some("image/png")
            ),
            "cat.png"
        );
    }

    #[test]
    fn url_names_drop_query_and_are_decoded() {
        assert_eq!(
            file_name("", "https://example.com/a/My%20Photo.jpeg?width=10#x", None),
            "My Photo.jpeg"
        );
        assert_eq!(
            file_name(
                "",
                "https://example.com/pic?format=webp",
                Some("image/webp")
            ),
            "pic.webp"
        );
    }

    #[test]
    fn missing_or_bad_extensions_come_from_the_mime_type() {
        assert_eq!(file_name("unknown", "", Some("image/jpeg")), "unknown.jpg");
        assert_eq!(
            file_name("archive.v2", "", Some("image/png")),
            "archive.v2.png"
        );
        assert_eq!(file_name("noext", "", None), "noext");
        assert_eq!(ext_for_mime("image/PNG; charset=x"), Some("png"));
        assert_eq!(ext_for_mime("video/mp4"), None);
    }

    #[test]
    fn hostile_names_are_sanitized_and_never_empty() {
        assert_eq!(file_name("../../etc/passwd", "", None), "_.._etc_passwd");
        assert_eq!(file_name("..", "https://example.com/", None), "image");
        assert_eq!(file_name("", "https://example.com", None), "image");
        assert_eq!(file_name("a\u{0}b:c.png", "", None), "a_b_c.png");
        let long = format!("{}.png", "x".repeat(400));
        let n = file_name(&long, "", None);
        assert!(n.len() <= MAX_NAME_BYTES && n.ends_with(".png"));
        let wide = format!("{}.gif", "é".repeat(200));
        assert!(file_name(&wide, "", None).ends_with(".gif"));
    }

    #[test]
    fn embed_refs_download_the_proxy_and_link_the_original() {
        let r = ImageRef::embed(
            "https://images-ext-1.discordapp.net/external/h/https/example.com/i/dog.webp",
            Some("https://example.com/i/dog.webp?s=1"),
            "k",
        );
        assert!(r.download.starts_with("https://images-ext-1."));
        assert_eq!(r.link, "https://example.com/i/dog.webp?s=1");
        assert_eq!(r.name, "dog.webp");
    }

    #[test]
    fn final_path_adds_detected_extension_only_when_missing() {
        assert_eq!(
            final_path(Path::new("/p/cat"), Some("png")),
            PathBuf::from("/p/cat.png")
        );
        assert_eq!(
            final_path(Path::new("/p/cat.jpg"), Some("png")),
            PathBuf::from("/p/cat.jpg")
        );
        assert_eq!(
            final_path(Path::new("/p/cat"), None),
            PathBuf::from("/p/cat")
        );
    }

    fn encode(img: image::DynamicImage, f: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, f).ok();
        out.into_inner()
    }

    #[test]
    fn first_frame_decodes_png_to_rgba() {
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([1, 2, 3, 4]));
        let px = first_frame(&encode(img.into(), image::ImageFormat::Png)).unwrap();
        assert_eq!((px.width, px.height), (3, 2));
        assert_eq!(&px.rgba[..4], &[1, 2, 3, 4]);
        assert_eq!(px.rgba.len(), 3 * 2 * 4);
    }

    #[test]
    fn first_frame_of_an_animated_gif() {
        use image::codecs::gif::GifEncoder;
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            let red = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]));
            let blue = image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]));
            enc.encode_frames([image::Frame::new(red), image::Frame::new(blue)])
                .unwrap();
        }
        let px = first_frame(&out).unwrap();
        assert_eq!((px.width, px.height), (4, 4));
        assert_eq!(&px.rgba[..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn garbage_and_rgba_handles() {
        assert!(first_frame(b"not an image").is_err());
        let h = Handle::from_rgba(2, 1, vec![9u8; 8]);
        let px = handle_pixels(&h).unwrap();
        assert_eq!((px.width, px.height, px.rgba.len()), (2, 1, 8));
    }
}
