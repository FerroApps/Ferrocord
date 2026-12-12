//! Ferrocord's own title bar and window frame. With the system title bar
//! off (the default on Windows) the window has no decorations: the bar,
//! its buttons and the resize edges are drawn and handled here, on top of
//! what iced offers (`window::drag`, `drag_resize`, `toggle_maximize`).
//!
//! On Windows the window is also subclassed (`app::snap`) so the system
//! hit test (`app::hit_test`) drives the drag, the edges, docking against a
//! screen edge and Windows 11's layouts flyout on the maximize button; then
//! the drag, the double click and the resize strips below are not used.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iced::Task;
use iced::window::Direction;

use super::{App, Message, Ui, snap};

/// What the help button opens: the README on the fork's page.
pub const HELP_URL: &str = "https://github.com/Kartudev/Ferrocord#readme";

/// Width of the invisible strip along each edge that resizes the window.
pub const RESIZE_EDGE: f32 = 5.0;

/// Two presses on the bar this close together maximize or restore.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// A press on the title bar, the window's buttons and its edges.
#[derive(Debug, Clone, Copy)]
pub enum ChromeUi {
    /// Press on the bar's free area: moves the window, or (twice in a row)
    /// maximizes it.
    Press,
    ToggleMaximize,
    Minimize,
    /// Grab of an edge or corner.
    Resize(Direction),
    /// The window changed size: ask whether it is maximized now.
    Resized,
    Maximized(bool),
    Help,
    /// The system hit test changed the maximize button's hover or press.
    Native,
}

/// Whether Ferrocord draws its own title bar: the user did not ask for the
/// system one, or the screen is a `--screenshot` (no window manager there).
pub fn wants_custom_titlebar(system_titlebar: bool, screenshot: bool) -> bool {
    screenshot || !system_titlebar
}

/// The platform's default for "Use the system title bar": on in Linux,
/// where window managers differ and tiling ones draw their own, off elsewhere.
pub const fn system_titlebar_default() -> bool {
    !cfg!(windows)
}

/// Whether a press at `now` after one at `previous` is a double click.
pub fn is_double_click(previous: Option<Instant>, now: Instant) -> bool {
    previous.is_some_and(|p| now.saturating_duration_since(p) <= DOUBLE_CLICK)
}

/// Mirror of [`App::custom_titlebar`] for the event mapper, which has no app
/// at hand: window resizes only matter while the maximize button shows state.
static CUSTOM: AtomicBool = AtomicBool::new(false);

pub fn custom_titlebar_active() -> bool {
    CUSTOM.load(Ordering::Relaxed)
}

impl App {
    /// Whether the window has Ferrocord's own title bar (and no system one).
    pub fn custom_titlebar(&self) -> bool {
        wants_custom_titlebar(
            self.settings.local.system_titlebar,
            self.cfg.screenshot.is_some(),
        )
    }

    /// Height the bar takes from the top of the window (0 without it).
    pub fn titlebar_height(&self) -> f32 {
        if self.custom_titlebar() {
            self.theme.metrics.titlebar_height
        } else {
            0.0
        }
    }

    pub(super) fn sync_chrome_flag(&self) {
        CUSTOM.store(self.custom_titlebar(), Ordering::Relaxed);
    }

    /// The window flips its decorations when the setting changed which bar
    /// is in use.
    pub(super) fn apply_titlebar_change(&mut self, was_custom: bool) -> Task<Message> {
        self.sync_chrome_flag();
        match self.window_id {
            Some(id) if was_custom != self.custom_titlebar() => {
                // The native hit test only belongs with our own bar.
                let hit_test = if self.custom_titlebar() {
                    snap::install_task(id)
                } else {
                    snap::remove_task(id)
                };
                Task::batch([iced::window::toggle_decorations(id), hit_test])
            }
            _ => Task::none(),
        }
    }

    /// Tells the hit test which bar layout is drawn (login or main).
    pub(super) fn sync_snap_layout(&self) {
        snap::set_main(self.screen() == super::Screen::Main);
    }

    pub(super) fn update_chrome(&mut self, u: ChromeUi) -> Task<Message> {
        if matches!(u, ChromeUi::Native) {
            self.max_button_lit = snap::max_lit();
            return Task::none();
        }
        let Some(id) = self.window_id else {
            return Task::none();
        };
        match u {
            ChromeUi::Press => {
                let now = Instant::now();
                if is_double_click(self.title_press.take(), now) {
                    return self.update_chrome(ChromeUi::ToggleMaximize);
                }
                self.title_press = Some(now);
                iced::window::drag(id)
            }
            ChromeUi::ToggleMaximize => {
                self.maximized = !self.maximized;
                iced::window::toggle_maximize(id)
            }
            ChromeUi::Minimize => iced::window::minimize(id, true),
            ChromeUi::Resize(direction) => iced::window::drag_resize(id, direction),
            ChromeUi::Resized => {
                if !self.custom_titlebar() {
                    return Task::none();
                }
                iced::window::is_maximized(id)
                    .map(|m| Message::Ui(Ui::Chrome(ChromeUi::Maximized(m))))
            }
            ChromeUi::Maximized(m) => {
                self.maximized = m;
                Task::none()
            }
            ChromeUi::Help => self.update_ui(Ui::OpenUrl(HELP_URL.into())),
            ChromeUi::Native => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::settings::LocalChange;
    use crate::config::Config;

    #[test]
    fn the_bar_is_ours_unless_the_system_one_is_asked_for() {
        assert!(wants_custom_titlebar(false, false));
        assert!(!wants_custom_titlebar(true, false));
        // Screenshots have no window manager to draw one.
        assert!(wants_custom_titlebar(true, true));
    }

    #[test]
    fn linux_defaults_to_the_system_bar_and_windows_to_ours() {
        assert_eq!(system_titlebar_default(), !cfg!(windows));
    }

    #[test]
    fn two_quick_presses_are_a_double_click() {
        let t = Instant::now();
        assert!(!is_double_click(None, t));
        assert!(is_double_click(Some(t), t + Duration::from_millis(250)));
        assert!(!is_double_click(Some(t), t + Duration::from_millis(900)));
    }

    #[test]
    fn the_setting_swaps_the_bar_and_reserves_its_height() {
        let mut a = App::boot(Config::for_tests()).0;
        // Tests are not screenshots: the setting decides.
        a.settings.local.apply(LocalChange::SystemTitlebar(false));
        assert!(a.custom_titlebar());
        assert_eq!(a.titlebar_height(), a.theme.metrics.titlebar_height);
        a.settings.local.apply(LocalChange::SystemTitlebar(true));
        assert!(!a.custom_titlebar());
        assert_eq!(a.titlebar_height(), 0.0);
    }

    #[test]
    fn window_buttons_do_nothing_without_a_window() {
        let mut a = App::boot(Config::for_tests()).0;
        a.window_id = None;
        let _ = a.update(Message::Ui(Ui::Chrome(ChromeUi::ToggleMaximize)));
        assert!(!a.maximized, "no window: nothing to maximize");
        let _ = a.update(Message::Ui(Ui::Chrome(ChromeUi::Maximized(true))));
        assert!(!a.maximized);
    }

    #[test]
    fn maximizing_is_tracked() {
        let mut a = App::boot(Config::for_tests()).0;
        a.window_id = Some(iced::window::Id::unique());
        let _ = a.update(Message::Ui(Ui::Chrome(ChromeUi::ToggleMaximize)));
        assert!(a.maximized);
        let _ = a.update(Message::Ui(Ui::Chrome(ChromeUi::Maximized(false))));
        assert!(!a.maximized);
    }
}
