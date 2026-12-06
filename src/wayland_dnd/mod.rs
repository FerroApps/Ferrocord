//! File drops on native Wayland windows.
//!
//! winit 0.30 creates no `wl_data_device`, so a native Wayland window never
//! sees a drag and drop. This module adds one next to winit without
//! touching it: it opens a second wayland-client connection object on
//! winit's own `wl_display` (its own event queue, dispatched on its own
//! thread), binds `wl_seat` + `wl_data_device_manager`, and turns drags of
//! `text/uri-list` offers over our window's surface into [`DndEvent`]s.
//!
//! Self-contained on purpose (no app types; dependencies: `raw-window-handle`
//! 0.6 and, on Linux, `wayland-client` 0.31, `wayland-backend` 0.3 with
//! `client_system`, `rustix` 1 with `event` + `pipe`, all already in winit's
//! tree). Ferrogram carries the same copy: keep Ferrocord's and Ferrogram's
//! copies in step.
//!
//! ```ignore
//! // Once the window is open (iced: `window::run(id, ..)` hands out the window):
//! let target = wayland_dnd::DropTarget::attach(window, |ev| send_to_app(ev));
//! // Keep `target` while the window lives; dropping it stops the thread.
//! ```
//!
//! [`DropTarget::attach`] returns `None` (no thread, no connection) unless
//! the window is a native Wayland one, so X11 / XWayland, Windows and macOS
//! keep winit's own `FileHovered` / `FileDropped` and nothing is delivered
//! twice. The pure parts (MIME choice, `text/uri-list` parsing, the drag
//! state machine) are below and unit-tested; the protocol glue is in
//! `client.rs`.

use std::path::PathBuf;

#[cfg(target_os = "linux")]
mod client;

/// What happened to a file drag over the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DndEvent {
    /// Files are being dragged over the window.
    Hovered,
    /// The drag left the window, was cancelled or carried no local file.
    Left,
    /// Local files were dropped, in the order the source listed them.
    Dropped(Vec<PathBuf>),
}

/// The MIME type file managers offer dropped files as (RFC 2483).
pub const URI_LIST: &str = "text/uri-list";

/// Most bytes read from one drop's `text/uri-list`.
pub const MAX_URI_LIST_BYTES: usize = 1024 * 1024;

/// The offered MIME type to accept: the exact string of the
/// `text/uri-list` entry (parameters such as `;charset=utf-8` allowed),
/// `None` when the drag carries no file list.
pub fn pick_mime(offered: &[String]) -> Option<&str> {
    offered.iter().map(String::as_str).find(|m| {
        m.split(';')
            .next()
            .is_some_and(|base| base.trim().eq_ignore_ascii_case(URI_LIST))
    })
}

/// Parses a dropped `text/uri-list`: one URI per line, `#` comments, CRLF
/// or LF, maybe NUL-terminated. Keeps only local `file://` URIs (remote
/// hosts, `http(s)://`, `trash:/` and other schemes are skipped).
pub fn parse_uri_list(data: &[u8]) -> Vec<PathBuf> {
    String::from_utf8_lossy(data)
        .lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(file_uri_to_path)
        .collect()
}

/// `file:///a%20b` or `file://localhost/a%20b` → `/a b`. Other hosts,
/// other schemes, bad escapes and NUL bytes give `None`.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("file://"))
        .and_then(|_| uri.get(7..))?;
    let path = if rest.starts_with('/') {
        rest
    } else {
        let (host, path) = rest.split_at(rest.find('/')?);
        if !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        path
    };
    let bytes = percent_decode(path)?;
    if bytes.contains(&0) {
        return None;
    }
    bytes_to_path(bytes)
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len());
    let mut it = s.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hi = (it.next()? as char).to_digit(16)?;
            let lo = (it.next()? as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
        } else {
            out.push(b);
        }
    }
    Some(out)
}

#[cfg(unix)]
fn bytes_to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[cfg(not(unix))]
fn bytes_to_path(bytes: Vec<u8>) -> Option<PathBuf> {
    let s = String::from_utf8(bytes).ok()?;
    // `/C:/Users/x` → `C:/Users/x`.
    let s = match s.as_bytes() {
        [b'/', d, b':', ..] if d.is_ascii_alphabetic() => s[1..].to_string(),
        _ => s,
    };
    Some(PathBuf::from(s))
}

/// The drag over our surface, as far as the protocol glue needs to know.
/// `O` is the offer handle (`wl_data_offer` in the glue, anything in tests).
#[derive(Debug)]
pub struct DragState<O> {
    /// The offer hovering our surface with a file list, and its MIME type.
    current: Option<(O, String)>,
}

impl<O> Default for DragState<O> {
    fn default() -> Self {
        Self { current: None }
    }
}

impl<O> DragState<O> {
    /// A drag entered one of the client's surfaces. Returns the MIME type
    /// to accept (and [`DndEvent::Hovered`] is due) when it is over
    /// `ours` and offers a file list; `None` means "reject this offer".
    pub fn enter(&mut self, offer: Option<O>, ours: bool, offered: &[String]) -> Option<String> {
        self.current = None;
        let mime = pick_mime(offered).filter(|_| ours)?.to_string();
        self.current = Some((offer?, mime.clone()));
        Some(mime)
    }

    /// The drag left (or was cancelled). `true` when the window showed it,
    /// so [`DndEvent::Left`] is due.
    pub fn leave(&mut self) -> bool {
        self.current.take().is_some()
    }

    /// The user let go: the offer and MIME type to read the paths from,
    /// `None` when nothing acceptable hovered our surface.
    pub fn drop_now(&mut self) -> Option<(O, String)> {
        self.current.take()
    }

    /// Whether a file drag hovers our surface.
    pub fn hovering(&self) -> bool {
        self.current.is_some()
    }
}

/// The event that finishes a drop whose `text/uri-list` read `data`
/// (`None`: unreadable): the local files, or [`DndEvent::Left`] when there
/// are none, so the window's "drop here" overlay always goes away.
pub fn drop_event(data: Option<&[u8]>) -> DndEvent {
    match data.map(parse_uri_list) {
        Some(paths) if !paths.is_empty() => DndEvent::Dropped(paths),
        _ => DndEvent::Left,
    }
}

/// File drops for one native Wayland window. Dropping it stops the thread
/// (bounded wait, so the `wl_display` borrowed from winit is never used
/// after the app goes away).
pub struct DropTarget {
    #[cfg(target_os = "linux")]
    inner: client::Worker,
}

impl std::fmt::Debug for DropTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DropTarget")
    }
}

impl DropTarget {
    /// Starts listening for file drops on `window` when it is a native
    /// Wayland window; `None` otherwise (X11, XWayland, other platforms)
    /// or when the compositor has no data device manager / seat. `sink`
    /// runs on the listener thread: make it a cheap, non-blocking send.
    ///
    /// Call it on the thread that owns the window (iced's `window::run`
    /// does), while the window is alive.
    pub fn attach<W, F>(window: &W, sink: F) -> Option<Self>
    where
        W: raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle + ?Sized,
        F: FnMut(DndEvent) + Send + 'static,
    {
        #[cfg(target_os = "linux")]
        {
            use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
            let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
                return None;
            };
            let RawWindowHandle::Wayland(surface) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            client::Worker::spawn(display.display, surface.surface, Box::new(sink))
                .map(|inner| Self { inner })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (window, sink);
            None
        }
    }

    /// Whether the listener thread is still running.
    pub fn is_running(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.inner.is_running()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn only_a_uri_list_is_accepted_and_its_exact_string_is_kept() {
        assert_eq!(
            pick_mime(&s(&["text/plain", "text/uri-list", "x-special/gnome"])),
            Some("text/uri-list")
        );
        assert_eq!(
            pick_mime(&s(&["TEXT/URI-LIST;charset=utf-8"])),
            Some("TEXT/URI-LIST;charset=utf-8")
        );
        assert_eq!(pick_mime(&s(&["text/plain", "image/png"])), None);
        assert_eq!(pick_mime(&s(&["text/uri-listing"])), None);
        assert_eq!(pick_mime(&[]), None);
    }

    #[cfg(unix)]
    #[test]
    fn uri_lists_keep_local_files_only() {
        let data = b"# a comment\r\nfile:///home/u/My%20Pic.png\r\n\
            https://example.com/a.png\r\nfile://localhost/tmp/b.jpg\r\n\
            file://server/share/c.png\r\ntrash:/d.png\r\nfile:///tmp/%zz\r\n\
            file:///tmp/%00x\r\n\r\nFILE:///tmp/%C3%B1.mp4\0";
        assert_eq!(
            parse_uri_list(data),
            vec![
                PathBuf::from("/home/u/My Pic.png"),
                PathBuf::from("/tmp/b.jpg"),
                PathBuf::from("/tmp/ñ.mp4"),
            ]
        );
        // LF only, no trailing newline.
        assert_eq!(
            parse_uri_list(b"file:///a\nfile:///b"),
            vec![PathBuf::from("/a"), PathBuf::from("/b")]
        );
        // Non-UTF-8 file names survive (escaped, as URIs must be).
        use std::os::unix::ffi::OsStrExt;
        let p = parse_uri_list(b"file:///tmp/%FF");
        assert_eq!(p[0].as_os_str().as_bytes(), b"/tmp/\xFF");
        assert!(parse_uri_list(b"").is_empty());
        assert!(parse_uri_list(b"# only\n").is_empty());
        assert!(parse_uri_list(b"/tmp/a.png").is_empty());
        assert_eq!(file_uri_to_path("file:/"), None);
        assert_eq!(file_uri_to_path("fileé"), None);
        assert_eq!(file_uri_to_path("file:///tmp/%2"), None);
    }

    #[test]
    fn a_file_drag_over_our_surface_hovers_and_drops() {
        let mut d = DragState::default();
        let uri = s(&["text/plain", "text/uri-list"]);
        assert_eq!(
            d.enter(Some(1), true, &uri).as_deref(),
            Some("text/uri-list")
        );
        assert!(d.hovering());
        assert_eq!(d.drop_now(), Some((1, "text/uri-list".to_string())));
        assert!(!d.hovering());
        // Compositors may still send a leave after the drop: nothing to hide.
        assert!(!d.leave());
        assert_eq!(d.drop_now(), None);
    }

    #[test]
    fn other_drags_and_other_surfaces_are_rejected() {
        let mut d = DragState::default();
        // Text being dragged.
        assert_eq!(d.enter(Some(1), true, &s(&["text/plain"])), None);
        assert!(!d.leave());
        // Files over a surface that is not our window.
        assert_eq!(d.enter(Some(2), false, &s(&[URI_LIST])), None);
        assert_eq!(d.drop_now(), None);
        // An enter without an offer (a drag with no data source).
        assert_eq!(d.enter(None, true, &[]), None);
        assert!(!d.hovering());
    }

    #[test]
    fn leaving_hides_and_a_new_enter_replaces_the_offer() {
        let mut d = DragState::default();
        d.enter(Some(1), true, &s(&[URI_LIST]));
        assert!(d.leave());
        assert!(!d.leave(), "once");
        d.enter(Some(2), true, &s(&[URI_LIST]));
        d.enter(Some(3), true, &s(&[URI_LIST]));
        assert_eq!(d.drop_now().map(|(o, _)| o), Some(3));
        // A rejected enter clears an earlier accepted one.
        d.enter(Some(4), true, &s(&[URI_LIST]));
        d.enter(Some(5), true, &s(&["text/plain"]));
        assert!(!d.hovering());
    }

    #[test]
    fn a_drop_ends_with_files_or_with_left() {
        assert_eq!(
            drop_event(Some(b"file:///tmp/a.png\r\n")),
            DndEvent::Dropped(vec![PathBuf::from("/tmp/a.png")])
        );
        assert_eq!(
            drop_event(Some(b"https://example.com/a.png")),
            DndEvent::Left
        );
        assert_eq!(drop_event(Some(b"")), DndEvent::Left);
        assert_eq!(drop_event(None), DndEvent::Left);
    }
}
