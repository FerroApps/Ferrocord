//! Ferrocord's own title bar and the invisible edges that resize the
//! window (`app::chrome`). Both are empty slots while the system's title bar
//! is in use, so the widget tree keeps its shape.

use iced::widget::{Space, button, column, container, mouse_area, row, stack, text, tooltip};
use iced::window::Direction;
use iced::{Alignment, Background, Border, Color, Length, Padding, mouse};

use super::chat::{channel_title, lead_icon};
use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER_SEMIBOLD, Palette};
use super::{El, avatar, ui};
use crate::app::chrome::{ChromeUi, RESIZE_EDGE};
use crate::app::panels::Popover;
use crate::app::{App, Ui, View};
use crate::i18n::tr;
use crate::net::model::{Channel, ChannelKind};

/// Width of the arrows and of the inbox / help / window buttons.
const NAV_W: f32 = 32.0;
const BUTTON_W: f32 = 36.0;
/// Room kept free on each side of the title for the buttons.
const SIDE_ROOM: f32 = 230.0;
const TITLE_SIZE: f32 = 12.0;

/// The bar, or an empty slot.
pub fn bar(app: &App) -> El<'_> {
    if !app.custom_titlebar() {
        return super::empty();
    }
    let p = app.theme.palette;
    let main = app.screen() == crate::app::Screen::Main;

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
                    false,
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
                    false,
                ),
                tr("Go Forward"),
            ),
        ]
        .padding(Padding::ZERO.left(4))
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
            false,
        ),
        control(
            p,
            maximize_icon,
            12.0,
            p.text_secondary,
            BUTTON_W,
            Some(ui(Ui::Chrome(ChromeUi::ToggleMaximize))),
            false,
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
            true,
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
                    false,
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
                    false,
                ),
                tr("Help"),
            ))
            .push(Space::new().width(18));
    }
    let right = right.push(window_buttons);

    let controls = row![left, Space::new().width(Length::Fill), right]
        .height(Length::Fill)
        .align_y(Alignment::Center);
    let centered = container(title(app))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([0.0, SIDE_ROOM]))
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .clip(true);
    // Free parts of the bar drag the window; two quick presses maximize it.
    let area = mouse_area(stack![centered, controls]).on_press(ui(Ui::Chrome(ChromeUi::Press)));
    container(area)
        .width(Length::Fill)
        .height(app.theme.metrics.titlebar_height)
        .style(theme::bg(p.bg_app))
        .into()
}

/// A colour for a button that does nothing now.
fn dim(p: Palette) -> Color {
    Color {
        a: 0.35,
        ..p.text_muted
    }
}

/// A flat button of the bar: `danger` lights it red when hovered (close).
fn control<'a>(
    p: Palette,
    i: Icon,
    size: f32,
    color: Color,
    width: f32,
    on_press: Option<crate::app::Message>,
    danger: bool,
) -> El<'a> {
    button(container(icon(i, size, color)).center(Length::Fill))
        .width(width)
        .height(Length::Fill)
        .padding(0)
        .on_press_maybe(on_press)
        .style(move |_, status| {
            let lit = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: lit.then_some(Background::Color(if danger {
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

/// The centred title: the open channel's icon (# or @, or the person's
/// avatar in a DM) and its name, the server's name, or just Ferrocord.
fn name<'a>(p: Palette, s: String) -> El<'a> {
    emoji_text(s, TITLE_SIZE, p.text_normal, INTER_SEMIBOLD, false)
}

fn channel_view<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    let p = app.theme.palette;
    let lead: El<'a> = match (
        c.kind,
        c.recipients.first().and_then(|u| app.chat.users.get(u)),
    ) {
        (ChannelKind::Dm, Some(u)) => avatar(app, u, 16.0),
        _ => icon(lead_icon(c.kind), 14.0, p.channel_icon),
    };
    row![lead, name(p, channel_title(app, c))]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
}

fn title(app: &App) -> El<'_> {
    let p = app.theme.palette;
    if app.screen() != crate::app::Screen::Main {
        return name(p, "Ferrocord".into());
    }
    let open = app.open_channel().and_then(|c| app.chat.channels.get(&c));
    match (app.view, open) {
        (_, Some(c)) => channel_view(app, c),
        (View::Home(None), None) => row![
            icon(Icon::Users, 14.0, p.channel_icon),
            name(p, tr("Friends").to_owned())
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into(),
        (View::Guild { guild, .. }, None) => name(
            p,
            app.chat
                .guild(guild)
                .map(|g| g.name.clone())
                .unwrap_or_default(),
        ),
        (View::Home(Some(_)), None) => name(p, "Ferrocord".into()),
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
    if !app.custom_titlebar() || app.maximized {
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
