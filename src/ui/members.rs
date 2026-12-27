//! Right-hand member list: role groups, presence dots.

use crate::i18n::{tr, trf};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Color, Length, Padding};

use super::icons::{Icon, icon};
use super::theme::{self, INTER_MEDIUM, INTER_SEMIBOLD};
use super::{El, avatar_with_presence, cosmetics};
use crate::app::anim::{Hover, Zone};
use crate::app::cosmetics::Phase;
use crate::app::members::{MemberListState, RowMetrics};
use crate::app::scroll_notify;
use crate::app::{App, Message, Ui};
use crate::net::model::*;

/// Fixed row heights: the window of rows to draw (and to subscribe to)
/// comes from the scroll offset, so a 100 000-row list costs as much as a
/// short one.
pub const ROWS: RowMetrics = RowMetrics {
    top_pad: 16.0,
    member: 44.0,
    header: 40.0,
};
/// Rows drawn above and below the visible ones.
pub const OVERSCAN: usize = 8;
const BOTTOM_PAD: f32 = 8.0;

/// Id of the member list scrollable.
pub fn scroll_id() -> iced::widget::Id {
    iced::widget::Id::new("member-list")
}

pub fn view(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let Some(list) = &app.chat.member_list else {
        return Space::new().width(0).into();
    };
    let guild = app.chat.guild(list.guild);
    let headers = list.header_rows();
    let window = app.member_window();
    let mut col = column![Space::new().height(ROWS.offset(&headers, window.start))]
        .padding(Padding::from([0, 8]));
    for i in window.clone() {
        let is_header = headers.binary_search(&i).is_ok();
        let height = if is_header { ROWS.header } else { ROWS.member };
        let row: El<'_> = match list.get(i) {
            Some(MemberItem::Group { id, count }) if !id.is_empty() => container(
                text(format!(
                    "{} \u{2014} {}",
                    MemberListState::group_label(id, guild),
                    list.group_count(i, id, *count)
                ))
                .size(12)
                .font(INTER_SEMIBOLD)
                .color(p.text_muted)
                .wrapping(text::Wrapping::None),
            )
            .padding(Padding::from([0, 8]).bottom(4))
            .height(Length::Fill)
            .align_y(if i == 0 {
                iced::alignment::Vertical::Top
            } else {
                iced::alignment::Vertical::Bottom
            })
            .into(),
            Some(MemberItem::Member(m)) => member_row(app, m, guild),
            // Not loaded yet (or an item we could not read): a skeleton of
            // the same height, like the official client.
            _ => placeholder(app, i, is_header),
        };
        col = col.push(container(row).width(Length::Fill).height(height).clip(true));
    }
    let below = ROWS.total(&headers, list.len()) - ROWS.offset(&headers, window.end);
    col = col.push(Space::new().height(below.max(0.0) + BOTTOM_PAD));
    if list.is_empty() && !list.is_synced() {
        col = col.push(
            container(
                text(tr("Loading members\u{2026}"))
                    .size(14)
                    .color(p.text_muted),
            )
            .padding(16)
            .center_x(Length::Fill),
        );
    }
    // Scrolling reaches `update` only when the rows to draw or to
    // subscribe to change.
    let (len, before) = (list.len(), app.members_viewport);
    container(super::smooth_scroll::smooth(
        scrollable(col)
            .id(scroll_id())
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .on_scroll_maybe(move |vp| {
                let after = (vp.absolute_offset().y, vp.bounds().height);
                scroll_notify::members_changed(ROWS, &headers, len, before, after, OVERSCAN)
                    .then_some(Message::Ui(Ui::MembersScrolled(vp)))
            })
            .style(theme::thin_scrollbar(p, false))
            .height(Length::Fill),
    ))
    .width(app.members_width())
    .height(Length::Fill)
    .style(theme::bg(p.bg_sidebar))
    .into()
}

/// Grey avatar and name bar for a row that is not loaded.
fn placeholder<'a>(app: &App, index: usize, header: bool) -> El<'a> {
    let p = app.theme.palette;
    let bar = |w: f32, h: f32| {
        container(Space::new().width(w).height(h)).style(theme::rounded_bg(p.bg_hover, h / 2.0))
    };
    // Varying name widths, stable per row.
    let w = 60.0 + ((index * 37) % 70) as f32;
    if header {
        return container(bar(w, 10.0))
            .padding(Padding::from([0, 8]).bottom(6))
            .height(Length::Fill)
            .align_y(iced::alignment::Vertical::Bottom)
            .into();
    }
    container(
        row![bar(32.0, 32.0), bar(w, 12.0)]
            .spacing(12)
            .align_y(Alignment::Center),
    )
    .padding(Padding::from([6, 8]))
    .into()
}

/// Colour of the highest role with a colour.
fn role_color(guild: Option<&Guild>, roles: &[RoleId]) -> Option<u32> {
    guild?
        .roles
        .iter()
        .filter(|r| r.color != 0 && roles.contains(&r.id))
        .max_by_key(|r| r.position)
        .map(|r| r.color)
}

fn member_row<'a>(app: &'a App, m: &'a MemberEntry, guild: Option<&Guild>) -> El<'a> {
    let p = app.theme.palette;
    let offline = m.presence == Presence::Offline;
    let base = role_color(guild, &m.roles)
        .filter(|_| app.settings.local.role_colors)
        .map(theme::from_int)
        .unwrap_or(p.text_secondary);
    let color = if offline {
        Color { a: 0.4, ..base }
    } else {
        base
    };
    person_row(
        app,
        &m.user,
        m.display_name(),
        color,
        m.presence,
        guild.map(|g| g.id),
        guild.is_some_and(|g| g.owner_id == Some(m.user.id)),
    )
}

/// One list row, clickable and animating while hovered.
fn person_row<'a>(
    app: &'a App,
    user: &User,
    name: &str,
    color: Color,
    presence: Presence,
    guild: Option<GuildId>,
    owner: bool,
) -> El<'a> {
    let h = Hover::row(user.id, Zone::Members);
    let content = row_face(app, user, name, color, presence, app.list_phase(h), owner);
    let hovered = app.row_hovered(h);
    let p = app.theme.palette;
    let area = iced::widget::mouse_area(cosmetics::clickable(content, user, guild))
        .on_enter(Message::Ui(Ui::HoverEnter(h)))
        .on_exit(Message::Ui(Ui::HoverLeave(h)));
    // The row lights up under the pointer, like the official list.
    container(area)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: hovered.then_some(iced::Background::Color(p.bg_hover)),
            border: iced::Border {
                radius: theme::Metrics::DEFAULT.radius.into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .into()
}

/// Avatar with presence, name, (for bots) a BOT tag and the nameplate: how
/// a row looks. The profile preview draws it too.
pub(super) fn row_face<'a>(
    app: &'a App,
    user: &User,
    name: &str,
    color: Color,
    presence: Presence,
    phase: Phase,
    owner: bool,
) -> El<'a> {
    let p = app.theme.palette;
    let mut name_row = row![cosmetics::name(
        app,
        user,
        name,
        theme::text_px(16.0),
        INTER_MEDIUM,
        color
    )]
    .spacing(6)
    .align_y(Alignment::Center);
    // The server owner's crown, next to the name.
    if owner {
        name_row = name_row.push(icon(Icon::Crown, 14.0, theme::OWNER_CROWN));
    }
    if let Some(tag) = cosmetics::tag_chip(app, user) {
        name_row = name_row.push(tag);
    }
    if user.bot {
        name_row = name_row.push(bot_tag(app));
    }
    let content: El<'a> = container(
        row![
            avatar_with_presence(app, user, 32.0, presence, p.bg_sidebar, phase),
            name_row,
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([6, 8]))
    .width(Length::Fill)
    .into();
    cosmetics::with_nameplate(app, user, content)
}

fn bot_tag<'a>(app: &App) -> El<'a> {
    let p = app.theme.palette;
    container(
        text(tr("BOT"))
            .size(10)
            .font(INTER_SEMIBOLD)
            .color(p.accent_text),
    )
    .padding(Padding::from([1, 4]))
    .style(theme::rounded_bg(p.accent, 3.0))
    .into()
}

/// A 1:1 DM shows the other person's profile (fixed width) instead of a list.
pub fn is_profile_panel(c: &Channel, people: usize) -> bool {
    matches!(c.kind, ChannelKind::Dm) && people == 1
}

/// Right-hand panel of an open DM: the other person's profile in a 1:1 DM,
/// the participant list in a group DM.
pub fn dm_view<'a>(app: &'a App, c: &Channel) -> El<'a> {
    let p = app.theme.palette;
    let people = app.chat.dm_participants(c);
    let body: El<'a> = match (c.kind, people.as_slice()) {
        (ChannelKind::Dm, [other]) => profile(app, other),
        _ => {
            let mut col = column![
                container(
                    text(trf(
                        tr("Members \u{2014} {count}"),
                        &[("count", &people.len())],
                    ))
                    .size(12)
                    .font(INTER_SEMIBOLD)
                    .color(p.text_muted)
                    .wrapping(text::Wrapping::None),
                )
                .padding(Padding::from([0, 8]).top(4).bottom(4))
            ]
            .padding(Padding::from([8, 8]).top(16));
            for u in &people {
                let presence = app.chat.presence_of(u.id);
                let color = if presence == Presence::Offline {
                    Color {
                        a: 0.4,
                        ..p.text_secondary
                    }
                } else {
                    p.text_secondary
                };
                col = col.push(person_row(
                    app,
                    u,
                    u.display_name(),
                    color,
                    presence,
                    None,
                    false,
                ));
            }
            super::smooth_scroll::smooth(
                scrollable(col)
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new().width(4).scroller_width(4),
                    ))
                    .style(theme::thin_scrollbar(p, false))
                    .height(Length::Fill),
            )
            .into()
        }
    };
    let width = if matches!(c.kind, ChannelKind::Dm) && people.len() == 1 {
        super::profile::PANEL_W
    } else {
        app.members_width()
    };
    container(body)
        .width(width)
        .height(Length::Fill)
        .style(theme::bg(p.bg_sidebar))
        .into()
}

/// Profile card of the other person in a 1:1 DM.
fn profile<'a>(app: &'a App, u: &User) -> El<'a> {
    super::profile::panel(app, u)
}
