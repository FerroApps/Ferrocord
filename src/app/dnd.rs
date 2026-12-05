//! File drops on native Wayland windows.
//!
//! winit 0.30 delivers no drag and drop to a native Wayland window, so the
//! `FileDropped` runtime event only ever comes on X11 / XWayland, Windows
//! and macOS. There [`crate::wayland_dnd`] listens on the window's own
//! `wl_display`: [`App::attach_drop_target`] starts it once the window
//! exists, its events reach the app through a per-window subscription
//! ([`App::dnd_subscription`]) and a drop becomes one [`Ui::FileDropped`]
//! per file, exactly like winit's drops (so the files land in the
//! composer's attachment list like the paperclip's).
//!
//! The target lives in [`App`] only while its window does: closing the
//! window (hide to tray, quit) drops it first, which stops its thread
//! within a bounded wait, so winit's display is never used after the
//! window or the app goes away.

use std::sync::{Arc, Mutex};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use iced::{Subscription, Task, window};

use super::App;
use super::message::{Message, Ui};
use crate::wayland_dnd::{DndEvent, DropTarget};

/// A running drop target and the receiving end of its events (taken once
/// by the subscription).
pub struct Attached {
    target: DropTarget,
    events: Events,
}

/// The target's events, taken once by the subscription. Kept apart from
/// the target so only [`App`] ever owns (and drops) the target itself.
type Events = Arc<Mutex<Option<UnboundedReceiver<DndEvent>>>>;

/// Messages of the Wayland drop target.
#[derive(Clone)]
pub enum DndMsg {
    /// The target for this window started (native Wayland windows only).
    Attached(window::Id, Arc<Attached>),
    /// Something happened to a drag over the window.
    Event(DndEvent),
}

// Manual: dropped paths are personal data and stay out of logs.
impl std::fmt::Debug for DndMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Attached(id, _) => write!(f, "Attached({id:?})"),
            Self::Event(DndEvent::Dropped(p)) => write!(f, "Dropped({} files)", p.len()),
            Self::Event(e) => write!(f, "{e:?}"),
        }
    }
}

/// The drop target of the open window.
pub(super) struct WindowDnd {
    window: window::Id,
    attached: Arc<Attached>,
}

/// Subscription key: one event stream per window.
struct Key {
    window: window::Id,
    events: Events,
}

impl std::hash::Hash for Key {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        "wayland-dnd".hash(state);
        self.window.hash(state);
    }
}

fn events(k: &Key) -> futures::stream::BoxStream<'static, DndEvent> {
    match k.events.lock().ok().and_then(|mut r| r.take()) {
        Some(rx) => rx.boxed(),
        None => futures::stream::empty().boxed(),
    }
}

fn msg(m: DndMsg) -> Message {
    Message::Dnd(m)
}

/// Starts the drop target for the just-opened window `id` (`None`, so no
/// message, off native Wayland).
pub(super) fn attach_task(id: window::Id) -> Task<Message> {
    window::run(id, |w| {
        let (tx, rx) = unbounded();
        DropTarget::attach(w, move |ev| {
            // Never blocks; fails only once the app dropped the receiver.
            let _ = tx.unbounded_send(ev);
        })
        .map(|target| Attached {
            target,
            events: Arc::new(Mutex::new(Some(rx))),
        })
    })
    .and_then(move |a| Task::done(msg(DndMsg::Attached(id, Arc::new(a)))))
}

impl App {
    pub(super) fn on_dnd(&mut self, m: DndMsg) -> Task<Message> {
        match m {
            DndMsg::Attached(id, attached) => {
                // A target for a window that closed meanwhile just drops.
                if self.window_id == Some(id) && !self.quitting {
                    tracing::debug!(
                        running = attached.target.is_running(),
                        "wayland drop target"
                    );
                    self.dnd = Some(WindowDnd {
                        window: id,
                        attached,
                    });
                }
                Task::none()
            }
            DndMsg::Event(DndEvent::Dropped(paths)) => {
                tracing::debug!(files = paths.len(), "wayland drop");
                Task::batch(
                    paths
                        .into_iter()
                        .map(|p| Task::done(Message::Ui(Ui::FileDropped(p)))),
                )
            }
            // No drop overlay (winit's `FileHovered` is not used either).
            DndMsg::Event(ev) => {
                tracing::debug!(event = ?ev, "wayland drag");
                Task::none()
            }
        }
    }

    /// The open window's drop events, while it has a target.
    pub(super) fn dnd_subscription(&self) -> Option<Subscription<Message>> {
        let d = self.dnd.as_ref()?;
        let key = Key {
            window: d.window,
            events: d.attached.events.clone(),
        };
        Some(Subscription::run_with(key, events).map(|e| msg(DndMsg::Event(e))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn debug_hides_dropped_paths() {
        let m = DndMsg::Event(DndEvent::Dropped(vec![PathBuf::from("/home/u/secret.png")]));
        let s = format!("{m:?}");
        assert_eq!(s, "Dropped(1 files)");
        assert_eq!(format!("{:?}", DndMsg::Event(DndEvent::Hovered)), "Hovered");
    }
}
