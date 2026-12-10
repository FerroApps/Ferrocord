//! Full-window image viewer: a click on an image or GIF in the chat shows
//! it as large as the window allows, over a dark margin; a click on the
//! margin (or Escape, or the close button) goes back.

use crate::app::preview_key;
use crate::net::model::{Attachment, Message};

/// Space kept around the picture; clicking it closes the viewer.
pub const MARGIN: f32 = 56.0;

/// The image the viewer shows.
#[derive(Clone, PartialEq, Eq)]
pub struct Lightbox {
    /// Cache key of what the chat already shows (image or animation): the
    /// viewer shows it at once.
    pub key: String,
    /// A larger copy to load and show instead once it arrives (attachment
    /// previews are scaled down for the chat). `None` when `key` is already
    /// the full picture.
    pub full: Option<String>,
    /// Picture size (or just its aspect ratio when the real size is unknown).
    pub width: u32,
    pub height: u32,
    /// The original file (copy, save, link), when known.
    pub image: Option<crate::app::media_menu::ImageRef>,
}

impl std::fmt::Debug for Lightbox {
    /// URLs point at user content: never printed.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Lightbox({}x{})", self.width, self.height)
    }
}

/// Zoom levels of the viewer, as factors of "fits the window".
const ZOOM_STEPS: [f32; 6] = [1.0, 1.5, 2.0, 3.0, 4.0, 6.0];

/// The next zoom level in (`closer`) or out from `zoom`.
pub fn zoom_step(zoom: f32, closer: bool) -> f32 {
    let next = if closer {
        ZOOM_STEPS.iter().find(|s| **s > zoom + 0.01)
    } else {
        ZOOM_STEPS.iter().rev().find(|s| **s < zoom - 0.01)
    };
    next.copied().unwrap_or(zoom.clamp(1.0, 6.0))
}

impl Lightbox {
    /// An image attachment. `animated`: the chat already plays it, so no
    /// larger still copy is asked for.
    pub fn attachment(a: &Attachment, animated: bool) -> Self {
        let key = preview_key(a);
        let (width, height) = (a.width.unwrap_or(400), a.height.unwrap_or(300));
        let base = a.proxy_url.as_deref().unwrap_or(&a.url);
        let full = (!animated && !base.starts_with("mock://"))
            .then(|| proxy_resized(base, width, height, 1920, 1080));
        Self {
            image: Some(crate::app::media_menu::ImageRef::attachment(a, &key)),
            key,
            full,
            width,
            height,
        }
    }
}

/// The attachment `delta` places from the one the viewer shows, among the
/// image attachments of the loaded messages. `None` at either end, or when
/// the shown picture is not one of them.
pub fn neighbour<'a>(
    messages: impl IntoIterator<Item = &'a Message>,
    shown: &str,
    delta: i32,
) -> Option<&'a Attachment> {
    let images: Vec<&Attachment> = messages
        .into_iter()
        .flat_map(Message::parts)
        .flat_map(|m| &m.attachments)
        .filter(|a| a.is_image())
        .collect();
    let at = images.iter().position(|a| preview_key(a) == shown)?;
    let to = usize::try_from(i64::try_from(at).ok()? + i64::from(delta)).ok()?;
    images.get(to).copied()
}

/// Scales (w, h) to fill (max_w, max_h) keeping the aspect ratio; small
/// pictures are enlarged too. Never zero.
pub fn fill_size(w: u32, h: u32, max_w: f32, max_h: f32) -> (f32, f32) {
    let (max_w, max_h) = (max_w.max(1.0), max_h.max(1.0));
    if w == 0 || h == 0 {
        return (max_w, max_h);
    }
    let scale = (max_w / w as f32).min(max_h / h as f32);
    (
        (w as f32 * scale).floor().max(1.0),
        (h as f32 * scale).floor().max(1.0),
    )
}

/// Attachment preview URL scaled to fit `max_w` x `max_h` on the media
/// proxy (the chat asks for 400 x 300).
pub fn proxy_resized(base: &str, w: u32, h: u32, max_w: u32, max_h: u32) -> String {
    let (w, h) = crate::ui::fit_size(w, h, max_w, max_h);
    let sep = if base.contains('?') { '&' } else { '?' };
    format!("{base}{sep}width={w}&height={h}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_pictures_are_enlarged_and_large_ones_shrunk() {
        assert_eq!(fill_size(100, 50, 800.0, 600.0), (800.0, 400.0));
        assert_eq!(fill_size(4000, 4000, 800.0, 600.0), (600.0, 600.0));
    }

    #[test]
    fn unknown_or_degenerate_sizes_never_give_zero() {
        assert_eq!(fill_size(0, 0, 800.0, 600.0), (800.0, 600.0));
        assert_eq!(fill_size(10_000, 1, 800.0, 600.0), (800.0, 1.0));
        assert_eq!(fill_size(10, 10, -5.0, 0.0), (1.0, 1.0));
    }

    #[test]
    fn zoom_walks_its_levels_and_stops_at_the_ends() {
        assert_eq!(zoom_step(1.0, true), 1.5);
        assert_eq!(zoom_step(6.0, true), 6.0);
        assert_eq!(zoom_step(2.0, false), 1.5);
        assert_eq!(zoom_step(1.0, false), 1.0);
    }

    #[test]
    fn previous_and_next_walk_the_image_attachments() {
        use crate::net::model::{Snowflake, User};
        let att = |id: u64, name: &str| Attachment {
            id: Snowflake(id),
            filename: name.into(),
            size: 1,
            url: format!("https://cdn.discordapp.com/{name}"),
            proxy_url: None,
            content_type: None,
            width: None,
            height: None,
            placeholder: None,
            duration_ms: None,
            waveform: None,
            flags: 0,
        };
        let msg = |id: u64, list: Vec<Attachment>| {
            let mut m = crate::mock::text_message(Snowflake(1), Snowflake(id), User::default(), "");
            m.attachments = list;
            m
        };
        let list = [
            msg(1, vec![att(1, "a.png"), att(2, "notes.txt")]),
            msg(2, vec![att(3, "b.png")]),
        ];
        let first = preview_key(&list[0].attachments[0]);
        let next = neighbour(&list, &first, 1).unwrap();
        assert_eq!(next.filename, "b.png");
        assert!(neighbour(&list, &first, -1).is_none());
        assert!(neighbour(&list, &preview_key(next), 1).is_none());
        assert!(neighbour(&list, "unknown", 1).is_none());
    }

    #[test]
    fn proxy_url_keeps_existing_query() {
        assert_eq!(
            proxy_resized("https://m/x.png?ex=1", 4000, 2000, 1920, 1080),
            "https://m/x.png?ex=1&width=1920&height=960"
        );
        assert_eq!(
            proxy_resized("https://m/x.png", 100, 50, 1920, 1080),
            "https://m/x.png?width=100&height=50"
        );
    }
}
