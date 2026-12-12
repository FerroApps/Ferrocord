//! Ferrocord's own title bar and the invisible edges that resize the
//! window (`app::chrome`). Both are empty slots while the system's title bar
//! is in use, so the widget tree keeps its shape.

use iced::widget::{Space, button, column, container, mouse_area, row, stack, text, tooltip};
use iced::window::Direction;
use iced::{Alignment, Background, Border, Color, Length, Padding, mouse};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER_SEMIBOLD, Palette};
use super::{El, initials_circle, ui};
use crate::app::chrome::{ChromeUi, RESIZE_EDGE};
use crate::app::friends::HomePage;
use crate::app::panels::Popover;
use crate::app::snap;
use crate::app::{App, Ui, View};
use crate::i18n::tr;

const NAV_W: f32 = theme::TITLEBAR_NAV_W;
const BUTTON_W: f32 = theme::TITLEBAR_BUTTON_W;
/// Room kept free on each side of the title for the buttons.
const SIDE_ROOM: f32 = 230.0;
const TITLE_SIZE: f32 = 12.0;

/// The bar, or an empty slot.
pub fn bar(app: &App) -> El<'_> {
    if !app.custom_titlebar() {
        return super::empty();
    }
    let mut p = app.theme.palette;
    let main = app.screen() == crate::app::Screen::Main;
    if !main {
        // Over the login page's gradient the bar is light in every theme.
        p.text_normal = Color::WHITE;
        p.text_secondary = Color {
            a: 0.85,
            ..Color::WHITE
        };
        p.header_text = Color::WHITE;
    }

    let tip = |content, label| tip(p, content, label);
    let enabled = |on: bool| if on { p.text_secondary } else { dim(p) };

    // Left: back and forward through the visited channels (Alt+Left / Right).
    let left: El<'_> = if main {
        let back = app.can_go_back();
        let forward = app.can_go_forward();
        row![
            tip(
                control(
                    p,
                    Icon::ArrowLeft,
                    16.0,
                    enabled(back),
                    NAV_W,
                    back.then(|| ui(Ui::NavBack)),
                    Look::Plain,
                ),
                tr("Back"),
            ),
            tip(
                control(
                    p,
                    Icon::ArrowRight,
                    16.0,
                    enabled(forward),
                    NAV_W,
                    forward.then(|| ui(Ui::NavForward)),
                    Look::Plain,
                ),
                tr("Go Forward"),
            ),
        ]
        .padding(Padding::ZERO.left(theme::TITLEBAR_NAV_PAD))
        .into()
    } else {
        Space::new().into()
    };

    // Right: inbox and help, then the window's own buttons.
    let maximize_icon = if app.maximized {
        Icon::WindowRestore
    } else {
        Icon::WindowMaximize
    };
    let window_buttons = row![
        control(
            p,
            Icon::WindowMinimize,
            12.0,
            p.text_secondary,
            BUTTON_W,
            Some(ui(Ui::Chrome(ChromeUi::Minimize))),
            Look::Plain,
        ),
        control(
            p,
            maximize_icon,
            12.0,
            p.text_secondary,
            BUTTON_W,
            Some(ui(Ui::Chrome(ChromeUi::ToggleMaximize))),
            if app.max_button_lit {
                Look::Lit
            } else {
                Look::Plain
            },
        ),
        control(
            p,
            Icon::X,
            14.0,
            p.text_secondary,
            BUTTON_W,
            // The same as the system's close button: hides to the tray when
            // that option is on.
            Some(ui(Ui::CloseRequested)),
            Look::Danger,
        ),
    ];
    let mut right = row![].align_y(Alignment::Center);
    if main {
        let inbox_open = app.panels.open == Some(Popover::Inbox);
        right = right
            .push(tip(
                control(
                    p,
                    Icon::Inbox,
                    16.0,
                    if inbox_open {
                        p.header_text
                    } else {
                        p.text_secondary
                    },
                    BUTTON_W,
                    Some(ui(Ui::TogglePopover(Popover::Inbox))),
                    Look::Plain,
                ),
                tr("Inbox"),
            ))
            .push(tip(
                control(
                    p,
                    Icon::CircleHelp,
                    16.0,
                    p.text_secondary,
                    BUTTON_W,
                    Some(ui(Ui::Chrome(ChromeUi::Help))),
                    Look::Plain,
                ),
                tr("Help"),
            ))
            .push(Space::new().width(theme::TITLEBAR_BUTTONS_GAP));
    }
    let right = right.push(window_buttons);

    let controls = row![left, Space::new().width(Length::Fill), right]
        .height(Length::Fill)
        .align_y(Alignment::Center);
    let centered = container(title(app, p))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([0.0, SIDE_ROOM]))
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .clip(true);
    // Free parts of the bar drag the window; two quick presses maximize it.
    // With the native hit test (Windows) the system does all of that.
    let area = mouse_area(stack![centered, controls]);
    let area = if snap::active() {
        area
    } else {
        area.on_press(ui(Ui::Chrome(ChromeUi::Press)))
    };
    container(area)
        .width(Length::Fill)
        .height(app.theme.metrics.titlebar_height)
        .style(move |_| container::Style {
            // Over the login page the bar shows its background through.
            background: main.then_some(Background::Color(p.bg_app)),
            ..Default::default()
        })
        .into()
}

/// A colour for a button that does nothing now.
fn dim(p: Palette) -> Color {
    Color {
        a: 0.35,
        ..p.text_muted
    }
}

/// How a button of the bar lights up.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    /// Red when hovered (close).
    Danger,
    /// Already lit: the pointer is on it but the system owns the mouse there
    /// (the maximize button on Windows, see `app::snap`).
    Lit,
}

/// A flat button of the bar.
fn control<'a>(
    p: Palette,
    i: Icon,
    size: f32,
    color: Color,
    width: f32,
    on_press: Option<crate::app::Message>,
    look: Look,
) -> El<'a> {
    button(container(icon(i, size, color)).center(Length::Fill))
        .width(width)
        .height(Length::Fill)
        .padding(0)
        .on_press_maybe(on_press)
        .style(move |_, status| {
            let lit = look == Look::Lit
                || matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: lit.then_some(Background::Color(if look == Look::Danger {
                    p.danger
                } else {
                    p.bg_hover
                })),
                text_color: color,
                border: Border::default(),
                ..Default::default()
            }
        })
        .into()
}

/// One label of the centred title.
fn name<'a>(p: Palette, s: String) -> El<'a> {
    emoji_text(s, TITLE_SIZE, p.text_normal, INTER_SEMIBOLD, false)
}

fn title<'a>(app: &'a App, p: Palette) -> El<'a> {
    if app.screen() != crate::app::Screen::Main {
        return name(p, "Ferrocord".into());
    }
    // Like Discord: the server's icon and name in a server, "Direct
    // Messages" with the home icon in a DM, "Friends" on the friends page
    // (never the channel).
    let with_icon = |lead: El<'a>, label: String| -> El<'a> {
        row![lead, name(p, label)]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
    };
    // The discovery page covers the app and has its own name.
    if app.discover.is_some() {
        return with_icon(
            icon(Icon::Compass, 14.0, p.channel_icon),
            tr("Discover").to_owned(),
        );
    }
    match app.view {
        View::Home(None) if app.home_page() == Some(HomePage::Requests) => with_icon(
            icon(Icon::Mail, 14.0, p.channel_icon),
            tr("Message Requests").to_owned(),
        ),
        View::Home(None) => with_icon(
            icon(Icon::Users, 14.0, p.channel_icon),
            tr("Friends").to_owned(),
        ),
        View::Home(Some(_)) => with_icon(
            icon(Icon::MessageCircle, 14.0, p.channel_icon),
            tr("Direct Messages").to_owned(),
        ),
        View::Guild { guild, .. } => match app.chat.guild(guild) {
            Some(g) => {
                let lead: El<'a> = match app.guild_icon(g) {
                    Some(h) => iced::widget::image(h.clone())
                        .width(16)
                        .height(16)
                        .border_radius(theme::rail_radius(16.0))
                        .into(),
                    None => initials_circle(&p, &g.name, theme::default_avatar_color(g.id.0), 16.0),
                };
                with_icon(lead, g.name.clone())
            }
            None => name(p, String::new()),
        },
    }
}

/// One invisible grip of the frame.
fn grip<'a>(w: Length, h: Length, d: Direction, cursor: mouse::Interaction) -> El<'a> {
    mouse_area(Space::new().width(w).height(h))
        .on_press(ui(Ui::Chrome(ChromeUi::Resize(d))))
        .interaction(cursor)
        .into()
}

/// The eight grips around the window (corners and edges), on top of
/// everything. Absent when maximized.
pub fn frame(app: &App) -> El<'_> {
    // With the native hit test the system resizes by the edges.
    if !app.custom_titlebar() || app.maximized || snap::active() {
        return super::empty();
    }
    use mouse::Interaction as I;
    let fill = Length::Fill;
    let fixed = Length::Fixed(RESIZE_EDGE);
    let top = row![
        grip(
            fixed,
            fixed,
            Direction::NorthWest,
            I::ResizingDiagonallyDown
        ),
        grip(fill, fixed, Direction::North, I::ResizingVertically),
        grip(fixed, fixed, Direction::NorthEast, I::ResizingDiagonallyUp),
    ];
    let middle = row![
        grip(fixed, fill, Direction::West, I::ResizingHorizontally),
        Space::new().width(fill),
        grip(fixed, fill, Direction::East, I::ResizingHorizontally),
    ]
    .height(fill);
    let bottom = row![
        grip(fixed, fixed, Direction::SouthWest, I::ResizingDiagonallyUp),
        grip(fill, fixed, Direction::South, I::ResizingVertically),
        grip(
            fixed,
            fixed,
            Direction::SouthEast,
            I::ResizingDiagonallyDown
        ),
    ];
    column![top, middle, bottom]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// `content` with a tooltip below it.
fn tip<'a>(p: Palette, content: El<'a>, label: &'static str) -> El<'a> {
    tooltip(
        content,
        container(
            text(label)
                .size(13)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
        )
        .padding(Padding::from([6, 10]))
        .style(theme::rounded_bg(p.bg_elevated, 5.0)),
        tooltip::Position::Bottom,
    )
    .gap(4)
    .into()
}
