//! System tray / background mode.
//!
//! * `model` (pure, all platforms): what the tray shows (`TrayModel`) and what
//!   it can ask for (`Command`). Unit-tested without D-Bus.
//! * `sni` (Linux): the StatusNotifierItem service, built on `ksni`.
//! * `win` (Windows): a notification-area icon (`Shell_NotifyIconW`) with
//!   the menu described by `menu`; `taskbar` puts the `badge` with the
//!   mention count on the taskbar button.
//! * `stub` (other platforms): no tray; closing the window quits. Not
//!   implemented on macOS.
//! * `protocol`: the opt-in `discord://` handler registration (Windows).
//! * `shortcut`: the opt-in Start menu shortcut (Windows).
//! * `autostart`: the XDG autostart entry written by the settings toggle.
//! * `instance`: single-instance lock; a second launch asks the first one to
//!   show its window.
//!
//! Like `net`, nothing here imports iced widgets.

pub mod autostart;
pub mod badge;
pub mod instance;
pub mod menu;
pub mod model;
pub mod protocol;
pub mod shortcut;

#[cfg(any(target_os = "linux", windows))]
mod icon;
#[cfg(target_os = "linux")]
mod sni;
#[cfg(target_os = "linux")]
pub use sni::events;

#[cfg(windows)]
mod taskbar;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod winmsg;
#[cfg(windows)]
pub use taskbar::set_overlay;
#[cfg(windows)]
pub use win::events;

#[cfg(not(any(target_os = "linux", windows)))]
mod stub;
#[cfg(not(any(target_os = "linux", windows)))]
pub use stub::events;

pub use model::{Command, Control, Event, TrayModel};
