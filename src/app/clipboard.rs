//! The one long-lived owner of images the app puts on the clipboard.
//!
//! On X11 the clipboard is a conversation: the content lives in the
//! process that owns the selection and is handed to readers on request.
//! An `arboard::Clipboard` dropped right after `set_image` takes its
//! content with it (or blocks in its `Drop` while it asks a clipboard
//! manager to take a copy). So the app keeps exactly one `Clipboard`
//! alive on a dedicated, detached thread for the rest of the process:
//! the selection stays ours until something else is copied. On Wayland
//! (`wayland-data-control`) arboard serves the offer from its own
//! background thread for as long as the process lives, whatever happens
//! to the `Clipboard` value.
//!
//! The thread is never joined: quitting does not wait for it (the
//! process exit simply ends it), so it cannot break the quit deadline.
//! Text copies keep going through `iced::clipboard::write`.

use std::sync::{OnceLock, mpsc};

use crate::i18n::tr;

/// Decoded RGBA pixels to copy.
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Pixels {
    /// User content: only the size.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pixels({}x{})", self.width, self.height)
    }
}

type Job = (Pixels, tokio::sync::oneshot::Sender<Result<(), String>>);

static OWNER: OnceLock<Option<mpsc::Sender<Job>>> = OnceLock::new();

fn owner() -> Option<&'static mpsc::Sender<Job>> {
    OWNER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            std::thread::Builder::new()
                .name("clipboard-owner".into())
                .spawn(move || serve(rx))
                .ok()?;
            Some(tx)
        })
        .as_ref()
}

/// The owner thread: one `Clipboard`, created on first use and kept.
fn serve(rx: mpsc::Receiver<Job>) {
    let mut cb: Option<arboard::Clipboard> = None;
    while let Ok((px, reply)) = rx.recv() {
        if cb.is_none() {
            cb = match arboard::Clipboard::new() {
                Ok(c) => Some(c),
                Err(e) => {
                    tracing::warn!(error = %e, "clipboard unavailable");
                    None
                }
            };
        }
        let result = match cb.as_mut() {
            Some(c) => c
                .set_image(arboard::ImageData {
                    width: px.width,
                    height: px.height,
                    bytes: std::borrow::Cow::Owned(px.rgba),
                })
                .map_err(|e| {
                    tracing::warn!(error = %e, "could not set the clipboard image");
                    tr("The image could not be copied.").to_owned()
                }),
            None => Err(tr("The clipboard is not available.").to_owned()),
        };
        if result.is_err() {
            // Start over with a fresh connection next time.
            cb = None;
        }
        let _ = reply.send(result);
    }
}

/// Puts `px` on the clipboard through the owner thread. Never blocks the
/// caller: the work happens on the owner thread and this only awaits the
/// answer.
pub async fn set_image(px: Pixels) -> Result<(), String> {
    let Some(tx) = owner() else {
        return Err(tr("The clipboard is not available.").to_owned());
    };
    let (reply, answer) = tokio::sync::oneshot::channel();
    tx.send((px, reply))
        .map_err(|_| tr("The clipboard is not available.").to_owned())?;
    answer
        .await
        .unwrap_or_else(|_| Err(tr("The clipboard is not available.").to_owned()))
}
