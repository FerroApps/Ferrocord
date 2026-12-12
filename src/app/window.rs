//! Main-window lifecycle and tray preferences (pure, unit-tested).
//!
//! The app runs as an `iced::daemon`: the main window is opened and closed
//! on demand. Hiding to the tray CLOSES the window so the renderer and its
//! surfaces are freed; the app state stays in memory and the network
//! connection stays up.

use iced::{Point, Size};

use crate::store::Store;
use crate::tray::Command;

use super::message::Ui;

/// Whether a StatusNotifierWatcher (tray host) accepted our icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayHost {
    /// Still registering.
    Unknown,
    Available,
    /// No tray: closing the window quits, as in a normal app.
    Unavailable,
}

/// What the app has to do to the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Open,
    Close,
    /// Bring an already visible window to the front.
    Raise,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowState {
    /// The main window exists (is shown).
    pub visible: bool,
    pub host: TrayHost,
    /// Closing the window hides it instead of quitting (while a tray exists).
    pub close_to_tray: bool,
}

impl WindowState {
    /// Initial state. With `tray` and `start_hidden` no window is opened;
    /// it appears if no tray host turns up (never an unreachable process).
    pub fn boot(tray: bool, start_hidden: bool, close_to_tray: bool) -> (Self, Action) {
        let hidden = tray && start_hidden;
        let state = Self {
            visible: !hidden,
            host: if tray {
                TrayHost::Unknown
            } else {
                TrayHost::Unavailable
            },
            close_to_tray,
        };
        let action = if hidden { Action::None } else { Action::Open };
        (state, action)
    }

    pub fn tray_available(&self) -> bool {
        self.host == TrayHost::Available
    }

    /// The tray registered (or came back).
    pub fn tray_ready(&mut self) {
        self.host = TrayHost::Available;
    }

    /// The tray is gone: a hidden window must come back.
    pub fn tray_lost(&mut self) -> Action {
        self.host = TrayHost::Unavailable;
        if self.visible {
            Action::None
        } else {
            self.visible = true;
            Action::Open
        }
    }

    pub fn show(&mut self) -> Action {
        if self.visible {
            Action::Raise
        } else {
            self.visible = true;
            Action::Open
        }
    }

    /// Hide from the tray menu. Without a tray there is nothing to bring
    /// the window back, so it stays.
    pub fn hide(&mut self) -> Action {
        if self.visible && self.tray_available() {
            self.visible = false;
            Action::Close
        } else {
            Action::None
        }
    }

    pub fn toggle(&mut self) -> Action {
        if self.visible {
            self.hide()
        } else {
            self.show()
        }
    }

    /// The user closed the window (title bar, Alt+F4).
    pub fn close_requested(&mut self) -> Action {
        if self.visible && self.close_to_tray && self.tray_available() {
            self.visible = false;
            Action::Close
        } else {
            Action::Exit
        }
    }
}

/// Maps a tray command to the UI message that carries it out.
pub fn command_to_ui(c: Command) -> Ui {
    match c {
        Command::Toggle => Ui::ToggleWindow,
        Command::Show => Ui::ShowWindow,
        Command::Hide => Ui::HideWindow,
        Command::SetStatus(p) => Ui::SetStatus(p),
        Command::ToggleMute => Ui::ToggleMuted,
        Command::ToggleStartMinimized => Ui::ToggleStartMinimized,
        Command::Quit => Ui::Quit,
    }
}

/// Window size and position to restore when the window is shown again, also
/// after a restart.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub size: Size,
    /// Unknown on Wayland, where clients cannot read or set it.
    pub position: Option<Point>,
    /// `size` and `position` are then the ones to un-maximize to.
    pub maximized: bool,
}

pub const KEY_WINDOW: &str = "pref.window";

impl Geometry {
    /// The geometry to keep for a window that now looks like `now`: a
    /// maximized one keeps the earlier normal size to return to.
    pub fn remember(previous: Option<Self>, now: Self) -> Self {
        if !now.maximized {
            return now;
        }
        Self {
            size: previous.map_or(DEFAULT_SIZE, |p| p.size),
            position: previous.and_then(|p| p.position),
            maximized: true,
        }
    }

    pub fn encode(self) -> String {
        let (x, y) = self.position.map_or_else(
            || ("-".to_owned(), "-".to_owned()),
            |p| (p.x.to_string(), p.y.to_string()),
        );
        format!(
            "{} {} {x} {y} {}",
            self.size.width,
            self.size.height,
            u8::from(self.maximized)
        )
    }

    pub fn decode(s: &str) -> Option<Self> {
        let mut parts = s.split_whitespace();
        let number = |s: &str| s.parse::<f32>().ok().filter(|v| v.is_finite());
        let size = Size::new(number(parts.next()?)?, number(parts.next()?)?);
        let (x, y) = (parts.next()?, parts.next()?);
        let position = number(x).zip(number(y)).map(|(x, y)| Point::new(x, y));
        Some(Self {
            size,
            position,
            maximized: parts.next()? == "1",
        })
    }

    /// Drops a position that would put the window off `screen` (a monitor
    /// that is gone), so it opens where the system likes.
    pub fn on_screen(mut self, screen: Option<iced::Rectangle>) -> Self {
        if let (Some(s), Some(p)) = (screen, self.position) {
            // Enough of the title bar to grab.
            let reachable = p.x + self.size.width > s.x + 80.0
                && p.x < s.x + s.width - 80.0
                && p.y > s.y - 20.0
                && p.y < s.y + s.height - 40.0;
            if !reachable {
                self.position = None;
            }
        }
        self
    }
}

/// The rectangle covering every monitor, where the platform tells (Windows).
pub fn virtual_screen() -> Option<iced::Rectangle> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
        };
        // SAFETY: plain metric queries.
        let [x, y, width, height] = [
            SM_XVIRTUALSCREEN,
            SM_YVIRTUALSCREEN,
            SM_CXVIRTUALSCREEN,
            SM_CYVIRTUALSCREEN,
        ]
        .map(|m| unsafe { GetSystemMetrics(m) } as f32);
        (width > 0.0 && height > 0.0).then_some(iced::Rectangle {
            x,
            y,
            width,
            height,
        })
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub const DEFAULT_SIZE: Size = Size::new(1280.0, 800.0);
pub const MIN_SIZE: Size = Size::new(940.0, 500.0);

/// The size of a fresh window: [`DEFAULT_SIZE`], or `FERROCORD_SHOT_SIZE=WxH`
/// (taller captures of the `--screenshot` screens, for visual comparisons).
fn shot_size() -> Size {
    std::env::var("FERROCORD_SHOT_SIZE")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some(Size::new(w.parse().ok()?, h.parse().ok()?))
        })
        .map_or(DEFAULT_SIZE, |s: Size| {
            Size::new(s.width.max(MIN_SIZE.width), s.height.max(MIN_SIZE.height))
        })
}

/// Settings for (re)opening the main window.
pub fn window_settings(
    resizable: bool,
    decorations: bool,
    last: Option<Geometry>,
) -> iced::window::Settings {
    let size = last.map_or_else(shot_size, |g| {
        Size::new(
            g.size.width.max(MIN_SIZE.width),
            g.size.height.max(MIN_SIZE.height),
        )
    });
    let position = last.and_then(|g| g.position).map_or(
        iced::window::Position::Default,
        iced::window::Position::Specific,
    );
    iced::window::Settings {
        size,
        maximized: last.is_some_and(|g| g.maximized),
        position,
        min_size: Some(MIN_SIZE),
        resizable,
        // Ferrocord draws its own title bar unless the system's is chosen.
        decorations,
        // The app decides between "hide to tray" and "quit".
        exit_on_close_request: false,
        platform_specific: iced::window::settings::PlatformSpecific {
            #[cfg(target_os = "linux")]
            application_id: crate::config::APP_ID.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// User preferences related to the tray. Persisted in the SQLite `meta`
/// table (keys survive logout, see `Store::clear`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prefs {
    pub close_to_tray: bool,
    pub start_minimized: bool,
    /// Tray "Mute notifications": no desktop notifications (badges stay).
    pub muted: bool,
    /// "Reduce motion": avatars, emoji, decorations and profile effects
    /// stay still.
    pub reduce_motion: bool,
    /// "Play GIFs automatically": GIFs, animated emoji and stickers in
    /// messages play while the window is focused (the official client's
    /// default). Off: they animate only while their message is hovered.
    pub autoplay_gifs: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            start_minimized: false,
            muted: false,
            reduce_motion: false,
            autoplay_gifs: true,
        }
    }
}

pub const KEY_CLOSE_TO_TRAY: &str = "pref.close_to_tray";
pub const KEY_START_MINIMIZED: &str = "pref.start_minimized";
pub const KEY_MUTED: &str = "pref.muted";
pub const KEY_REDUCE_MOTION: &str = "pref.reduce_motion";
pub const KEY_AUTOPLAY_GIFS: &str = "pref.autoplay_gifs";

impl Prefs {
    pub fn load(store: &Store) -> Self {
        let d = Self::default();
        let flag = |key: &str, default: bool| match store.meta(key) {
            Ok(Some(v)) => v == "1",
            _ => default,
        };
        Self {
            close_to_tray: flag(KEY_CLOSE_TO_TRAY, d.close_to_tray),
            start_minimized: flag(KEY_START_MINIMIZED, d.start_minimized),
            muted: flag(KEY_MUTED, d.muted),
            reduce_motion: flag(KEY_REDUCE_MOTION, d.reduce_motion),
            autoplay_gifs: flag(KEY_AUTOPLAY_GIFS, d.autoplay_gifs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::model::Presence;

    fn visible_with_tray() -> WindowState {
        let (mut w, a) = WindowState::boot(true, false, true);
        assert_eq!(a, Action::Open);
        w.tray_ready();
        w
    }

    #[test]
    fn visible_hidden_shown() {
        let mut w = visible_with_tray();
        assert_eq!(w.close_requested(), Action::Close);
        assert!(!w.visible);
        assert_eq!(w.show(), Action::Open);
        assert!(w.visible);
        assert_eq!(w.show(), Action::Raise);
        assert_eq!(w.toggle(), Action::Close);
        assert_eq!(w.toggle(), Action::Open);
    }

    #[test]
    fn closing_quits_without_a_tray_host() {
        let (mut w, _) = WindowState::boot(true, false, true);
        // Host not registered yet.
        assert_eq!(w.close_requested(), Action::Exit);
        w.tray_ready();
        w.tray_lost();
        assert_eq!(w.close_requested(), Action::Exit);
        let (mut w, a) = WindowState::boot(false, true, true);
        assert_eq!(a, Action::Open, "no tray: --minimized cannot hide");
        assert_eq!(w.close_requested(), Action::Exit);
    }

    #[test]
    fn close_to_tray_can_be_turned_off() {
        let (mut w, _) = WindowState::boot(true, false, false);
        w.tray_ready();
        assert_eq!(w.close_requested(), Action::Exit);
        // The tray menu can still hide it.
        assert_eq!(w.hide(), Action::Close);
    }

    #[test]
    fn minimized_start_opens_no_window() {
        let (mut w, a) = WindowState::boot(true, true, true);
        assert_eq!(a, Action::None);
        assert!(!w.visible);
        w.tray_ready();
        assert!(!w.visible);
        assert_eq!(w.show(), Action::Open);
    }

    #[test]
    fn minimized_start_without_a_tray_host_shows_the_window() {
        let (mut w, _) = WindowState::boot(true, true, true);
        assert_eq!(w.tray_lost(), Action::Open);
        assert!(w.visible);
        assert_eq!(w.host, TrayHost::Unavailable);
    }

    #[test]
    fn losing_the_tray_brings_back_a_hidden_window() {
        let mut w = visible_with_tray();
        assert_eq!(w.hide(), Action::Close);
        assert_eq!(w.tray_lost(), Action::Open);
        assert!(w.visible);
        // A visible window just stays when the tray disappears.
        let mut v = visible_with_tray();
        assert_eq!(v.tray_lost(), Action::None);
        // The panel returning makes hiding possible again.
        v.tray_ready();
        assert_eq!(v.hide(), Action::Close);
    }

    #[test]
    fn hide_needs_a_tray() {
        let (mut w, _) = WindowState::boot(false, false, true);
        assert_eq!(w.hide(), Action::None);
        assert_eq!(w.toggle(), Action::None);
        assert!(w.visible);
    }

    #[test]
    fn tray_commands_map_to_messages() {
        use Command::*;
        assert!(matches!(command_to_ui(Toggle), Ui::ToggleWindow));
        assert!(matches!(command_to_ui(Show), Ui::ShowWindow));
        assert!(matches!(command_to_ui(Hide), Ui::HideWindow));
        assert!(matches!(
            command_to_ui(SetStatus(Presence::Dnd)),
            Ui::SetStatus(Presence::Dnd)
        ));
        assert!(matches!(command_to_ui(ToggleMute), Ui::ToggleMuted));
        assert!(matches!(
            command_to_ui(ToggleStartMinimized),
            Ui::ToggleStartMinimized
        ));
        assert!(matches!(command_to_ui(Quit), Ui::Quit));
    }

    #[test]
    fn reopening_restores_geometry_within_limits() {
        let s = window_settings(true, true, None);
        assert!(s.decorations);
        assert!(!window_settings(true, false, None).decorations);
        assert_eq!(s.size, DEFAULT_SIZE);
        assert!(matches!(s.position, iced::window::Position::Default));
        assert!(!s.exit_on_close_request);
        let g = Geometry {
            size: Size::new(1000.0, 650.0),
            position: Some(Point::new(40.0, 60.0)),
            maximized: false,
        };
        let s = window_settings(true, true, Some(g));
        assert_eq!(s.size, g.size);
        assert!(matches!(
            s.position,
            iced::window::Position::Specific(p) if p == Point::new(40.0, 60.0)
        ));
        let tiny = Geometry {
            size: Size::new(10.0, 10.0),
            position: None,
            maximized: true,
        };
        let s = window_settings(true, true, Some(tiny));
        assert_eq!(s.size, MIN_SIZE);
        assert!(s.maximized);
    }

    #[test]
    fn geometry_survives_a_restart() {
        let normal = Geometry {
            size: Size::new(1000.0, 650.5),
            position: Some(Point::new(-1200.0, 60.0)),
            maximized: false,
        };
        assert_eq!(Geometry::decode(&normal.encode()), Some(normal));
        let unplaced = Geometry {
            position: None,
            ..normal
        };
        assert_eq!(Geometry::decode(&unplaced.encode()), Some(unplaced));
        for junk in ["", "1000", "a b - - 0", "NaN 600 0 0 0"] {
            assert_eq!(Geometry::decode(junk), None, "{junk}");
        }
        // Maximizing keeps the size to come back to.
        let maximized = Geometry {
            size: Size::new(1920.0, 1040.0),
            position: Some(Point::new(-8.0, -8.0)),
            maximized: true,
        };
        let kept = Geometry::remember(Some(normal), maximized);
        assert_eq!((kept.size, kept.position), (normal.size, normal.position));
        assert!(kept.maximized);
        assert_eq!(Geometry::remember(Some(maximized), normal), normal);
    }

    #[test]
    fn a_window_from_a_missing_monitor_is_placed_anew() {
        let screen = Some(iced::Rectangle {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        });
        let at = |x, y| Geometry {
            size: Size::new(1000.0, 650.0),
            position: Some(Point::new(x, y)),
            maximized: false,
        };
        assert!(at(40.0, 60.0).on_screen(screen).position.is_some());
        assert!(at(-500.0, 0.0).on_screen(screen).position.is_some());
        assert!(at(2500.0, 60.0).on_screen(screen).position.is_none());
        assert!(at(-1500.0, 60.0).on_screen(screen).position.is_none());
        assert!(at(40.0, 2000.0).on_screen(screen).position.is_none());
        assert!(at(2500.0, 60.0).on_screen(None).position.is_some());
    }

    #[test]
    fn prefs_default_and_roundtrip() {
        let store = Store::open(None).unwrap();
        assert_eq!(Prefs::load(&store), Prefs::default());
        assert!(Prefs::default().close_to_tray);
        store.set_meta(KEY_CLOSE_TO_TRAY, "0").unwrap();
        store.set_meta(KEY_START_MINIMIZED, "1").unwrap();
        store.set_meta(KEY_MUTED, "1").unwrap();
        let p = Prefs::load(&store);
        assert!(!p.close_to_tray && p.start_minimized && p.muted);
    }

    #[test]
    fn prefs_survive_logout() {
        let store = Store::open(None).unwrap();
        store.set_meta(KEY_MUTED, "1").unwrap();
        store.set_meta("selected_channel", "42").unwrap();
        store.clear().unwrap();
        assert!(Prefs::load(&store).muted);
        assert_eq!(store.meta("selected_channel").unwrap(), None);
    }
}
