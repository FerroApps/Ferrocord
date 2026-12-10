//! Single-instance lock. The first process owns a Unix socket (Linux, macOS)
//! or a named mutex plus a hidden window (Windows); a second launch sends it
//! `show` and exits, so there is never a second tray icon and launching
//! again brings the window back.

use std::path::PathBuf;

/// Outcome of trying to become the one running instance.
pub enum Role {
    Primary(Primary),
    /// Another instance is running; it has been asked to show its window.
    Secondary,
}

/// Held by the running instance; `serve` starts answering second launches.
pub struct Primary {
    #[cfg(unix)]
    listener: Option<std::os::unix::net::UnixListener>,
    /// Window class second launches look for.
    #[cfg(windows)]
    class: Option<String>,
}

/// The socket this process owns (set once it is the primary instance).
#[cfg(not(windows))]
static OWNED_SOCKET: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Gives up the single-instance lock (before a restart spawns the new
/// version): the socket is removed, so the next launch becomes primary.
/// The listener thread keeps an unreachable socket until the process exits.
#[cfg(not(windows))]
pub fn release() {
    if let Some(p) = OWNED_SOCKET.get() {
        let _ = std::fs::remove_file(p);
    }
}

/// Gives up the single-instance lock (before a restart spawns the new
/// version): the mutex is closed, so the next launch becomes primary.
#[cfg(windows)]
pub fn release() {
    imp::release();
}

/// Wakes the app when a second launch asked for the window.
static SHOW_REQUESTED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// A stream with one item per "show the window" request from a second
/// launch (requests made before the first poll are not lost).
pub fn show_requests() -> impl futures::Stream<Item = ()> + Send + 'static {
    futures::stream::unfold((), |()| async {
        SHOW_REQUESTED.notified().await;
        Some(((), ()))
    })
}

/// Socket location: `$XDG_RUNTIME_DIR/<name>.sock` (a private 0700
/// directory), else a per-user name in the temp directory.
pub fn socket_path(name: &str, runtime_dir: Option<std::ffi::OsString>, user: &str) -> PathBuf {
    match runtime_dir
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_dir())
    {
        Some(dir) => dir.join(format!("{name}.sock")),
        None => std::env::temp_dir().join(format!("{name}-{user}.sock")),
    }
}

#[cfg(unix)]
mod imp {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::time::Duration;

    use super::{Primary, Role, SHOW_REQUESTED};

    const IO_TIMEOUT: Duration = Duration::from_secs(1);

    /// Tries to become the primary instance on `path`.
    pub fn acquire_at(path: &Path, ask_to_show: bool) -> std::io::Result<Role> {
        match UnixListener::bind(path) {
            Ok(l) => return primary(path, l),
            Err(e) if e.kind() != std::io::ErrorKind::AddrInUse => return Err(e),
            Err(_) => {}
        }
        match UnixStream::connect(path) {
            Ok(mut s) => {
                let _ = s.set_write_timeout(Some(IO_TIMEOUT));
                if ask_to_show {
                    let _ = s.write_all(b"show\n");
                }
                Ok(Role::Secondary)
            }
            Err(_) => {
                // Nobody answers: a stale socket from a crashed instance.
                let _ = std::fs::remove_file(path);
                primary(path, UnixListener::bind(path)?)
            }
        }
    }

    fn primary(path: &Path, listener: UnixListener) -> std::io::Result<Role> {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        let _ = super::OWNED_SOCKET.set(path.to_path_buf());
        Ok(Role::Primary(Primary {
            listener: Some(listener),
        }))
    }

    impl Primary {
        /// Answers second launches on a background thread; `on_show` runs
        /// once per `show` request.
        pub fn serve(self, on_show: impl Fn() + Send + 'static) {
            let Some(listener) = self.listener else {
                return;
            };
            let spawned = std::thread::Builder::new()
                .name("single-instance".into())
                .spawn(move || {
                    for conn in listener.incoming() {
                        let Ok(conn) = conn else { continue };
                        let _ = conn.set_read_timeout(Some(IO_TIMEOUT));
                        let mut line = String::new();
                        // A request is one short line; cap what we read.
                        let n = BufReader::new(conn.take(16)).read_line(&mut line);
                        if n.is_ok() && line.trim() == "show" {
                            on_show();
                        }
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "single-instance listener not started");
            }
        }
    }

    pub fn notify_show() {
        SHOW_REQUESTED.notify_one();
    }
}

#[cfg(windows)]
mod imp {
    use std::rc::Rc;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM,
    };
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, SMTO_ABORTIFHUNG,
        SendMessageTimeoutW, WM_COPYDATA,
    };

    use super::{Primary, Role, SHOW_REQUESTED};
    use crate::tray::winmsg::{self, wide};

    /// Marks our `WM_COPYDATA` messages ("FERR").
    const MAGIC: usize = 0x4645_5252;
    /// Longest request accepted.
    const MAX_REQUEST: u32 = 512;

    /// The mutex that makes this process the primary instance.
    static MUTEX: AtomicIsize = AtomicIsize::new(0);

    pub fn release() {
        let handle = MUTEX.swap(0, Ordering::SeqCst);
        if handle != 0 {
            // SAFETY: the handle `acquire` stored, closed once.
            unsafe { CloseHandle(handle as HANDLE) };
        }
    }

    pub fn acquire(name: &str, ask_to_show: bool) -> Role {
        let class = format!("{name}.instance");
        let mutex = wide(&format!(r"Local\{name}"));
        // SAFETY: NUL-terminated name; the last error is read at once.
        let (handle, existed) = unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, mutex.as_ptr());
            (handle, GetLastError() == ERROR_ALREADY_EXISTS)
        };
        if handle.is_null() {
            tracing::warn!("single-instance lock unavailable");
            return Role::Primary(Primary { class: None });
        }
        if !existed {
            MUTEX.store(handle as isize, Ordering::SeqCst);
            return Role::Primary(Primary { class: Some(class) });
        }
        // SAFETY: our own second handle to the other instance's mutex.
        unsafe { CloseHandle(handle) };
        if ask_to_show {
            send(&class, "show");
        }
        Role::Secondary
    }

    /// Hands `request` to the running instance, waiting a little for its
    /// window in case it is still starting.
    fn send(class: &str, request: &str) {
        let class = wide(class);
        for _ in 0..20 {
            // SAFETY: NUL-terminated class name; any window title.
            let hwnd = unsafe { FindWindowW(class.as_ptr(), std::ptr::null()) };
            if hwnd.is_null() {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            let data = COPYDATASTRUCT {
                dwData: MAGIC,
                cbData: request.len() as u32,
                lpData: request.as_ptr().cast_mut().cast(),
            };
            let mut pid = 0;
            // SAFETY: `data` and `request` outlive the synchronous send; the
            // receiver only reads them. The running instance may then take
            // the foreground this launch was given.
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
                AllowSetForegroundWindow(pid);
                SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    0,
                    std::ptr::from_ref(&data) as LPARAM,
                    SMTO_ABORTIFHUNG,
                    1000,
                    std::ptr::null_mut(),
                );
            }
            return;
        }
        tracing::warn!("the running instance did not answer");
    }

    /// The text of one of our requests.
    ///
    /// # Safety
    /// `lp` must be the `LPARAM` of a `WM_COPYDATA` being handled.
    unsafe fn request<'a>(lp: LPARAM) -> Option<&'a str> {
        // SAFETY: per the contract, `lp` points at a COPYDATASTRUCT valid
        // for the duration of the message.
        let data = unsafe { (lp as *const COPYDATASTRUCT).as_ref() }?;
        if data.dwData != MAGIC || data.cbData > MAX_REQUEST || data.lpData.is_null() {
            return None;
        }
        // SAFETY: Windows copied `cbData` bytes into this process.
        let bytes =
            unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
        std::str::from_utf8(bytes).ok()
    }

    impl Primary {
        /// Answers second launches on a background thread; `on_show` runs
        /// once per `show` request.
        pub fn serve(self, on_show: impl Fn() + Send + 'static) {
            let Some(class) = self.class else {
                return;
            };
            let spawned = std::thread::Builder::new()
                .name("single-instance".into())
                .spawn(move || {
                    let handler: winmsg::Handler = Rc::new(move |_, msg, _, lp| {
                        if msg != WM_COPYDATA {
                            return None;
                        }
                        // SAFETY: `lp` belongs to this WM_COPYDATA.
                        if unsafe { request(lp) } == Some("show") {
                            on_show();
                        }
                        Some(1)
                    });
                    match winmsg::create(&class, handler) {
                        Ok(_) => winmsg::run_loop(),
                        Err(e) => {
                            tracing::warn!(error = %e, "single-instance listener not started");
                        }
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "single-instance listener not started");
            }
        }
    }

    pub fn notify_show() {
        SHOW_REQUESTED.notify_one();
    }
}

#[cfg(not(any(unix, windows)))]
mod imp {
    use super::{Primary, SHOW_REQUESTED};

    impl Primary {
        pub fn serve(self, _on_show: impl Fn() + Send + 'static) {}
    }

    pub fn notify_show() {
        SHOW_REQUESTED.notify_one();
    }
}

#[cfg(unix)]
pub use imp::acquire_at;

/// Becomes the primary instance, or asks the running one to show its window
/// (`ask_to_show`; false for `--minimized` launches). Failures to use the
/// socket are logged and treated as "primary": better two instances than
/// none.
pub fn acquire(name: &str, ask_to_show: bool) -> Role {
    #[cfg(unix)]
    {
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        let path = socket_path(name, std::env::var_os("XDG_RUNTIME_DIR"), &user);
        match acquire_at(&path, ask_to_show) {
            Ok(role) => role,
            Err(e) => {
                tracing::warn!(error = %e, "single-instance lock unavailable");
                Role::Primary(Primary { listener: None })
            }
        }
    }
    #[cfg(windows)]
    {
        imp::acquire(name, ask_to_show)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (name, ask_to_show);
        Role::Primary(Primary {})
    }
}

/// Called by the accept thread of the running instance.
pub fn request_show_locally() {
    imp::notify_show();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn socket_path_prefers_the_runtime_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let p = socket_path("dev.ferro.x", Some(tmp.path().into()), "bob");
        assert_eq!(p, tmp.path().join("dev.ferro.x.sock"));
        let p = socket_path("dev.ferro.x", Some("/definitely/not/here".into()), "bob");
        assert_eq!(p, std::env::temp_dir().join("dev.ferro.x-bob.sock"));
        let p = socket_path("dev.ferro.x", None, "bob");
        assert_eq!(p, std::env::temp_dir().join("dev.ferro.x-bob.sock"));
    }

    #[test]
    fn second_launch_asks_the_first_to_show() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.sock");
        let Role::Primary(first) = acquire_at(&path, true).unwrap() else {
            panic!("first launch must be primary");
        };
        let (tx, rx) = mpsc::channel();
        first.serve(move || {
            let _ = tx.send(());
        });
        assert!(matches!(acquire_at(&path, true).unwrap(), Role::Secondary));
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // `--minimized` launches do not ask for the window.
        assert!(matches!(acquire_at(&path, false).unwrap(), Role::Secondary));
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn stale_socket_is_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("b.sock");
        // A crashed instance leaves the socket file behind.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        assert!(matches!(acquire_at(&path, true).unwrap(), Role::Primary(_)));
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn second_launch_asks_the_first_to_show() {
        let name = format!("dev.ferro.test.{}", std::process::id());
        let Role::Primary(first) = acquire(&name, true) else {
            panic!("first launch must be primary");
        };
        let (tx, rx) = mpsc::channel();
        first.serve(move || {
            let _ = tx.send(());
        });
        assert!(matches!(acquire(&name, true), Role::Secondary));
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // `--minimized` launches do not ask for the window.
        assert!(matches!(acquire(&name, false), Role::Secondary));
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        release();
        assert!(matches!(acquire(&name, false), Role::Primary(_)));
        release();
    }
}
