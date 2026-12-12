//! Native window behaviour for Ferrocord's own title bar on Windows.
//!
//! The window has no system frame (`app::chrome`), so winit has nothing to
//! hit-test and the window loses what Windows gives every normal one: the
//! Windows 11 layouts flyout on the maximize button, docking by dragging
//! against a screen edge, shaking, the double click on the bar and the
//! resize edges. winit does not let an application answer `WM_NCHITTEST`,
//! so the window is *subclassed* (`SetWindowSubclass`, comctl32) and the
//! answer comes from the pure geometry in `app::hit_test`.
//!
//! While the subclass is installed (`active()`), the view stops drawing its
//! own drag area and resize strips. The maximize button then lives in the
//! non-client area (`HTMAXBUTTON`): Windows sends it `WM_NC*` messages
//! instead of clicks, so the subclass keeps its hover and pressed state in
//! atomics, wakes the app through `changes()` to repaint, and maximizes or
//! restores on `WM_NCLBUTTONUP`.
//!
//! Everywhere else (Linux, or the system's title bar chosen) nothing is
//! installed and `active()` is false.

use std::sync::atomic::{AtomicBool, Ordering};

use iced::Task;
use tokio::sync::Notify;

use super::message::Message;

/// A subclass is installed on the open window.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// The bar shows its main layout (arrows, inbox, help), not the login one.
static MAIN: AtomicBool = AtomicBool::new(true);
/// The pointer is over the maximize button / pressing it.
static MAX_HOVER: AtomicBool = AtomicBool::new(false);
static MAX_DOWN: AtomicBool = AtomicBool::new(false);
/// Wakes the app when the button's state changes (the view must repaint).
static CHANGED: Notify = Notify::const_new();

/// Whether the system hit test is in charge of the bar and the edges.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Which bar layout the hit test must assume.
pub fn set_main(main: bool) {
    MAIN.store(main, Ordering::Relaxed);
}

/// The maximize button is hovered or pressed and must be drawn lit.
pub fn max_lit() -> bool {
    MAX_HOVER.load(Ordering::Relaxed) || MAX_DOWN.load(Ordering::Relaxed)
}

/// Sets a flag; wakes the app when it changed.
#[cfg_attr(not(windows), allow(dead_code))]
fn set(flag: &AtomicBool, value: bool) {
    if flag.swap(value, Ordering::Relaxed) != value {
        CHANGED.notify_one();
    }
}

/// The button states changed (stream for a subscription).
pub fn changes() -> impl futures::Stream<Item = ()> + Send + 'static {
    futures::stream::unfold((), |()| async {
        CHANGED.notified().await;
        Some(((), ()))
    })
}

/// Installs the subclass on the window `id` (once it exists).
pub fn install_task(id: iced::window::Id) -> Task<Message> {
    imp::install_task(id)
}

/// Removes the subclass (the system's title bar was chosen).
pub fn remove_task(id: iced::window::Id) -> Task<Message> {
    imp::remove_task(id)
}

#[cfg(windows)]
mod imp {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTLEFT, HTMAXBUTTON,
        HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IsZoomed, SW_MAXIMIZE, SW_RESTORE, ShowWindow,
        WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
        WM_NCMOUSELEAVE,
    };

    use super::{ACTIVE, MAIN, MAX_DOWN, MAX_HOVER, Message, Ordering, Task, set};
    use crate::app::hit_test::{Bar, Hit, hit_test};
    use crate::app::message::Done;

    /// Identifies Ferrocord's subclass on the window ("FeRoCoRd").
    const SUBCLASS_ID: usize = 0x00FE_C04D;

    pub fn install_task(id: iced::window::Id) -> Task<Message> {
        with_hwnd(id, |hwnd| {
            // SAFETY: `hwnd` is the live window this closure was given, and
            // we are on its thread (`window::run` runs on the event loop's
            // thread, which created it). `subclass_proc` has the signature
            // comctl32 expects and lives for the whole program.
            let ok = unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0) } != 0;
            if !ok {
                tracing::warn!("could not subclass the window: the bar keeps its own drag");
            }
            ACTIVE.store(ok, Ordering::Relaxed);
        })
    }

    pub fn remove_task(id: iced::window::Id) -> Task<Message> {
        with_hwnd(id, |hwnd| {
            // SAFETY: as in `install_task`; removing a subclass that is not
            // installed just returns 0.
            unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
            ACTIVE.store(false, Ordering::Relaxed);
            set(&MAX_HOVER, false);
            set(&MAX_DOWN, false);
        })
    }

    /// Runs `f` with the window's HWND on the event loop's thread.
    fn with_hwnd(id: iced::window::Id, f: impl FnOnce(HWND) + Send + 'static) -> Task<Message> {
        iced::window::run(id, move |w| {
            if let Ok(handle) = w.window_handle()
                && let RawWindowHandle::Win32(h) = handle.as_raw()
            {
                f(h.hwnd.get() as HWND);
            }
        })
        .map(|()| Message::Done(Done::Ignored))
    }

    /// The window procedure placed in front of winit's.
    unsafe extern "system" fn subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        // A panic must not unwind into the system's frames.
        let answer = catch_unwind(AssertUnwindSafe(|| on_message(hwnd, msg, wparam, lparam)));
        match answer {
            Ok(Some(result)) => result,
            // SAFETY: forwarding the very arguments comctl32 gave us.
            _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
        }
    }

    /// `Some(result)` answers the message; `None` passes it on.
    fn on_message(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_NCHITTEST => {
                let hit = hit_at(hwnd, lparam)?;
                let over_max = hit == Hit::MaxButton;
                set(&MAX_HOVER, over_max);
                if over_max {
                    track_leave(hwnd);
                } else {
                    // Pressed on the button, released elsewhere: not a click.
                    set(&MAX_DOWN, false);
                }
                code(hit).map(|c| c as LRESULT)
            }
            // The pointer left the window while on a non-client area.
            WM_NCMOUSELEAVE => {
                set(&MAX_HOVER, false);
                set(&MAX_DOWN, false);
                None
            }
            // The first press and the second of a double click.
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam == HTMAXBUTTON as WPARAM => {
                set(&MAX_DOWN, true);
                Some(0)
            }
            WM_NCLBUTTONUP if wparam == HTMAXBUTTON as WPARAM => {
                // Only a press that started here is a click.
                if MAX_DOWN.load(Ordering::Relaxed) {
                    toggle_maximize(hwnd);
                }
                set(&MAX_DOWN, false);
                Some(0)
            }
            WM_NCLBUTTONDBLCLK if wparam == HTCAPTION as WPARAM => {
                toggle_maximize(hwnd);
                Some(0)
            }
            WM_NCDESTROY => {
                // SAFETY: the window is being destroyed on its own thread;
                // the documented way to leave a subclass.
                unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
                ACTIVE.store(false, Ordering::Relaxed);
                set(&MAX_HOVER, false);
                set(&MAX_DOWN, false);
                None
            }
            _ => None,
        }
    }

    /// The system code for what is under the screen point in `lparam`, or
    /// `None` when it cannot be measured.
    fn hit_at(hwnd: HWND, lparam: LPARAM) -> Option<Hit> {
        // Screen coordinates, each a signed 16-bit half (multi-monitor
        // setups have negative ones).
        let mut p = POINT {
            x: i32::from((lparam & 0xFFFF) as u16 as i16),
            y: i32::from(((lparam >> 16) & 0xFFFF) as u16 as i16),
        };
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: `hwnd` is the window being messaged; `p` and `rect` are
        // valid, writable and live for the calls.
        let (ok, dpi, zoomed) = unsafe {
            (
                ScreenToClient(hwnd, &mut p) != 0 && GetClientRect(hwnd, &mut rect) != 0,
                GetDpiForWindow(hwnd),
                IsZoomed(hwnd) != 0,
            )
        };
        if !ok {
            return None;
        }
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        let bar = Bar {
            main: MAIN.load(Ordering::Relaxed),
        };
        Some(hit_test(
            (p.x, p.y),
            (rect.right - rect.left, rect.bottom - rect.top),
            scale,
            zoomed,
            bar,
        ))
    }

    /// `HT*` code for `hit`; `None` leaves the answer to the system.
    fn code(hit: Hit) -> Option<u32> {
        Some(match hit {
            Hit::Default => return None,
            Hit::Left => HTLEFT,
            Hit::Right => HTRIGHT,
            Hit::Top => HTTOP,
            Hit::Bottom => HTBOTTOM,
            Hit::TopLeft => HTTOPLEFT,
            Hit::TopRight => HTTOPRIGHT,
            Hit::BottomLeft => HTBOTTOMLEFT,
            Hit::BottomRight => HTBOTTOMRIGHT,
            Hit::MaxButton => HTMAXBUTTON,
            Hit::Caption => HTCAPTION,
        })
    }

    /// Asks for `WM_NCMOUSELEAVE` when the pointer leaves the maximize button
    /// for another window (moving onto our client area ends it through
    /// `WM_NCHITTEST`).
    fn track_leave(hwnd: HWND) {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE | TME_NONCLIENT,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: `track` is a fully initialised struct with its size set,
        // alive for the call, and `hwnd` is the window being messaged.
        unsafe { TrackMouseEvent(&mut track) };
    }

    fn toggle_maximize(hwnd: HWND) {
        // SAFETY: plain calls on the window being messaged, on its thread.
        unsafe {
            let command = if IsZoomed(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_MAXIMIZE
            };
            ShowWindow(hwnd, command);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{Message, Task};

    pub fn install_task(_id: iced::window::Id) -> Task<Message> {
        Task::none()
    }

    pub fn remove_task(_id: iced::window::Id) -> Task<Message> {
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test: the flags are process-wide.
    #[test]
    fn the_maximize_button_is_lit_while_hovered_or_pressed() {
        assert!(!max_lit());
        set(&MAX_HOVER, true);
        assert!(max_lit());
        set(&MAX_HOVER, false);
        set(&MAX_DOWN, true);
        assert!(max_lit());
        set(&MAX_DOWN, false);
        assert!(!max_lit());
        // Nothing installed: the view keeps its own drag and strips.
        assert!(!active());
        set_main(false);
        assert!(!MAIN.load(Ordering::Relaxed));
        set_main(true);
    }
}
