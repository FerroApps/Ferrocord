//! A hidden top-level window with its own message loop, one per thread: what
//! the tray icon and the single-instance listener receive messages with. It
//! is top-level (not message-only) so it can be found by class name and
//! receives broadcasts such as `TaskbarCreated`.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostQuitMessage,
    RegisterClassW, TranslateMessage, WM_DESTROY, WNDCLASSW,
};

/// Handles a message; `None` leaves it to the default window procedure.
pub type Handler = Rc<dyn Fn(HWND, u32, WPARAM, LPARAM) -> Option<LRESULT>>;

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// `s` as a NUL-terminated UTF-16 string.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Cloned out of the cell: a handler may re-enter (a popup menu runs its
    // own message loop).
    let handler = HANDLER.with(|h| h.try_borrow().ok().and_then(|h| h.clone()));
    if let Some(result) = handler.and_then(|h| h(hwnd, msg, wp, lp)) {
        return result;
    }
    if msg == WM_DESTROY {
        // SAFETY: ends this thread's message loop.
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    // SAFETY: the arguments Windows passed in.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Creates the hidden window of the calling thread.
pub fn create(class: &str, handler: Handler) -> io::Result<HWND> {
    HANDLER.with(|h| *h.borrow_mut() = Some(handler));
    let class = wide(class);
    // SAFETY: a null name asks for the handle of the running executable.
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    // SAFETY: `wc` and the class name outlive both calls. Registering a
    // class twice fails harmlessly; the window then uses the first one.
    let hwnd = unsafe {
        RegisterClassW(&wc);
        CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(hwnd)
    }
}

/// Dispatches messages until the window is destroyed.
pub fn run_loop() {
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid out-pointer; 0 is WM_QUIT, -1 an error.
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        // SAFETY: `msg` was filled by GetMessageW.
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    HANDLER.with(|h| *h.borrow_mut() = None);
}
