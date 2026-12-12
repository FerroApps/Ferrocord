//! Windows notification-area icon (`Shell_NotifyIconW`), on its own thread
//! with a hidden window (`winmsg`). Left click shows the window; right click
//! opens the same menu as the Linux tray.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};

use futures::Stream;
use tokio::sync::{mpsc, oneshot, watch};
use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFY_ICON_MESSAGE,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuRadioItem, CreateIcon, CreatePopupMenu, DestroyIcon, DestroyMenu,
    GetCursorPos, GetSystemMetrics, HICON, HMENU, MF_BYCOMMAND, MF_CHECKED, MF_GRAYED, MF_POPUP,
    MF_SEPARATOR, MF_STRING, PostMessageW, RegisterWindowMessageW, SM_CXSMICON, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONUP, WM_NULL,
    WM_RBUTTONUP,
};

use super::menu::{self, Entry};
use super::model::{Command, Control, Event, TrayModel};
use super::winmsg::{self, wide};
use super::{icon, winmsg::Handler};

const WM_TRAY: u32 = WM_APP + 1;
const WM_MODEL: u32 = WM_APP + 2;
const ICON_ID: u32 = 1;

/// The icons, owned by the tray thread.
struct Icons {
    normal: HICON,
    badged: HICON,
}

impl Drop for Icons {
    fn drop(&mut self) {
        // SAFETY: both handles came from `CreateIcon` and are not shared.
        unsafe {
            DestroyIcon(self.normal);
            DestroyIcon(self.badged);
        }
    }
}

fn create_icon(size: u32, badged: bool) -> Option<HICON> {
    icon_from_bgra(size, &icon::to_bgra(&icon::render(size, badged)?))
}

/// A `size` x `size` icon from straight-alpha BGRA pixels; the caller
/// destroys it.
pub fn icon_from_bgra(size: u32, pixels: &[u8]) -> Option<HICON> {
    if pixels.len() != (size * size * 4) as usize {
        return None;
    }
    // The AND mask is unused with 32-bit colour but must be there: one bit
    // per pixel, rows padded to 16 bits.
    let mask = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
    let side = i32::try_from(size).ok()?;
    // SAFETY: both buffers have the size the dimensions describe and are
    // copied by the call.
    let handle = unsafe {
        CreateIcon(
            std::ptr::null_mut(),
            side,
            side,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr(),
        )
    };
    (!handle.is_null()).then_some(handle)
}

fn notify(hwnd: HWND, action: NOTIFY_ICON_MESSAGE, icons: &Icons, model: &TrayModel) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: if model.needs_attention() {
            icons.badged
        } else {
            icons.normal
        },
        ..Default::default()
    };
    // The last element stays 0.
    let room = data.szTip.len() - 1;
    for (slot, c) in data.szTip[..room]
        .iter_mut()
        .zip(model.tooltip_title().encode_utf16())
    {
        *slot = c;
    }
    // SAFETY: `data` is complete and only read by the call.
    unsafe { Shell_NotifyIconW(action, &data) != 0 }
}

fn fill_menu(menu: HMENU, entries: &[Entry]) {
    let mut radios = Vec::new();
    for entry in entries {
        match entry {
            Entry::Item {
                id,
                label,
                checked,
                radio,
            } => {
                let flags = MF_STRING | if *checked && !radio { MF_CHECKED } else { 0 };
                let label = wide(label);
                // SAFETY: `menu` is open; the label is copied.
                unsafe { AppendMenuW(menu, flags, usize::from(*id), label.as_ptr()) };
                if *radio {
                    radios.push((u32::from(*id), *checked));
                }
            }
            Entry::Separator => {
                // SAFETY: separators take no label.
                unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null()) };
            }
            Entry::Submenu {
                label,
                enabled,
                entries,
            } => {
                // SAFETY: the submenu is destroyed with its parent.
                let sub = unsafe { CreatePopupMenu() };
                if sub.is_null() {
                    continue;
                }
                fill_menu(sub, entries);
                let flags = MF_POPUP | if *enabled { 0 } else { MF_GRAYED };
                let label = wide(label);
                // SAFETY: with MF_POPUP the id is the submenu handle.
                unsafe { AppendMenuW(menu, flags, sub as usize, label.as_ptr()) };
            }
        }
    }
    if let (Some((first, _)), Some((last, _))) = (radios.first(), radios.last())
        && let Some((checked, _)) = radios.iter().find(|(_, on)| *on)
    {
        // SAFETY: all three ids are items of `menu`.
        unsafe { CheckMenuRadioItem(menu, *first, *last, *checked, MF_BYCOMMAND) };
    }
}

/// Opens the context menu at the cursor and waits for the choice.
fn popup(hwnd: HWND, model: &TrayModel) -> Option<Command> {
    // SAFETY: destroyed below.
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return None;
    }
    fill_menu(menu, &menu::entries(model));
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: valid handles and out-pointer. The foreground / WM_NULL pair
    // is what makes the menu close when clicking elsewhere.
    let picked = unsafe {
        GetCursorPos(&mut at);
        SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        picked
    };
    u16::try_from(picked).ok().and_then(menu::command)
}

/// The tray thread: the icon lives until the window is destroyed.
fn serve(
    tx: mpsc::UnboundedSender<Event>,
    model: watch::Receiver<TrayModel>,
    window: Arc<AtomicIsize>,
    ready: oneshot::Sender<Option<bool>>,
) {
    // SAFETY: a plain metric query.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
    let (Some(normal), Some(badged)) = (create_icon(size, false), create_icon(size, true)) else {
        let _ = ready.send(None);
        return;
    };
    let icons = Rc::new(Icons { normal, badged });
    let name = wide("TaskbarCreated");
    // SAFETY: NUL-terminated string.
    let taskbar_created = unsafe { RegisterWindowMessageW(name.as_ptr()) };
    let handler: Handler = {
        let (icons, tx) = (icons.clone(), tx.clone());
        Rc::new(move |hwnd: HWND, msg: u32, _: WPARAM, lp: LPARAM| {
            let current = model.borrow().clone();
            match msg {
                WM_TRAY => match lp as u32 {
                    WM_LBUTTONUP => {
                        let _ = tx.send(Event::Command(Command::Show));
                        Some(0)
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        if let Some(c) = popup(hwnd, &current) {
                            let _ = tx.send(Event::Command(c));
                        }
                        Some(0)
                    }
                    _ => Some(0),
                },
                WM_MODEL => {
                    notify(hwnd, NIM_MODIFY, &icons, &current);
                    Some(0)
                }
                WM_DESTROY => {
                    notify(hwnd, NIM_DELETE, &icons, &current);
                    None
                }
                // Explorer restarted (or only now started): add it again.
                m if m == taskbar_created => {
                    if notify(hwnd, NIM_ADD, &icons, &current) {
                        let _ = tx.send(Event::Available);
                    }
                    Some(0)
                }
                _ => None,
            }
        })
    };
    let class = format!("{}.tray", crate::config::APP_ID);
    let hwnd = match winmsg::create(&class, handler) {
        Ok(h) => h,
        Err(e) => {
            tracing::warn!(error = %e, "tray window not created");
            let _ = ready.send(None);
            return;
        }
    };
    window.store(hwnd as isize, Ordering::SeqCst);
    let added = notify(hwnd, NIM_ADD, &icons, &TrayModel::default());
    // A dropped receiver means the app is already leaving.
    if ready.send(Some(added)).is_err() {
        notify(hwnd, NIM_DELETE, &icons, &TrayModel::default());
        return;
    }
    winmsg::run_loop();
}

/// Removes the icon as soon as the event stream is dropped (quit), so none
/// is left behind in the notification area.
struct Guard(Arc<AtomicIsize>);

impl Drop for Guard {
    fn drop(&mut self) {
        let hwnd = self.0.swap(0, Ordering::SeqCst);
        if hwnd != 0 {
            // SAFETY: a stale handle only makes the call fail; the wait is
            // bounded.
            unsafe {
                SendMessageTimeoutW(
                    hwnd as HWND,
                    WM_CLOSE,
                    0,
                    0,
                    SMTO_ABORTIFHUNG,
                    500,
                    std::ptr::null_mut(),
                );
            }
        }
    }
}

/// Starts the tray and streams its events: `Ready` first, followed by
/// `Unavailable` when the icon could not be added yet (no taskbar).
pub fn events() -> impl Stream<Item = Event> + Send + 'static {
    let (tx, rx) = mpsc::unbounded_channel();
    let window = Arc::new(AtomicIsize::new(0));
    tokio::spawn(run(tx, window.clone()));
    futures::stream::unfold((rx, Guard(window)), |(mut rx, guard)| async move {
        rx.recv().await.map(|e| (e, (rx, guard)))
    })
}

async fn run(tx: mpsc::UnboundedSender<Event>, window: Arc<AtomicIsize>) {
    let (model_tx, mut model_rx) = watch::channel(TrayModel::default());
    let (ready_tx, ready_rx) = oneshot::channel();
    let spawned = std::thread::Builder::new().name("tray".into()).spawn({
        let (tx, model, window) = (tx.clone(), model_rx.clone(), window.clone());
        move || serve(tx, model, window, ready_tx)
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "tray thread not started");
    }
    let Ok(Some(added)) = ready_rx.await else {
        let _ = tx.send(Event::Unavailable);
        return;
    };
    let _ = tx.send(Event::Ready(Control::new(Arc::new(model_tx))));
    if !added {
        let _ = tx.send(Event::Unavailable);
    }
    loop {
        tokio::select! {
            changed = model_rx.changed() => {
                if changed.is_err() {
                    break;
                }
                model_rx.borrow_and_update();
                let hwnd = window.load(Ordering::SeqCst);
                if hwnd != 0 {
                    // SAFETY: posting to a stale handle only fails.
                    unsafe { PostMessageW(hwnd as HWND, WM_MODEL, 0, 0) };
                }
            }
            _ = tx.closed() => break,
        }
    }
}
