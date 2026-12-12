//! The overlay icon on the Windows taskbar button (`ITaskbarList3`).

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetSystemMetrics, HICON, SM_CXSMICON};
use windows::core::PCWSTR;

use super::{badge, win};

/// Shows `count` over the taskbar button of window `hwnd`, or removes the
/// badge when it is 0. Must run on the window's thread (COM is initialised
/// there by the windowing library).
pub fn set_overlay(hwnd: isize, count: u32) {
    // SAFETY: a plain metric query.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
    let icon = (count > 0)
        .then(|| win::icon_from_bgra(size, &badge::bgra(count, size)))
        .flatten()
        .map_or_else(HICON::default, HICON);
    // Screen readers announce the description.
    let description: Vec<u16> = count
        .to_string()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: valid class id and NUL-terminated description; the taskbar
    // copies the icon, which is destroyed afterwards.
    let result = unsafe {
        CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).and_then(
            |list| {
                list.HrInit()?;
                list.SetOverlayIcon(
                    HWND(hwnd as *mut core::ffi::c_void),
                    icon,
                    PCWSTR(description.as_ptr()),
                )
            },
        )
    };
    if let Err(e) = result {
        tracing::debug!(error = %e, "taskbar badge not set");
    }
    if !icon.is_invalid() {
        // SAFETY: created above and not used after this.
        if let Err(e) = unsafe { DestroyIcon(icon) } {
            tracing::debug!(error = %e, "taskbar badge icon not freed");
        }
    }
}
