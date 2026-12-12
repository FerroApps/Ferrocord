//! Second column: guild channel list (categories, unread/mention state) or
//! the DM list, plus the user panel at the bottom.

use crate::i18n::tr;
use iced::widget::{Space, button, column, container, row, scrollable, stack, text, tooltip};
use iced::{Alignment, Length, Padding};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_MEDIUM, INTER_SEMIBOLD};
use super::{El, avatar_with_presence, avatar_with_status, initials_circle, mention_badge, ui};
use crate::app::anim::{Hover, Zone};
use crate::app::context::{CtxMenu, CtxTarget};
use crate::app::dms::{DmDialogKind, DmUi};
use crate::app::friends::{FriendsUi, HomePage};
use crate::app::guild_admin::AdminUi;
use crate::app::{App, Message, Ui, View};
use crate::net::model::*;

pub fn view(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let (header, list): (El<'_>, El<'_>) = match app.view {
        View::Guild { guild, channel } => (
            guild_header(app, guild),
            guild_channels(app, guild, channel),
        ),
        View::Home(open) => (dm_header(app), dm_list(app, open)),
    };
    container(column![
        container(header)
            .height(t.metrics.header_height)
            .width(Length::Fill)
            .style(theme::sidebar_header(p)),
        super::smooth_scroll::smooth(
            scrollable(list)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .style(theme::thin_scrollbar(p, false))
                .height(Length::Fill)
        ),
        super::voice::connected_panel(app).unwrap_or_else(super::empty),
        // The user card floats over this strip (see `user_card`).
        Space::new().height(card_reserve(&app.theme.metrics)),
    ])
    .width(app.sidebar_width())
    .height(Length::Fill)
    .style(theme::bg(p.bg_sidebar))
    .into()
}

fn guild_header(app: &App, g: GuildId) -> El<'_> {
    let p = app.theme.palette;
    let name = app
        .chat
        .guild(g)
        .map(|g| g.name.clone())
        .unwrap_or_default();
    // The chevron turns into an X while the dropdown is open.
    let open = matches!(
        app.ctx_menu,
        Some(CtxMenu {
            target: CtxTarget::Guild(x),
            ..
        }) if x == g
    );
    // Name and chevron together on the left, like the official header.
    let title = button(
        row![
            emoji_text(
                name,
                theme::text_px(16.0),
                p.header_text,
                INTER_SEMIBOLD,
                false
            ),
            icon(
                if open { Icon::X } else { Icon::ChevronDown },
                16.0,
                p.text_normal
            ),
        ]
        .spacing(4)
        .height(Length::Fill)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([0, 16]))
    .width(Length::Fill)
    .height(Length::Fill)
    .on_press(ui(Ui::Admin(AdminUi::ToggleMenu(g))))
    .style(theme::list_row(p, open));
    let mut r = row![title].align_y(Alignment::Center);
    if app.can_invite(g) {
        r = r.push(
            container(row_tip(
                app,
                button(icon(Icon::UserPlus, 20.0, p.text_secondary))
                    .padding(4)
                    .on_press(ui(Ui::Admin(AdminUi::OpenInvite(g))))
                    .style(theme::icon_button(p))
                    .into(),
                tr("Invite People"),
                tooltip::Position::Bottom,
            ))
            .padding(Padding::ZERO.right(12)),
        );
    }
    r.height(Length::Fill).into()
}

/// A small tooltip over a sidebar button.
fn row_tip<'a>(
    app: &App,
    content: El<'a>,
    label: &'static str,
    position: tooltip::Position,
) -> El<'a> {
    let p = app.theme.palette;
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
        position,
    )
    .gap(6)
    .into()
}

fn channel_icon(kind: ChannelKind) -> Icon {
    match kind {
        ChannelKind::Voice | ChannelKind::Stage => Icon::Volume2,
        ChannelKind::Announcement => Icon::Megaphone,
        ChannelKind::Forum => Icon::MessageSquareText,
        _ => Icon::Hash,
    }
}

/// Unread pill on the left edge of the sidebar.
fn edge_pill<'a>(app: &App, show: bool) -> El<'a> {
    let p = app.theme.palette;
    container(if show {
        container(text(""))
            .width(4)
            .height(8)
            .style(move |_| container::Style {
                background: Some(iced::Background::Color(p.rail_pill)),
                border: iced::Border {
                    radius: iced::border::Radius::default().right(4.0),
                    ..Default::default()
                },
                ..Default::default()
            })
            .into()
    } else {
        El::from(Space::new().width(4))
    })
    .width(8)
    .height(32)
    .align_y(Alignment::Center)
    .into()
}

fn is_voice(k: ChannelKind) -> bool {
    matches!(k, ChannelKind::Voice | ChannelKind::Stage)
}

fn channel_row<'a>(app: &'a App, c: &'a Channel, selected: bool) -> El<'a> {
    let p = app.theme.palette;
    let joined = is_voice(c.kind) && app.voice.connected_channel() == Some(c.id);
    let unread =
        app.chat.is_unread(c.id) && !app.chat.is_channel_muted(c.id) && c.kind.is_textual();
    let mentions = app.chat.mention_count(c.id);
    let bright = selected || unread || mentions > 0;
    let color = if bright {
        p.header_text
    } else {
        p.channel_icon
    };
    let font = if unread && !selected {
        INTER_SEMIBOLD
    } else {
        INTER_MEDIUM
    };
    // The invite / settings icons take the right end of the row: shorten the name.
    let tools_shown = selected || joined || app.hover_channel == Some(c.id);
    let name = c.name.clone().unwrap_or_default();
    let name = if tools_shown {
        super::ellipsize(&name, 120.0, theme::text_px(16.0), false)
    } else {
        name
    };
    let mut r = row![
        icon(
            channel_icon(c.kind),
            20.0,
            if selected {
                p.text_secondary
            } else {
                p.channel_icon
            }
        ),
        container(emoji_text(name, theme::text_px(16.0), color, font, false)).width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if mentions > 0 {
        r = r.push(mention_badge(&p, mentions, p.bg_sidebar));
    }
    if c.kind == ChannelKind::Voice && c.voice.user_limit > 0 {
        let inside = app.voice.channel_members(c.id).len();
        r = r.push(
            iced::widget::text(format!("{inside}/{}", c.voice.user_limit))
                .size(12)
                .color(p.text_muted),
        );
    }
    let btn = button(r)
        .padding(Padding::from([6, 8]))
        .width(Length::Fill)
        .on_press(ui(if is_voice(c.kind) {
            Ui::Voice(crate::app::voice::VoiceUi::Join(c.id))
        } else {
            Ui::SelectChannel(c.id)
        }))
        .style(theme::list_row_forced(
            p,
            selected || joined,
            app.hover_channel == Some(c.id),
        ));
    let tools = if tools_shown {
        row_tools(app, c)
    } else {
        super::empty()
    };
    row![
        edge_pill(app, unread && !selected),
        iced::widget::mouse_area(stack![btn, tools])
            .on_right_press(ui(Ui::ContextOpen(
                crate::app::context::CtxTarget::Channel(c.id)
            )))
            .on_enter(ui(Ui::HoverChannel(c.id, true)))
            .on_exit(ui(Ui::HoverChannel(c.id, false))),
    ]
    .padding(Padding::ZERO.right(8))
    .align_y(Alignment::Center)
    .into()
}

/// Invite and settings icons at the right end of the selected or hovered
/// channel row; they open the existing invite and channel dialogs. Settings
/// only with Manage Channels in that channel.
fn row_tools<'a>(app: &'a App, c: &Channel) -> El<'a> {
    let p = app.theme.palette;
    let Some(g) = c.guild_id else {
        return super::empty();
    };
    let mut r = row![].spacing(2).align_y(Alignment::Center);
    let mut any = false;
    if app.chat.invite_channel(g, Some(c.id)) == Some(c.id) {
        r = r.push(row_tip(
            app,
            button(icon(Icon::UserPlus, 16.0, p.text_secondary))
                .padding(3)
                .on_press(ui(Ui::Admin(AdminUi::OpenInviteTo(g, c.id))))
                .style(theme::icon_button(p))
                .into(),
            tr("Create Invite"),
            tooltip::Position::Bottom,
        ));
        any = true;
    }
    if app.chat.channel_permissions(c.id) & crate::app::permissions::MANAGE_CHANNELS != 0 {
        r = r.push(row_tip(
            app,
            button(icon(Icon::Settings, 16.0, p.text_secondary))
                .padding(3)
                .on_press(ui(Ui::Channel(
                    crate::app::channel_admin::ChannelUi::OpenEdit(c.id),
                )))
                .style(theme::icon_button(p))
                .into(),
            tr("Edit Channel"),
            tooltip::Position::Bottom,
        ));
        any = true;
    }
    if !any {
        return super::empty();
    }
    container(r)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::ZERO.right(4))
        .align_x(iced::alignment::Horizontal::Right)
        .align_y(Alignment::Center)
        .into()
}

/// A thread listed under its channel: indented, with a tree elbow.
fn thread_row<'a>(app: &'a App, t: &'a Channel, selected: bool) -> El<'a> {
    let p = app.theme.palette;
    let unread = app.chat.is_unread(t.id) && !app.chat.is_channel_muted(t.id);
    let mentions = app.chat.mention_count(t.id);
    let bright = selected || unread || mentions > 0;
    let color = if bright {
        p.header_text
    } else {
        p.channel_icon
    };
    let font = if unread && !selected {
        INTER_SEMIBOLD
    } else {
        INTER_MEDIUM
    };
    let locked = t.thread.is_some_and(|i| i.locked);
    let mut r = row![
        super::icons::icon_sized(Icon::TreeElbow, 16.0, 14.0, p.channel_icon),
        container(emoji_text(
            t.name.clone().unwrap_or_default(),
            theme::text_px(15.0),
            color,
            font,
            false
        ))
        .width(Length::Fill),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if locked {
        r = r.push(icon(Icon::Lock, 12.0, p.text_muted));
    }
    if mentions > 0 {
        r = r.push(mention_badge(&p, mentions, p.bg_sidebar));
    }
    let btn = button(r)
        .padding(Padding::from([4, 8]).left(20))
        .width(Length::Fill)
        .on_press(ui(Ui::SelectChannel(t.id)))
        .style(theme::list_row(p, selected));
    row![edge_pill(app, unread && !selected), btn]
        .padding(Padding::ZERO.right(8).left(12))
        .align_y(Alignment::Center)
        .into()
}

/// Active threads of `c`, as rows to push under it.
fn push_threads<'a>(
    app: &'a App,
    mut col: iced::widget::Column<'a, Message>,
    c: &Channel,
    open: Option<ChannelId>,
) -> iced::widget::Column<'a, Message> {
    for t in app.chat.sidebar_threads(c.id, open) {
        col = col.push(thread_row(app, t, open == Some(t.id)));
    }
    col
}

/// "Hide Muted Channels": a muted channel is skipped unless it is the open
/// one or has an @mention.
fn hidden_muted(app: &App, g: GuildId, c: &Channel, selected: bool) -> bool {
    app.hide_muted.contains(&g)
        && !selected
        && app.chat.is_channel_muted(c.id)
        && app.chat.mention_count(c.id) == 0
}

/// "Events" above the channel list with a rule under it. Ferrocord has no
/// server events page of its own, so it opens the server's events on Discord's
/// website. (The official client also offers Server Boosts here: not offered.)
fn events_entry(app: &App, g: GuildId) -> El<'_> {
    let p = app.theme.palette;
    let entry = button(
        row![
            icon(Icon::CalendarDays, 20.0, p.channel_icon),
            text(tr("Events"))
                .size(theme::text_px(16.0))
                .font(INTER_MEDIUM)
                .color(p.channel_icon)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([6, 8]))
    .width(Length::Fill)
    .on_press(ui(Ui::OpenUrl(format!(
        "https://discord.com/events/{}",
        g.0
    ))))
    .style(theme::list_row(p, false));
    column![
        container(entry).padding(Padding::from([0, 8])),
        container(
            container(Space::new().height(1))
                .width(Length::Fill)
                .style(theme::bg(p.border))
        )
        .padding(Padding::from([0, 8])),
    ]
    .spacing(8)
    .padding(Padding::ZERO.bottom(2))
    .into()
}

fn guild_channels(app: &App, g: GuildId, open: Option<ChannelId>) -> El<'_> {
    let p = app.theme.palette;
    let mut col = column![events_entry(app, g)]
        .spacing(2)
        .padding(Padding::ZERO.top(8).bottom(8));
    for (cat, kids) in app.chat.channel_tree(g) {
        if let Some(cat) = cat {
            let collapsed = app.collapsed.contains(&cat.id);
            let header = button(
                row![
                    text(cat.name.clone().unwrap_or_default())
                        .size(12)
                        .font(INTER_MEDIUM)
                        .color(p.text_muted),
                    icon(
                        if collapsed {
                            Icon::ChevronRight
                        } else {
                            Icon::ChevronDown
                        },
                        12.0,
                        p.text_muted
                    ),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([0, 0]).top(16).bottom(4).left(10))
            .width(Length::Fill)
            .on_press(ui(Ui::ToggleCategory(cat.id)))
            .style(theme::link_button(p));
            let header = iced::widget::mouse_area(header).on_right_press(ui(Ui::ContextOpen(
                crate::app::context::CtxTarget::Channel(cat.id),
            )));
            // "+" (Create Channel in this category) for channel managers.
            let header: El<'_> = if app.can_manage_channels(g) {
                row![
                    header,
                    container(
                        button(icon(Icon::Plus, 14.0, p.text_muted))
                            .padding(2)
                            .on_press(ui(Ui::Channel(
                                crate::app::channel_admin::ChannelUi::OpenCreate {
                                    guild: g,
                                    parent: Some(cat.id),
                                    category: false,
                                }
                            )))
                            .style(theme::icon_button(p))
                    )
                    .padding(Padding::ZERO.top(14).right(8)),
                ]
                .align_y(Alignment::Center)
                .into()
            } else {
                header.into()
            };
            col = col.push(header);
            for c in kids {
                let selected = open == Some(c.id);
                if hidden_muted(app, g, c, selected) {
                    continue;
                }
                // Collapsed categories still show unread and selected channels.
                if collapsed && !selected && !app.chat.is_unread(c.id) {
                    continue;
                }
                col = col.push(channel_row(app, c, selected));
                if let Some(s) = super::voice::channel_status(app, c.id) {
                    col = col.push(s);
                }
                if let Some(m) = super::voice::channel_members(app, c.id) {
                    col = col.push(m);
                }
                col = push_threads(app, col, c, open);
            }
        } else {
            for c in kids {
                if hidden_muted(app, g, c, open == Some(c.id)) {
                    continue;
                }
                col = col.push(channel_row(app, c, open == Some(c.id)));
                if let Some(s) = super::voice::channel_status(app, c.id) {
                    col = col.push(s);
                }
                if let Some(m) = super::voice::channel_members(app, c.id) {
                    col = col.push(m);
                }
                col = push_threads(app, col, c, open);
            }
        }
    }
    col.into()
}

fn dm_header(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let flat = p.flat();
    container(
        button(
            container(
                text(tr("Find or start a conversation"))
                    .size(theme::text_px(13.0))
                    .font(INTER_MEDIUM)
                    .color(p.text_muted)
                    .wrapping(text::Wrapping::None),
            )
            .center(Length::Fill)
            .clip(true),
        )
        .width(Length::Fill)
        .height(28)
        .padding(Padding::from([0, 4]))
        .on_press(Message::Ui(Ui::Friends(FriendsUi::OpenSwitcher)))
        .style(move |_, _| button::Style {
            background: Some(iced::Background::Color(if flat {
                p.composer_bg
            } else {
                p.bg_app
            })),
            border: iced::Border {
                radius: 6.0.into(),
                width: if flat { 1.0 } else { 0.0 },
                color: p.border,
            },
            ..Default::default()
        }),
    )
    .padding(Padding::from([0, 8]))
    .height(Length::Fill)
    .align_y(Alignment::Center)
    .into()
}

/// "Friends" / "Message Requests" entry at the top of the DM list.
fn home_entry<'a>(
    app: &'a App,
    i: Icon,
    label: &'static str,
    selected: bool,
    badge: usize,
    msg: FriendsUi,
) -> El<'a> {
    let p = app.theme.palette;
    let color = if selected {
        p.header_text
    } else {
        p.text_secondary
    };
    // Sidebar less gaps, padding, icon and the badge when there is one; a
    // long label ("Message Requests" + badge) shrinks a little before it is
    // cut.
    let room = app.sidebar_width() - 52.0 - if badge > 0 { 28.0 } else { 0.0 };
    let size = super::fit_text_size(label, room, theme::text_px(16.0), 13.0);
    let mut r = row![
        icon(i, 22.0, color),
        text(super::ellipsize(label, room, size, false))
            .size(size)
            .font(INTER_MEDIUM)
            .color(color)
            .wrapping(text::Wrapping::None)
            .width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if badge > 0 {
        r = r.push(mention_badge(&p, badge as u32, p.bg_sidebar));
    }
    container(
        button(r)
            .padding(Padding::from([10, 8]))
            .width(Length::Fill)
            .on_press(Message::Ui(Ui::Friends(msg)))
            .style(theme::list_row(p, selected)),
    )
    .padding(Padding::from([0, 8]))
    .into()
}

fn dm_list(app: &App, open: Option<ChannelId>) -> El<'_> {
    let p = app.theme.palette;
    let page = if open.is_none() {
        app.home_page()
    } else {
        None
    };
    // "Message Requests" only while there is one (or its page is open).
    let pending_requests = app.chat.message_requests(false).len();
    let requests_entry: El<'_> = if pending_requests > 0 || page == Some(HomePage::Requests) {
        home_entry(
            app,
            Icon::Mail,
            tr("Message Requests"),
            page == Some(HomePage::Requests),
            pending_requests,
            FriendsUi::OpenRequests,
        )
    } else {
        super::empty()
    };
    let mut col = column![
        home_entry(
            app,
            Icon::Users,
            tr("Friends"),
            page == Some(HomePage::Friends),
            crate::app::friends::incoming_count(&app.chat),
            FriendsUi::OpenFriends,
        ),
        requests_entry,
        row![
            text(tr("Direct Messages"))
                .size(12)
                .font(INTER_MEDIUM)
                .color(p.text_muted)
                .width(Length::Fill),
            tooltip(
                button(icon(Icon::Plus, 16.0, p.text_muted))
                    .padding(2)
                    .on_press(ui(Ui::Dms(DmUi::Ask(DmDialogKind::NewGroup))))
                    .style(theme::icon_button(p)),
                container(
                    text(tr("Create Group DM"))
                        .size(13)
                        .font(INTER_SEMIBOLD)
                        .color(p.header_text)
                )
                .padding(Padding::from([6, 10]))
                .style(theme::rounded_bg(p.bg_elevated, 5.0)),
                tooltip::Position::Top,
            ),
        ]
        .padding(Padding::from([0, 18]).top(18).bottom(4).left(18))
        .align_y(Alignment::Center),
    ]
    .spacing(2)
    .padding(Padding::ZERO.top(8));
    for c in crate::app::dms::ordered(&app.chat, &app.dms.pinned) {
        col = col.push(dm_row(app, c, open == Some(c.id)));
    }
    col.into()
}

fn dm_row<'a>(app: &'a App, c: &'a Channel, selected: bool) -> El<'a> {
    let p = app.theme.palette;
    let label = c.label(|u| app.chat.user_name(u));
    let unread = app.chat.mention_count(c.id) > 0;
    let mentions = app.chat.mention_count(c.id);
    let pic: El<'a> = match (
        c.kind,
        c.recipients.first().and_then(|u| app.chat.users.get(u)),
    ) {
        (ChannelKind::Dm, Some(u)) => avatar_with_presence(
            app,
            u,
            32.0,
            app.chat.presence_of(u.id),
            p.bg_sidebar,
            app.list_phase(Hover::row(u.id, Zone::DmList)),
        ),
        _ => initials_circle(&p, &label, theme::default_avatar_color(c.id.0), 32.0),
    };
    let mut names = column![
        text(label)
            .size(theme::text_px(16.0))
            .font(if unread { INTER_SEMIBOLD } else { INTER_MEDIUM })
            .color(if selected || unread {
                p.header_text
            } else {
                p.channel_icon
            })
            .wrapping(text::Wrapping::None)
    ];
    if c.kind == ChannelKind::GroupDm {
        names = names.push(
            text(format!("{} Members", c.recipients.len() + 1))
                .size(12)
                .font(INTER)
                .color(p.text_muted),
        );
    }
    let mut r = row![pic, names.width(Length::Fill)]
        .spacing(12)
        .align_y(Alignment::Center);
    if app.dms.pinned.contains(&c.id) {
        r = r.push(icon(Icon::Pin, 14.0, p.text_muted));
    }
    if mentions > 0 {
        r = r.push(mention_badge(&p, mentions, p.bg_sidebar));
    }
    let hover = match (c.kind, c.recipients.first()) {
        (ChannelKind::Dm, Some(u)) => Some(Hover::row(*u, Zone::DmList)),
        _ => None,
    };
    let hovered = hover.is_some_and(|h| app.row_hovered(h));
    let btn: El<'a> = button(r)
        .padding(Padding::from([6, 8]))
        .width(Length::Fill)
        .on_press(ui(Ui::SelectChannel(c.id)))
        .style(theme::list_row_forced(p, selected, hovered))
        .into();
    let user = match (c.kind, c.recipients.first()) {
        (ChannelKind::Dm, Some(u)) => app.chat.users.get(u),
        _ => None,
    };
    let btn = match user {
        Some(u) => super::cosmetics::with_nameplate(app, u, btn),
        None => btn,
    };
    let mut area = iced::widget::mouse_area(btn).on_right_press(ui(Ui::ContextOpen(
        crate::app::context::CtxTarget::Channel(c.id),
    )));
    if let Some(h) = hover {
        area = area
            .on_enter(Message::Ui(Ui::HoverEnter(h)))
            .on_exit(Message::Ui(Ui::HoverLeave(h)));
    }
    container(area).padding(Padding::from([0, 8])).into()
}

/// Width of every user-panel icon button.
const PANEL_BTN: f32 = 28.0;
/// The small arrow next to the mic and headphones.
const PANEL_ARROW: f32 = 16.0;
const PANEL_GAP: f32 = 2.0;
const PANEL_PAD: f32 = 8.0;

/// Height the sidebar and the rail keep free at their foot for the floating
/// user card (its height plus the gap below and above it).
pub fn card_reserve(m: &theme::Metrics) -> f32 {
    m.user_panel_height + 2.0 * m.user_card_margin
}

/// Width of the floating user card: the rail plus the sidebar, less the gaps.
pub fn card_width(m: &theme::Metrics, sidebar_width: f32) -> f32 {
    m.rail_width + sidebar_width - 2.0 * m.user_card_margin
}

/// Width available to the name / status text next to the avatar.
pub fn panel_text_width(card_width: f32) -> f32 {
    const AVATAR: f32 = 32.0;
    const IDENTITY_PAD: f32 = 4.0;
    const IDENTITY_GAP: f32 = 8.0;
    // Mic + arrow, headphones + arrow, settings, and the gaps between them.
    let buttons = 3.0 * PANEL_BTN + 2.0 * PANEL_ARROW + 4.0 * PANEL_GAP;
    (card_width - 2.0 * PANEL_PAD - buttons - 2.0 * IDENTITY_PAD - AVATAR - IDENTITY_GAP).max(0.0)
}

/// The user card: a rounded, bordered tile floating at the foot of the rail
/// and the sidebar, like the official client. Identity on the left (name and
/// status truncated with an ellipsis inside a fixed-width area, so they can
/// never run under the buttons), then fixed-size icon buttons. Mic and
/// deafen toggle self mute / deafen (remembered when not in voice, like the
/// official client); active states are drawn red. The arrows next to them
/// open Voice & Video settings, where the devices are chosen.
pub fn user_card<'a>(app: &'a App) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let me = app.chat.me.clone().unwrap_or(User {
        id: Snowflake(0),
        username: String::new(),
        global_name: None,
        avatar: None,
        bot: false,
        ..Default::default()
    });
    let small = |i: Icon, on: Option<Ui>| {
        let enabled = on.is_some();
        let b = button(
            container(icon(
                i,
                18.0,
                if enabled {
                    p.text_secondary
                } else {
                    p.text_muted
                },
            ))
            .center(PANEL_BTN),
        )
        .width(PANEL_BTN)
        .height(PANEL_BTN)
        .padding(0)
        .style(theme::icon_button(p));
        match on {
            Some(u) => b.on_press(ui(u)),
            None => b,
        }
    };
    let tipped = |b: El<'a>, tip: &'static str| row_tip(app, b, tip, tooltip::Position::Top);
    let toggle =
        |(i, tip, msg, active, arrow): (Icon, &'static str, Ui, bool, &'static str)| -> El<'a> {
            let b = button(
                container(icon(
                    i,
                    18.0,
                    if active { p.danger } else { p.text_secondary },
                ))
                .center(PANEL_BTN),
            )
            .width(PANEL_BTN)
            .height(PANEL_BTN)
            .padding(0)
            .style(theme::icon_button(p))
            .on_press(ui(msg));
            let arrow_btn =
                button(container(icon(Icon::ChevronDown, 12.0, p.text_muted)).center(PANEL_ARROW))
                    .width(PANEL_ARROW)
                    .height(PANEL_BTN)
                    .padding(0)
                    .style(theme::icon_button(p))
                    .on_press(ui(Ui::OpenVoiceSettings));
            row![tipped(b.into(), tip), tipped(arrow_btn.into(), arrow)]
                .align_y(Alignment::Center)
                .into()
        };
    let [mic, deaf] = super::voice::panel_buttons(app);
    let avail = panel_text_width(card_width(&t.metrics, app.sidebar_width()));
    // Clicking the avatar or name opens the status menu, like the
    // official user panel. The avatar animates while the panel's identity
    // area is hovered, like every avatar outside a profile.
    let hover = Hover::row(me.id, Zone::Panel);
    let identity = button(
        row![
            avatar_with_status(app, &me, 32.0, app.list_phase(hover)),
            container(column![
                text(super::ellipsize(me.display_name(), avail, 14.0, true))
                    .size(14)
                    .font(INTER_SEMIBOLD)
                    .color(p.header_text)
                    .wrapping(text::Wrapping::None),
                text(super::ellipsize(
                    app.chat.my_status.label(),
                    avail,
                    12.0,
                    false
                ))
                .size(12)
                .color(p.text_secondary)
                .wrapping(text::Wrapping::None),
            ])
            .width(Length::Fill)
            .clip(true),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([0, 4]))
    .width(Length::Fill)
    .on_press(ui(Ui::ToggleStatusMenu))
    .style(theme::icon_button(p));
    let identity = iced::widget::mouse_area(identity)
        .on_enter(Message::Ui(Ui::HoverEnter(hover)))
        .on_exit(Message::Ui(Ui::HoverLeave(hover)));
    let radius = t.metrics.radius_large;
    container(
        container(
            row![
                identity,
                toggle((mic.0, mic.1, mic.2, mic.3, tr("Input Device"))),
                toggle((deaf.0, deaf.1, deaf.2, deaf.3, tr("Output Device"))),
                small(Icon::Settings, Some(Ui::OpenSettings)),
            ]
            .spacing(PANEL_GAP)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(t.metrics.user_panel_height)
        .padding(Padding::from([0.0, PANEL_PAD]))
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: Some(iced::Background::Color(p.user_panel)),
            border: iced::Border {
                radius: radius.into(),
                width: 1.0,
                color: p.border,
            },
            ..Default::default()
        }),
    )
    .padding(t.metrics.user_card_margin)
    .width(Length::Fill)
    .height(Length::Fill)
    .align_y(iced::alignment::Vertical::Bottom)
    .into()
}
