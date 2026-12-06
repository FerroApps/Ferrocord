//! The Wayland side of [`super::DropTarget`]: a wayland-client connection
//! object on winit's `wl_display` with its own event queue, a
//! `wl_data_device` for the first seat, and a thread that dispatches it.
//!
//! The thread waits in `poll` on the display fd (after `prepare_read`, the
//! libwayland protocol for several readers of one display) and on a stop
//! pipe, never on tokio's blocking pool. It only reads the socket; winit
//! keeps owning the display. [`Worker`]'s `Drop` wakes it through the pipe
//! and waits a bounded time for it to let go of the display.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io::Read;
use std::os::fd::{AsFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, event_created_child};

use super::{DndEvent, DragState, MAX_URI_LIST_BYTES, drop_event};

/// Longest wait for the drag source to write the dropped file list.
const READ_TIMEOUT: Duration = Duration::from_secs(3);

/// Longest wait in `Drop` for the thread to let go of the display.
const STOP_WAIT: Duration = Duration::from_millis(300);

/// The sink the app gave [`super::DropTarget::attach`].
pub(super) type Sink = Box<dyn FnMut(DndEvent) + Send>;

/// winit's `wl_display`, moved to the listener thread.
struct ForeignDisplay(NonNull<c_void>);

// SAFETY: a `wl_display` may be used from any thread (libwayland locks
// internally, and each thread reads through its own event queue); the
// pointer is only handed to `Backend::from_foreign_display` there.
unsafe impl Send for ForeignDisplay {}

/// The running listener. Dropping it stops the thread.
pub(super) struct Worker {
    /// Writing end of the stop pipe: closing it wakes the thread.
    stop: Option<OwnedFd>,
    /// Disconnects when the thread has ended (in a `Mutex` only so the
    /// worker is `Sync`; `Drop` reaches it without locking).
    ended: Mutex<mpsc::Receiver<()>>,
    running: Arc<AtomicBool>,
}

impl Worker {
    /// Starts the thread for `surface` on `display` (winit's raw handles).
    pub(super) fn spawn(
        display: NonNull<c_void>,
        surface: NonNull<c_void>,
        sink: Sink,
    ) -> Option<Self> {
        // The surface's protocol id identifies drags over our window. Read
        // here, on the window's thread, while the surface surely exists.
        // SAFETY: `surface` is the live `wl_surface` of the window that
        // raw-window-handle just gave us; `from_ptr` checks its interface.
        let surface_id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) }
                .ok()?
                .protocol_id();
        let (stop_rx, stop_tx) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).ok()?;
        let (ended_tx, ended) = mpsc::channel::<()>();
        let running = Arc::new(AtomicBool::new(true));
        let flag = running.clone();
        let display = ForeignDisplay(display);
        let spawned = std::thread::Builder::new()
            .name("wayland-dnd".into())
            .spawn(move || {
                let _ended = ended_tx;
                if let Err(e) = run(display, surface_id, sink, stop_rx) {
                    tracing::info!(error = %e, "wayland drag and drop listener stopped");
                }
                flag.store(false, Ordering::Release);
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "cannot start the wayland drag and drop thread");
            return None;
        }
        Some(Self {
            stop: Some(stop_tx),
            ended: Mutex::new(ended),
            running,
        })
    }

    pub(super) fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Closing the pipe's writing end makes it readable (EOF) for the
        // thread's `poll`; then wait (bounded) until it has dropped its
        // connection object, so winit's display outlives every use of it.
        drop(self.stop.take());
        if let Ok(ended) = self.ended.get_mut() {
            let _ = ended.recv_timeout(STOP_WAIT);
        }
    }
}

/// Listener state, driven by the event queue.
struct State {
    /// Protocol id of our window's `wl_surface`.
    surface: u32,
    conn: Connection,
    /// MIME types announced per live offer.
    offers: HashMap<ObjectId, Vec<String>>,
    /// The latest drag offer (destroyed on leave / drop / the next enter).
    dnd_offer: Option<WlDataOffer>,
    drag: DragState<WlDataOffer>,
    sink: Sink,
}

fn run(display: ForeignDisplay, surface: u32, sink: Sink, stop: OwnedFd) -> Result<(), String> {
    // SAFETY: the display is winit's live connection, which outlives this
    // thread: it is closed only when the event loop ends, after the app
    // (and with it `Worker`, whose `Drop` waits for this thread) is gone.
    // A foreign backend never disconnects or destroys it.
    let backend = unsafe { Backend::from_foreign_display(display.0.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let (globals, mut queue): (_, EventQueue<State>) =
        registry_queue_init(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let manager: WlDataDeviceManager = globals.bind(&qh, 1..=3, ()).map_err(|e| e.to_string())?;
    let device = manager.get_data_device(&seat, &qh, ());
    let mut state = State {
        surface,
        conn: conn.clone(),
        offers: HashMap::new(),
        dnd_offer: None,
        drag: DragState::default(),
        sink,
    };
    tracing::debug!(version = manager.version(), "wayland drag and drop ready");
    let result = event_loop(&conn, &mut queue, &mut state, &stop);
    if let Some(o) = state.dnd_offer.take() {
        o.destroy();
    }
    if device.version() >= 2 {
        device.release();
    }
    if seat.version() >= 5 {
        seat.release();
    }
    let _ = conn.flush();
    result
}

fn event_loop(
    conn: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    stop: &OwnedFd,
) -> Result<(), String> {
    loop {
        queue.dispatch_pending(state).map_err(|e| e.to_string())?;
        match conn.flush() {
            Ok(()) => {}
            // The socket is full: the compositor is slow; retry after the
            // next wake-up rather than spinning.
            Err(wayland_backend::client::WaylandError::Io(e))
                if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.to_string()),
        }
        // `None`: events already queued for us, dispatch them first.
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let (readable, stopped) = {
            let wayland_fd = guard.connection_fd();
            let mut fds = [
                PollFd::new(&wayland_fd, PollFlags::IN | PollFlags::ERR),
                PollFd::new(stop, PollFlags::IN),
            ];
            match poll(&mut fds, None) {
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(e.to_string()),
            }
            (!fds[0].revents().is_empty(), !fds[1].revents().is_empty())
        };
        if stopped {
            // Dropping the guard cancels our read so other readers go on.
            drop(guard);
            return Ok(());
        }
        if readable {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_backend::client::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

impl State {
    fn forget(&mut self, offer: &WlDataOffer) {
        self.offers.remove(&offer.id());
        offer.destroy();
    }

    fn emit(&mut self, ev: DndEvent) {
        (self.sink)(ev);
    }

    fn enter(&mut self, serial: u32, surface: &WlSurface, offer: Option<WlDataOffer>) {
        if let Some(old) = self.dnd_offer.take()
            && Some(&old) != offer.as_ref()
        {
            self.forget(&old);
        }
        self.dnd_offer = offer.clone();
        let offered = offer
            .as_ref()
            .and_then(|o| self.offers.get(&o.id()))
            .cloned()
            .unwrap_or_default();
        let ours = surface.id().protocol_id() == self.surface;
        let was = self.drag.hovering();
        let accepted = self.drag.enter(offer.clone(), ours, &offered);
        if let Some(o) = &offer {
            o.accept(serial, accepted.clone());
            if o.version() >= 3 {
                let actions = if accepted.is_some() {
                    DndAction::Copy
                } else {
                    DndAction::empty()
                };
                o.set_actions(actions, actions);
            }
        }
        match (was, accepted.is_some()) {
            (_, true) => self.emit(DndEvent::Hovered),
            (true, false) => self.emit(DndEvent::Left),
            _ => {}
        }
    }

    fn leave(&mut self) {
        if self.drag.leave() {
            self.emit(DndEvent::Left);
        }
        if let Some(o) = self.dnd_offer.take() {
            self.forget(&o);
        }
    }

    fn dropped(&mut self) {
        let Some((offer, mime)) = self.drag.drop_now() else {
            if let Some(o) = self.dnd_offer.take() {
                self.forget(&o);
            }
            return;
        };
        let data = self.receive(&offer, mime);
        if offer.version() >= 3 {
            offer.finish();
        }
        if self.dnd_offer.as_ref() == Some(&offer) {
            self.dnd_offer = None;
        }
        self.forget(&offer);
        let ev = drop_event(data.as_deref());
        self.emit(ev);
    }

    /// Asks the source for the dropped data and reads it, bounded in size
    /// and time. `None` when it could not be read.
    fn receive(&self, offer: &WlDataOffer, mime: String) -> Option<Vec<u8>> {
        let (rx, tx) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).ok()?;
        offer.receive(mime, tx.as_fd());
        // Our copy of the writing end must go, or the read never sees EOF.
        drop(tx);
        if let Err(e) = self.conn.flush() {
            tracing::info!(error = %e, "cannot ask for the dropped files");
            return None;
        }
        read_bounded(rx, READ_TIMEOUT, MAX_URI_LIST_BYTES)
    }
}

/// Reads `fd` to EOF, at most `max` bytes, giving up after `timeout`.
fn read_bounded(fd: OwnedFd, timeout: Duration, max: usize) -> Option<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut file = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        let ts = Timespec::try_from(left).ok()?;
        let mut fds = [PollFd::new(&file, PollFlags::IN)];
        match poll(&mut fds, Some(&ts)) {
            Ok(0) => {
                tracing::info!("the drag source did not send the dropped files in time");
                return None;
            }
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return None,
        }
        match file.read(&mut buf) {
            Ok(0) => return Some(out),
            Ok(n) => {
                if out.len() + n > max {
                    tracing::info!("dropped file list too large, ignored");
                    return None;
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: wayland_client::protocol::wl_data_device_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.offers.insert(id.id(), Vec::new());
            }
            wl_data_device::Event::Enter {
                serial,
                surface,
                id,
                ..
            } => state.enter(serial, &surface, id),
            wl_data_device::Event::Leave => state.leave(),
            wl_data_device::Event::Drop => state.dropped(),
            // The clipboard: not ours to read (paste goes through arboard).
            wl_data_device::Event::Selection { id: Some(offer) } => state.forget(&offer),
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        state: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && let Some(list) = state.offers.get_mut(&offer.id())
            && list.len() < 64
        {
            list.push(mime_type);
        }
    }
}
