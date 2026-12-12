//! Main pane: channel header, grouped message list with embeds and
//! attachments, composer and typing indicator.

use crate::i18n::{tr, trf};
use iced::widget::text::Span;
use iced::widget::{
    Space, button, column, container, hover, mouse_area, progress_bar, rich_text, row, rule,
    scrollable, span, text, text_editor, text_input, tooltip,
};
use iced::{Alignment, Background, Border, Color, Font, Length, Padding};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_BOLD, INTER_MEDIUM, INTER_SEMIBOLD};
use super::video;
use super::{
    El, avatar, cosmetics, format_day, format_time, format_timestamp, human_size, markdown,
    same_day, ui,
};
use crate::app::actions::{composer_id, edit_id, search_id};
use crate::app::composer;
use crate::app::dms::{DmDialogKind, DmUi};
use crate::app::emoji::{self, PickerTarget};
use crate::app::lightbox::Lightbox;
use crate::app::media_menu::MediaUi;
use crate::app::message_actions::MsgUi;
use crate::app::panels::Popover;
use crate::app::scroll_notify;
use crate::app::state::continues_group;
use crate::app::system_message::Link;
use crate::app::text_preview::{self, Preview};
use crate::app::{App, Message, Ui, View, emoji_url, input, jump, now_ms, preview_key};
use crate::app::{new_messages, system_message};
use crate::media::clip::Clip;
use crate::net::model::{self as model, Attachment, Channel, ChannelKind};
use crate::ui::anim_image::message_anim;
use crate::ui::lightbox::zoomable;

pub fn view(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let channel = app.open_channel().and_then(|c| app.chat.channels.get(&c));
    let body: El<'_> = match channel {
        Some(c) if app.age_gated(c) => column![header(app, c), age_gate(app, c)].into(),
        Some(c) => column![
            header(app, c),
            thread_bar(app, c).unwrap_or_else(super::empty),
            super::voice::dm_call_area(app, c).unwrap_or_else(super::empty),
            new_bar(app, c),
            messages(app, c),
            detached_bar(app, c),
            composer(app, c)
        ]
        .into(),
        None if matches!(app.view, View::Home(None)) => super::friends::view(app),
        None => empty(app),
    };
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::bg(p.bg_panel))
        .into()
}

fn empty(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let msg = match app.view {
        View::Home(_) => tr("Pick a conversation on the left to start chatting."),
        View::Guild { .. } => tr("This server has no text channels you can see."),
    };
    container(
        column![
            icon(Icon::Users, 64.0, p.text_muted),
            text(msg).size(16).color(p.text_muted)
        ]
        .spacing(16)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

pub(super) fn channel_title(app: &App, c: &Channel) -> String {
    match c.kind {
        ChannelKind::Dm | ChannelKind::GroupDm => c.label(|u| app.chat.user_name(u)),
        _ => c.name.clone().unwrap_or_default(),
    }
}

/// The icon before a channel's name (the header, the title bar).
pub(super) fn lead_icon(kind: ChannelKind) -> Icon {
    match kind {
        ChannelKind::Dm => Icon::AtSign,
        ChannelKind::GroupDm => Icon::Users,
        ChannelKind::Announcement => Icon::Megaphone,
        ChannelKind::Thread => Icon::MessageSquareText,
        _ => Icon::Hash,
    }
}

fn header<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let lead = lead_icon(c.kind);
    // A 1:1 DM shows the other person's avatar instead of the "@".
    let lead: El<'a> = match (
        c.kind,
        c.recipients.first().and_then(|u| app.chat.users.get(u)),
    ) {
        (ChannelKind::Dm, Some(u)) => super::avatar(app, u, 24.0),
        _ => icon(lead, 24.0, p.channel_icon),
    };
    let mut r = row![
        lead,
        emoji_text(
            channel_title(app, c),
            16.0,
            p.header_text,
            INTER_SEMIBOLD,
            false
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(topic) = c.topic.as_deref().filter(|t| !t.is_empty()) {
        r = r
            .push(
                container(rule::vertical(1).style(move |_| rule::Style {
                    color: p.bg_selected,
                    radius: 0.0.into(),
                    fill_mode: rule::FillMode::Full,
                    snap: true,
                }))
                .height(24)
                .padding(Padding::from([0, 4])),
            )
            .push(
                text(topic.to_owned())
                    .size(14)
                    .color(p.text_secondary)
                    .wrapping(text::Wrapping::None),
            );
    }
    // Header buttons with a tooltip; `active` lights the icon while its
    // popover or panel is open.
    let tip = |content: El<'a>, label: &'static str| -> El<'a> {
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
        .gap(8)
        .into()
    };
    let tool = |i: Icon, label: &'static str, msg: Ui, active: bool| -> El<'a> {
        tip(
            button(icon(
                i,
                24.0,
                if active {
                    p.header_text
                } else {
                    p.text_secondary
                },
            ))
            .padding(0)
            .on_press(ui(msg))
            .style(theme::link_button(p))
            .into(),
            label,
        )
    };
    // Guilds show the member list; DMs show the participants (or, in a 1:1
    // DM, the other person's profile).
    let in_guild = matches!(app.view, View::Guild { .. });
    let members: El<'a> = tool(
        Icon::Users,
        match (in_guild, app.members_open) {
            (true, true) => tr("Hide Member List"),
            (true, false) => tr("Show Member List"),
            (false, true) => tr("Hide User Profile"),
            (false, false) => tr("Show User Profile"),
        },
        Ui::ToggleMembers,
        app.members_open,
    );
    let open = app.panels.open;
    let muted = app.chat.is_channel_muted(c.id);
    let searching = app.search.open || app.search.panel_visible();
    // "Search <server>" / "Search <person>", wide like the official box.
    let search_name = match c.guild_id.and_then(|g| app.chat.guild(g)) {
        Some(g) => g.name.clone(),
        None => channel_title(app, c),
    };
    let search_hint = trf(tr("Search {name}"), &[("name", &search_name)]);
    let search_input = text_input(&search_hint, &app.search.input)
        .id(search_id())
        .on_input(|s| Message::Ui(Ui::SearchChanged(s)))
        .on_submit(Message::Ui(Ui::SubmitSearch))
        .size(14)
        .font(INTER)
        .padding(Padding::from([2, 6]))
        .style(theme::input(p, p.bg_app));
    let search_end: El<'a> = if searching {
        button(icon(Icon::X, 16.0, p.text_muted))
            .padding(0)
            .on_press(ui(Ui::CloseSearch))
            .style(theme::link_button(p))
            .into()
    } else {
        icon(Icon::Search, 16.0, p.text_muted)
    };
    let search = container(
        row![search_input, search_end]
            .spacing(4)
            .align_y(Alignment::Center),
    )
    .width(if searching { 320 } else { 224 })
    .height(28)
    .padding(Padding::from([0, 6]))
    .align_y(Alignment::Center)
    .style(theme::rounded_bg(p.bg_app, 4.0));
    let bell = tool(
        if muted { Icon::BellOff } else { Icon::Bell },
        tr("Notification Settings"),
        Ui::TogglePopover(Popover::Bell),
        open == Some(Popover::Bell),
    );
    let pins = tool(
        Icon::Pin,
        tr("Pinned Messages"),
        Ui::TogglePopover(Popover::Pins),
        open == Some(Popover::Pins),
    );
    let inbox = tool(
        Icon::Inbox,
        tr("Inbox"),
        Ui::TogglePopover(Popover::Inbox),
        open == Some(Popover::Inbox),
    );
    let mut tools = row![].spacing(16).align_y(Alignment::Center);
    if c.kind.is_private() {
        // DMs and groups, like the official header: call, video, pins, add
        // people, profile (or member list).
        let in_call = app.voice.connected_channel() == Some(c.id);
        tools = tools
            .push(tool(
                Icon::Phone,
                if in_call {
                    tr("In Call")
                } else {
                    tr("Start Voice Call")
                },
                Ui::Voice(crate::app::voice::VoiceUi::StartCall(c.id)),
                in_call,
            ))
            // Ferrocord has no video yet (docs/voice.md): shown, disabled.
            .push(tip(
                icon(Icon::Video, 24.0, p.text_muted),
                tr("Video calls are not supported yet"),
            ))
            .push(pins);
        let add = match (c.kind, c.recipients.first()) {
            (ChannelKind::GroupDm, _) => Some((
                tr("Add Friends to DM"),
                Ui::Dms(DmUi::Ask(DmDialogKind::AddPeople(c.id))),
            )),
            (ChannelKind::Dm, Some(u)) => {
                Some((tr("Add Friends to DM"), Ui::Dms(DmUi::NewGroupWith(*u))))
            }
            _ => None,
        };
        if let Some((label, msg)) = add {
            tools = tools.push(tool(Icon::UserPlus, label, msg, false));
        }
        tools = tools.push(tool(
            if c.kind == ChannelKind::Dm {
                Icon::UserRound
            } else {
                Icon::Users
            },
            if app.members_open {
                tr("Hide User Profile")
            } else {
                tr("Show User Profile")
            },
            Ui::ToggleMembers,
            app.members_open,
        ));
    } else {
        if in_guild {
            tools = tools.push(tool(
                Icon::MessageSquareText,
                tr("Threads"),
                Ui::TogglePopover(Popover::Threads),
                open == Some(Popover::Threads),
            ));
        }
        tools = tools.push(bell).push(pins).push(members);
    }
    // Ferrocord's own title bar carries the inbox; with the system one it
    // stays here.
    let tools = tools.push(search);
    let tools: El<'a> = if app.custom_titlebar() {
        tools.into()
    } else {
        tools.push(inbox).into()
    };
    container(
        row![container(r).width(Length::Fill).clip(true), tools]
            .spacing(16)
            .align_y(Alignment::Center),
    )
    .height(t.metrics.header_height)
    .width(Length::Fill)
    .padding(Padding::from([0, 16]))
    .align_y(Alignment::Center)
    .style(theme::header(p))
    .into()
}

fn welcome<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    let p = app.theme.palette;
    let (title, sub) = match c.kind {
        ChannelKind::Dm | ChannelKind::GroupDm => (
            channel_title(app, c),
            trf(
                tr("This is the beginning of your direct message history with {user}."),
                &[("user", &channel_title(app, c))],
            ),
        ),
        _ => (
            trf(
                tr("Welcome to #{channel}!"),
                &[("channel", &c.name.as_deref().unwrap_or(""))],
            ),
            trf(
                tr("This is the start of the #{channel} channel."),
                &[("channel", &c.name.as_deref().unwrap_or(""))],
            ),
        ),
    };
    let badge: El<'a> = match c.kind {
        ChannelKind::Dm => match c.recipients.first().and_then(|u| app.chat.users.get(u)) {
            Some(u) => avatar(app, u, 80.0),
            None => Space::new().into(),
        },
        _ => container(icon(Icon::Hash, 42.0, p.header_text))
            .center(68)
            .style(theme::rounded_bg(p.bg_selected, 34.0))
            .into(),
    };
    let mut col = column![
        badge,
        text(title).size(32).font(INTER_BOLD).color(p.header_text),
        text(sub).size(16).color(p.text_secondary),
    ]
    .spacing(8)
    .padding(Padding::from([16, 16]).bottom(8));
    // "Edit Channel" under the intro of a server channel, with permission.
    if c.guild_id.is_some()
        && !matches!(c.kind, ChannelKind::Dm | ChannelKind::GroupDm)
        && app.chat.channel_permissions(c.id) & crate::app::permissions::MANAGE_CHANNELS != 0
    {
        col = col.push(
            button(
                row![
                    icon(Icon::Pencil, 14.0, p.header_text),
                    text(tr("Edit Channel"))
                        .size(14)
                        .font(INTER_MEDIUM)
                        .color(p.header_text),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([6, 12]))
            .on_press(ui(Ui::Channel(
                crate::app::channel_admin::ChannelUi::OpenEdit(c.id),
            )))
            .style(theme::secondary_button(p)),
        );
    }
    col.into()
}

fn day_divider<'a>(app: &App, ms: u64) -> El<'a> {
    let p = app.theme.palette;
    let line = move || {
        rule::horizontal(1).style(move |_| rule::Style {
            color: p.bg_selected,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
    };
    row![
        line(),
        text(format_day(ms))
            .size(12)
            .font(INTER_SEMIBOLD)
            .color(p.text_muted),
        line()
    ]
    .spacing(8)
    .padding(Padding::from([8, 16]))
    .align_y(Alignment::Center)
    .into()
}

fn messages<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    let p = app.theme.palette;
    let now = now_ms();
    let window = app.chat.messages.get(&c.id);
    let mut col = column![].width(Length::Fill);
    match window {
        Some(w) if w.reached_start => col = col.push(welcome(app, c)),
        Some(w) if w.loading => {
            col = col.push(
                container(text(tr("Loading messages…")).size(14).color(p.text_muted))
                    .padding(16)
                    .center_x(Length::Fill),
            );
        }
        _ => col = col.push(welcome(app, c)),
    }
    if let Some(w) = window {
        let mut prev: Option<&model::Message> = None;
        let first_new = unread_in(app, c).map(|u| u.first);
        let mut collapsed_ignored = false;
        for m in &w.messages {
            // Ignored users: one line for each run of their messages.
            if matches!(m.kind, 0 | 19) && app.people.ignored.contains(&m.author.id) {
                if !collapsed_ignored {
                    col = col.push(ignored_row(app));
                    collapsed_ignored = true;
                }
                prev = Some(m);
                continue;
            }
            collapsed_ignored = false;
            let new_day = prev.is_none_or(|pm| !same_day(pm.timestamp_ms(), m.timestamp_ms()));
            if new_day && prev.is_some() {
                col = col.push(day_divider(app, m.timestamp_ms()));
            }
            let is_first_new = first_new == Some(m.id);
            if is_first_new {
                col = col.push(new_divider(app));
            }
            let grouped =
                !new_day && !is_first_new && prev.is_some_and(|pm| continues_group(pm, m));
            if m.kind == 3 {
                // Call service message.
                col = col.push(super::voice::call_message(app, m, now));
            } else if let Some(line) = system_line(app, c, m) {
                col = col.push(system_row(app, c, m, line, now));
            } else {
                col = col.push(message(app, c, m, grouped, now));
            }
            prev = Some(m);
        }
    }
    col = col.push(Space::new().height(24));
    // Scrolling reaches `update` only near an edge with a page to load.
    let edges = app.chat_edges();
    // `direction` resets the anchor, so it must come first. The scrollable
    // shrinks to its content (up to the free height) under a filler, so a
    // channel with few messages sits at the bottom, just above the composer,
    // like the official client.
    let list = super::smooth_scroll::smooth(
        scrollable(col)
            .id(jump::list_id())
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(8)
                    .scroller_width(8)
                    .margin(2),
            ))
            .anchor_bottom()
            .on_scroll_maybe(move |vp| {
                scroll_notify::chat_wants_load(
                    edges,
                    vp.absolute_offset_reversed().y,
                    vp.absolute_offset().y,
                )
                .then_some(Message::Ui(Ui::Scrolled(vp)))
            })
            .style(theme::thin_scrollbar(p, true))
            .height(Length::Shrink),
    )
    .bench(super::bench::enabled() && app.cfg.mock);
    column![Space::new().height(Length::Fill), list]
        .height(Length::Fill)
        .into()
}

/// The line that stands for a run of messages from ignored users.
fn ignored_row<'a>(app: &App) -> El<'a> {
    let p = app.theme.palette;
    container(
        row![
            icon(Icon::EyeOff, 14.0, p.text_muted),
            text(tr("Ignored message")).size(13).color(p.text_muted),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([4, 0]).left(72))
    .into()
}

fn message<'a>(
    app: &'a App,
    c: &'a Channel,
    m: &'a model::Message,
    grouped: bool,
    now: u64,
) -> El<'a> {
    let p = app.theme.palette;
    let mentioned = app.chat.mentions_me(m) && !c.kind.is_private();
    let base = if m.failed {
        p.danger
    } else if m.pending {
        p.text_muted
    } else {
        p.text_normal
    };
    let editing = app.editing.as_ref().filter(|e| e.message == m.id);
    let forwarded = m.forwarded().map(|f| forwarded_block(app, m, f));
    let mut body = column![].spacing(4).width(Length::Fill);
    if let Some(e) = editing {
        body = body.push(edit_box(app, e));
    } else if let Some(s) = app.selecting(m.id) {
        body = body.push(select_box(app, s));
    } else if !m.content.is_empty() && (!m.content_is_media_link() || !app.show_embeds()) {
        body = body.push(if m.edited {
            markdown::render_marked(app, m.id, &m.content, base, app.chat_font(), tr("(edited)"))
        } else {
            markdown::render(app, m.id, &m.content, base, app.chat_font())
        });
    }
    if let Some(f) = forwarded {
        body = body.push(f);
    }
    if let Some(poll) = m.poll() {
        body = body.push(super::poll::view(app, m.id, poll, now));
    }
    let own = Some(m.author.id) == app.chat.me_id();
    for a in &m.attachments {
        let cover = a
            .is_explicit()
            .then(|| sensitive_cover(app, m.id, Some(m.channel_id), own))
            .flatten();
        body = body.push(cover.unwrap_or_else(|| attachment(app, a)));
    }
    for s in &m.stickers {
        body = body.push(message_sticker(app, s, STICKER_SIZE, Some(m.id)));
    }
    // "Show embeds and preview website links".
    if app.show_embeds() {
        for card in super::embeds::message_embeds(app, m) {
            body = body.push(card);
        }
    }
    if app.show_embeds() {
        for card in super::link_cards::cards(app, &m.content) {
            body = body.push(card);
        }
    }
    if !m.components().is_empty() {
        body = body.push(super::components::view(app, m));
    }
    if let Some(d) = super::plugins::decorations(app, m.id) {
        body = body.push(d);
    }
    // "Show emoji reactions on messages".
    if app.show_reactions() && !m.reactions.is_empty() {
        body = body.push(reactions_row(app, c, m));
    }
    if m.failed {
        body = body.push(
            text(tr("Message could not be delivered."))
                .size(12)
                .color(p.danger),
        );
    }
    // The thread this message opened, last in the body: the L line of the
    // gutter ends at the middle of it.
    if let Some(t) = m.thread() {
        body = body.push(super::link_cards::thread_preview(
            app,
            m.guild_id.or(c.guild_id),
            t,
        ));
    }

    let gutter = 72.0;
    let preview = if m.referenced.is_some() {
        app.chat.reply_preview(m)
    } else {
        None
    };
    let line: El<'a> = if app.compact() {
        compact_line(app, c, m, grouped, body, preview.as_ref())
    } else if grouped {
        row![
            container(
                text(format_time(m.timestamp_ms()))
                    .size(11)
                    .color(Color::TRANSPARENT)
            )
            .width(gutter)
            .padding(Padding::ZERO.left(16).top(4)),
            body
        ]
        .padding(Padding::from([2, 0]).right(48))
        .into()
    } else {
        let name_color = app
            .chat
            .author_color(m.guild_id.or(c.guild_id), m)
            .filter(|_| app.settings.local.role_colors)
            .map(theme::from_int)
            .unwrap_or(p.header_text);
        let profile_guild = m.guild_id.or(c.guild_id);
        let mut name_row = row![cosmetics::clickable(
            cosmetics::name(
                app,
                &m.author,
                app.chat.author_name(m.guild_id.or(c.guild_id), m),
                theme::text_px(app.chat_font()),
                INTER_MEDIUM,
                name_color
            ),
            &m.author,
            profile_guild
        )]
        .spacing(8)
        .align_y(Alignment::Center);
        if let Some(tag) = cosmetics::tag_chip(app, &m.author) {
            name_row = name_row.push(tag);
        }
        if m.author.bot {
            name_row = name_row.push(
                container(
                    text(tr("BOT"))
                        .size(10)
                        .font(INTER_SEMIBOLD)
                        .color(p.accent_text),
                )
                .padding(Padding::from([1, 4]))
                .style(theme::rounded_bg(p.accent, 3.0)),
            );
        }
        name_row = name_row.push(
            text(format_timestamp(m.timestamp_ms(), now))
                .size(12)
                .color(p.text_muted),
        );
        let avatar_cell = container(cosmetics::clickable(
            super::hover_avatar(
                app,
                &m.author,
                40.0,
                crate::app::anim::Hover::message(m.author.id, m.id),
            ),
            &m.author,
            profile_guild,
        ))
        .width(gutter)
        .padding(Padding::ZERO.left(16).top(2));
        // With a thread: an L line runs from under the avatar down to the
        // middle of the preview at the foot of the message.
        let gutter_cell: El<'a> = if m.thread().is_some() {
            let line = theme::thread_line(p);
            let from_centre = Padding::ZERO.left(35);
            column![
                avatar_cell,
                Space::new().height(4),
                container(
                    container(Space::new())
                        .width(2)
                        .height(Length::Fill)
                        .style(theme::bg(line))
                )
                .padding(from_centre)
                .height(Length::Fill),
                container(super::icons::icon_sized(
                    Icon::ThreadSpine,
                    36.0,
                    18.0,
                    line
                ))
                .padding(from_centre),
                Space::new().height(super::link_cards::THREAD_PREVIEW_H / 2.0 - 1.0),
            ]
            .width(gutter)
            .height(Length::Fill)
            .into()
        } else {
            avatar_cell.into()
        };
        let main = row![
            gutter_cell,
            column![name_row, body].spacing(2).width(Length::Fill)
        ]
        .padding(Padding::from([2, 0]).right(48));
        let preview = preview.map(|pv| reply_header(app, c, m, &pv));
        let header = preview.or_else(|| command_header(app, c, m));
        let gap = f32::from(app.settings.local.group_spacing);
        match header {
            Some(header) => column![container(header).padding(Padding::ZERO.top(gap)), main].into(),
            None => container(main).padding(Padding::ZERO.top(gap)).into(),
        }
    };

    let jump_target = app.highlight == Some(m.id);
    let menu_target = app.menu.is_some_and(|mn| mn.message == m.id);
    let tint = if jump_target {
        Some(Color { a: 0.12, ..p.link })
    } else if mentioned {
        Some(p.bubble_in)
    } else if menu_target {
        Some(p.bg_hover)
    } else if app.plugins.decorations.highlighted(m.id.0) {
        Some(theme::plugin_highlight(p))
    } else {
        None
    };
    let bar: El<'a> = if mentioned {
        row![
            container(text(""))
                .width(2)
                .height(Length::Fill)
                .style(theme::bg(p.mention_bar)),
            container(line)
                .width(Length::Fill)
                .padding(Padding::ZERO.bottom(2)),
        ]
        .height(Length::Shrink)
        .into()
    } else {
        line
    };
    let base_el: El<'a> = match tint {
        Some(t) => container(bar)
            .width(Length::Fill)
            .style(theme::bg(t))
            .into(),
        None => container(bar).width(Length::Fill).into(),
    };
    let interactive =
        !m.pending && !m.failed && matches!(m.kind, 0 | 19 | 20 | 23) && editing.is_none();
    let el: El<'a> = if interactive {
        let overlay = container(action_bar(app, c, m))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::ZERO.right(16))
            .align_right(Length::Fill)
            .align_top(Length::Fill)
            .style(theme::bg(p.message_hover()));
        let h = crate::app::anim::Hover::message(m.author.id, m.id);
        mouse_area(forced_hover(app.shot_bar == Some(m.id), base_el, overlay))
            .on_right_press(ui(Ui::ContextMenu(m.id)))
            .on_enter(Message::Ui(Ui::HoverEnter(h)))
            .on_exit(Message::Ui(Ui::HoverLeave(h)))
            .into()
    } else {
        base_el
    };
    if jump_target {
        container(el).id(jump::row_id(m.id)).into()
    } else {
        el
    }
}

/// The hover overlay: shown while the pointer is over `base`, or always when
/// `forced` (a screenshot has no pointer).
fn forced_hover<'a>(forced: bool, base: El<'a>, overlay: impl Into<El<'a>>) -> El<'a> {
    if forced {
        iced::widget::stack![base, overlay.into()].into()
    } else {
        hover(base, overlay)
    }
}

/// "↪ Forwarded" and the copy of the original behind a quote bar.
fn forwarded_block<'a>(app: &'a App, outer: &model::Message, f: &'a model::Message) -> El<'a> {
    let p = app.theme.palette;
    let mut col = column![
        row![
            icon(Icon::Reply, 14.0, p.text_muted),
            text(tr("Forwarded"))
                .size(13)
                .font(theme::INTER_ITALIC)
                .color(p.text_muted),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
    ]
    .spacing(4);
    if !f.content.is_empty() && (!f.content_is_media_link() || !app.show_embeds()) {
        col = col.push(markdown::render(
            app,
            f.id,
            &f.content,
            p.text_normal,
            app.chat_font(),
        ));
    }
    for a in &f.attachments {
        let cover = a
            .is_explicit()
            .then(|| sensitive_cover(app, f.id, app.open_channel(), false))
            .flatten();
        col = col.push(cover.unwrap_or_else(|| attachment(app, a)));
    }
    if !f.components().is_empty() {
        col = col.push(super::components::view(app, f));
    }
    for s in &f.stickers {
        col = col.push(message_sticker(app, s, STICKER_SIZE, Some(f.id)));
    }
    if app.show_embeds() {
        for card in super::embeds::message_embeds(app, f) {
            col = col.push(card);
        }
    }
    // The way back to the original, when we can see it.
    let source = outer
        .extra
        .as_ref()
        .and_then(|e| e.forwarded_from)
        .filter(|(c, _)| app.chat.channels.contains_key(c));
    if let Some((channel, message)) = source {
        col = col.push(
            button(
                text(tr("Jump to original"))
                    .size(12)
                    .color(p.text_secondary),
            )
            .padding(0)
            .on_press(ui(Ui::JumpTo { channel, message }))
            .style(theme::link_button(p)),
        );
    }
    row![
        container(Space::new())
            .width(3)
            .height(Length::Fill)
            .style(theme::rounded_bg(p.border, 2.0)),
        col.width(Length::Fill),
    ]
    .spacing(10)
    .height(Length::Shrink)
    .into()
}

fn unread_in(app: &App, c: &Channel) -> Option<new_messages::Unread> {
    let marker = app.chat.new_marker.filter(|n| n.channel == c.id)?;
    let w = app.chat.messages.get(&c.id)?;
    new_messages::unread(marker, &w.messages, app.chat.me_id(), w.reached_start)
}

/// The red "NEW" line above the first unread message.
fn new_divider(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let line = row![
        container(Space::new())
            .width(Length::Fill)
            .height(1)
            .style(theme::bg(p.danger)),
        container(
            text(tr("NEW"))
                .size(10)
                .font(INTER_BOLD)
                .color(p.accent_text)
        )
        .padding(Padding::from([1, 4]))
        .style(theme::rounded_bg(p.danger, 3.0)),
    ]
    .align_y(Alignment::Center);
    container(line).padding(Padding::from([4, 16])).into()
}

/// "N new messages" with "Jump" and "Mark as read".
fn new_bar<'a>(app: &'a App, c: &Channel) -> El<'a> {
    let p = app.theme.palette;
    let Some(u) = unread_in(app, c) else {
        return Space::new().into();
    };
    let count = if u.more {
        format!("{}+", u.count)
    } else {
        u.count.to_string()
    };
    let since = format_timestamp(u.first.timestamp_ms(), now_ms());
    let label = trf(
        tr("New messages: {count}, since {time}"),
        &[("count", &count), ("time", &since)],
    );
    container(
        row![
            button(text(label).size(13).font(INTER_MEDIUM).color(p.accent_text))
                .padding(0)
                .on_press(ui(Ui::JumpTo {
                    channel: c.id,
                    message: u.first,
                }))
                .style(theme::link_button(p)),
            Space::new().width(Length::Fill),
            button(
                text(tr("Mark as read"))
                    .size(13)
                    .font(INTER_SEMIBOLD)
                    .color(p.accent_text)
            )
            .padding(0)
            .on_press(ui(Ui::DismissNew))
            .style(theme::link_button(p)),
        ]
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([4, 16]))
    .width(Length::Fill)
    .style(theme::bg(p.accent))
    .into()
}

fn system_line(app: &App, c: &Channel, m: &model::Message) -> Option<system_message::Line> {
    let guild = m.guild_id.or(c.guild_id);
    let target = m.mentioned().first();
    system_message::describe(
        m,
        &system_message::Names {
            author: app.chat.author_name(guild, m),
            target: target.map(|u| app.chat.display_name(guild, u)),
        },
    )
}

/// What a pressable part of a service line does here, when it can.
fn system_link(app: &App, m: &model::Message, line: &system_message::Line, l: Link) -> Option<Ui> {
    match l {
        Link::PinnedMessage => m
            .reply_to
            .filter(|_| m.kind == 6)
            .map(|message| Ui::JumpTo {
                channel: m.channel_id,
                message,
            }),
        Link::Pins => Some(Ui::TogglePopover(Popover::Pins)),
        Link::Threads => Some(Ui::TogglePopover(Popover::Threads)),
        Link::Thread => {
            // The notice carries the thread's name; the thread is the one of
            // this channel that has it.
            let name = line
                .parts
                .iter()
                .find(|p| p.link == Some(Link::Thread))
                .map(|p| p.text.as_str())?;
            app.chat
                .channels
                .values()
                .filter(|ch| ch.thread.is_some() && ch.parent_id == Some(m.channel_id))
                .filter(|ch| ch.name.as_deref() == Some(name))
                .max_by_key(|ch| ch.id)
                .map(|ch| Ui::Thread(crate::app::threads::ThreadUi::Open(ch.id)))
        }
    }
}

/// A service message: glyph, one line (the name and the parts that lead
/// somewhere in bold, those pressable) and the time, no avatar.
fn system_row<'a>(
    app: &'a App,
    c: &'a Channel,
    m: &'a model::Message,
    line: system_message::Line,
    now: u64,
) -> El<'a> {
    use system_message::Glyph as G;
    let p = app.theme.palette;
    let (glyph, color) = match line.glyph {
        G::Join => (Icon::ArrowRight, p.success),
        G::Leave => (Icon::LogOut, p.danger),
        G::Edit => (Icon::Pencil, p.text_muted),
        G::Pin => (Icon::Pin, p.text_muted),
        G::Boost => (Icon::Star, p.accent),
        G::Thread => (Icon::MessageSquareText, p.text_muted),
        G::Announce => (Icon::Megaphone, p.text_muted),
        G::Warning => (Icon::TriangleAlert, p.danger),
    };
    let mut spans: Vec<Span<'a, Ui, Font>> = line
        .parts
        .iter()
        .flat_map(|part| {
            let target = part.link.and_then(|l| system_link(app, m, &line, l));
            let bold = part.bold;
            super::emoji_font::emoji_spans(&part.text, move |sp| {
                let sp = if bold {
                    sp.color(p.header_text).font(INTER_SEMIBOLD)
                } else {
                    sp.color(p.text_secondary).font(INTER)
                };
                match &target {
                    Some(t) => sp.link(t.clone()),
                    None => sp,
                }
            })
        })
        .collect();
    // The time follows the sentence inside the same text, with no break
    // inside it ("Today at 04:42" must not split in two lines).
    spans.push(span(" ").size(15.0).font(INTER));
    spans.push(
        span(format_timestamp(m.timestamp_ms(), now).replace(' ', "\u{a0}"))
            .size(12.0)
            .color(p.text_muted)
            .font(INTER),
    );
    let label: El<'a> = rich_text(spans)
        .size(15.0)
        .on_link_click(Message::Ui)
        .width(Length::Fill)
        .into();
    let head = row![
        container(icon(glyph, 16.0, color))
            .width(56)
            .align_x(Alignment::Center),
        label,
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut body = column![head].spacing(4);
    // "Wave to say hi!": a join can be answered with a wave, only when the
    // user presses it.
    if m.kind == 7 && Some(m.author.id) != app.chat.me_id() && !app.msg.waved.contains(&m.id) {
        body = body.push(
            container(
                button(
                    row![
                        emoji_text("👋", 16.0, p.text_normal, INTER, false),
                        text(tr("Wave to say hi!"))
                            .size(14)
                            .font(INTER_MEDIUM)
                            .color(p.text_normal),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([4, 10]))
                .on_press(ui(MsgUi::Wave(m.id).into()))
                .style(theme::quick_tile(p)),
            )
            .padding(Padding::ZERO.left(64)),
        );
    }
    if app.show_reactions() && !m.reactions.is_empty() {
        body = body.push(container(reactions_row(app, c, m)).padding(Padding::ZERO.left(64)));
    }
    let el = container(body)
        .padding(Padding::from([8, 0]).left(16))
        .width(Length::Fill);
    let el: El<'a> = mouse_area(el)
        .on_right_press(ui(Ui::ContextMenu(m.id)))
        .into();
    if app.highlight == Some(m.id) {
        container(el).id(jump::row_id(m.id)).into()
    } else {
        el
    }
}

/// "╭─ (avatar) @name snippet": click jumps to the original message.
fn reply_header<'a>(
    app: &'a App,
    c: &'a Channel,
    m: &'a model::Message,
    pv: &model::ReplyPreview,
) -> El<'a> {
    let p = app.theme.palette;
    let spine = container(icon(Icon::ReplySpine, 24.0, p.text_muted))
        .width(Length::Shrink)
        .padding(Padding::ZERO.left(36).top(6));
    let mut r = row![spine].spacing(4).align_y(Alignment::Center);
    let target = pv.message_id.or(m.reply_to);
    let content: El<'a> = if pv.deleted {
        text(tr("Original message was deleted"))
            .size(14)
            .font(theme::INTER_ITALIC)
            .color(p.text_muted)
            .into()
    } else {
        let mut inner = row![].spacing(4).align_y(Alignment::Center);
        if let Some(a) = &pv.author {
            let color = app
                .chat
                .author_color(
                    m.guild_id.or(c.guild_id),
                    &model::Message {
                        author: a.clone(),
                        author_roles: vec![],
                        author_nick: None,
                        has_member: false,
                        ..m.clone()
                    },
                )
                .filter(|_| app.settings.local.role_colors)
                .map(theme::from_int)
                .unwrap_or(p.text_secondary);
            inner = inner.push(avatar(app, a, 16.0)).push(emoji_text(
                format!("@{}", app.chat.display_name(m.guild_id.or(c.guild_id), a)),
                14.0,
                color,
                INTER_MEDIUM,
                false,
            ));
        }
        let snippet = pv.content.replace('\n', " ");
        let snippet = if snippet.is_empty() && pv.has_attachment {
            tr("Click to see attachment").to_owned()
        } else {
            snippet
        };
        inner = inner.push(
            text(snippet)
                .size(14)
                .color(p.text_secondary)
                .wrapping(text::Wrapping::None),
        );
        if pv.has_attachment {
            inner = inner.push(icon(Icon::Image, 16.0, p.text_secondary));
        }
        inner.into()
    };
    let pressable = container(content).max_width(640).clip(true);
    r = r.push(match target {
        Some(t) if !pv.deleted => button(pressable)
            .padding(0)
            .on_press(ui(Ui::JumpTo {
                channel: m.channel_id,
                message: t,
            }))
            .style(theme::link_button(p))
            .into(),
        _ => El::from(pressable),
    });
    r.into()
}

/// "╭─ (avatar) name used /command" above a bot's answer.
fn command_header<'a>(app: &'a App, c: &'a Channel, m: &'a model::Message) -> Option<El<'a>> {
    let p = app.theme.palette;
    let i = m.interaction()?;
    let guild = m.guild_id.or(c.guild_id);
    let name = app.chat.display_name(guild, &i.user);
    let line = if i.name.is_empty() {
        trf(tr("{name} used a command"), &[("name", &name)])
    } else {
        trf(
            tr("{name} used /{command}"),
            &[("name", &name), ("command", &i.name)],
        )
    };
    Some(
        row![
            container(icon(Icon::ReplySpine, 24.0, p.text_muted))
                .padding(Padding::ZERO.left(36).top(6)),
            avatar(app, &i.user, 16.0),
            emoji_text(line, 14.0, p.text_secondary, INTER, false),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into(),
    )
}

fn reactions_row<'a>(app: &'a App, c: &'a Channel, m: &'a model::Message) -> El<'a> {
    let pills: Vec<El<'a>> = m
        .reactions
        .iter()
        .map(|re| super::reactions::pill(app, c.id, m, re))
        .collect();
    row(pills)
        .spacing(4)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(4)
        .into()
}

/// A button per quick reaction (the emoji used most lately, or the defaults
/// before there is any), `n` of them, shared by the hover toolbar and the
/// message menu. `side` is the width of a button; `None` makes each one fill
/// an equal share of its row.
pub(super) fn quick_buttons<'a>(
    app: &'a App,
    n: usize,
    side: Option<f32>,
    action: impl Fn(model::Emoji) -> Ui,
) -> Vec<El<'a>> {
    let p = app.theme.palette;
    let access = app.nitro_access();
    emoji::quick_reactions(&app.recent_emoji, &app.chat.guilds, &access, n)
        .into_iter()
        .map(|item| {
            let (face, e): (El<'a>, model::Emoji) = match item {
                emoji::RecentItem::Unicode(s) => (
                    emoji_text(s, 18.0, p.text_normal, INTER, false),
                    model::Emoji::unicode(s),
                ),
                emoji::RecentItem::Custom(_, ce, _) => (
                    match app.image(&emoji_url(&app.cfg.cdn_url, ce.id)) {
                        Some(h) => iced::widget::image(h.clone()).width(20).height(20).into(),
                        None => text(":").size(14).color(p.text_muted).into(),
                    },
                    model::Emoji::custom(ce),
                ),
            };
            let face = match side {
                Some(w) => container(face).center(w),
                None => container(face).center_x(Length::Fill).center_y(36),
            };
            let b = button(face).padding(0).on_press(ui(action(e)));
            match side {
                Some(_) => b.style(theme::icon_button(p)).into(),
                None => b.width(Length::Fill).style(theme::quick_tile(p)).into(),
            }
        })
        .collect()
}

/// Floating toolbar shown while hovering a message: three frequent
/// reactions, then add reaction, reply, forward, create thread and "...".
fn action_bar<'a>(app: &'a App, c: &'a Channel, m: &'a model::Message) -> El<'a> {
    let p = app.theme.palette;
    let mine = Some(m.author.id) == app.chat.me_id();
    let tool = |i: Icon, msg: Ui| -> El<'a> {
        button(container(icon(i, 20.0, p.text_secondary)).center(30))
            .padding(0)
            .on_press(ui(msg))
            .style(theme::icon_button(p))
            .into()
    };
    // One-click reactions with the most used emoji, like the official
    // client's hover bar.
    let mut r = row![].spacing(0).align_y(Alignment::Center);
    for b in quick_buttons(app, emoji::QUICK_REACTIONS, Some(30.0), |e| {
        Ui::ToggleReaction(m.id, e)
    }) {
        r = r.push(b);
    }
    r = r.push(
        container(container(Space::new().width(1).height(20)).style(theme::bg(p.border)))
            .padding(Padding::from([0, 4])),
    );
    r = r.push(tool(
        Icon::SmilePlus,
        Ui::OpenEmojiPicker(PickerTarget::Reaction {
            channel: c.id,
            message: m.id,
        }),
    ));
    if input::shift_down() {
        for (i, action) in super::message_actions::shift_tools(app, c.id, m) {
            r = r.push(tool(i, action));
        }
    }
    if mine && matches!(m.kind, 0 | 19) {
        r = r.push(tool(Icon::Pencil, Ui::StartEdit(m.id)));
    }
    r = r.push(tool(Icon::Reply, Ui::StartReply(m.id)));
    if crate::app::message_actions::can_forward(m) {
        r = r.push(tool(Icon::Forward, MsgUi::OpenForward(m.id).into()));
    }
    if app.can_start_thread(c.id, m) {
        r = r.push(tool(Icon::MessagesSquare, MsgUi::OpenThread(m.id).into()));
    }
    r = r.push(tool(Icon::Ellipsis, Ui::ContextMenu(m.id)));
    container(r)
        .padding(2)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.bg_panel)),
            border: Border {
                radius: 6.0.into(),
                width: 1.0,
                color: p.border,
            },
            ..Default::default()
        })
        .into()
}

/// Maps a composer binding to the app message.
fn bind(b: text_editor::Binding<Ui>) -> text_editor::Binding<Message> {
    use text_editor::Binding as B;
    match b {
        B::Custom(u) => B::Custom(Message::Ui(u)),
        B::Sequence(v) => B::Sequence(v.into_iter().map(bind).collect()),
        B::Unfocus => B::Unfocus,
        B::Copy => B::Copy,
        B::Cut => B::Cut,
        B::Paste => B::Paste,
        B::Move(m) => B::Move(m),
        B::Select(m) => B::Select(m),
        B::SelectWord => B::SelectWord,
        B::SelectLine => B::SelectLine,
        B::SelectAll => B::SelectAll,
        B::Insert(c) => B::Insert(c),
        B::Enter => B::Enter,
        B::Backspace => B::Backspace,
        B::Delete => B::Delete,
    }
}

/// Inline editor shown in place of the message text.
fn edit_box<'a>(app: &'a App, e: &'a crate::app::actions::Editing) -> El<'a> {
    let p = app.theme.palette;
    let input = text_editor(e.text.content())
        .id(edit_id())
        .on_action(|a| Message::Ui(Ui::EditAction(a)))
        .key_binding(|kp| composer::key_binding(kp, false, Ui::SubmitEdit, None).map(bind))
        .size(16)
        .font(INTER)
        .line_height(iced::widget::text::LineHeight::Absolute(
            composer::LINE_HEIGHT.into(),
        ))
        .padding(Padding::from([composer::PADDING_Y, 12.0]))
        .max_height(composer::text_height_limits(crate::app::input::window_size().height).1)
        .style(theme::editor(p, p.composer_bg));
    let link = |label: &'static str, msg: Ui| -> El<'a> {
        button(text(label).size(12).color(p.link))
            .padding(0)
            .on_press(ui(msg))
            .style(theme::link_button(p))
            .into()
    };
    column![
        input,
        row![
            text(tr("escape to ")).size(12).color(p.text_muted),
            link(tr("cancel"), Ui::CancelEdit),
            text(tr(" • enter to ")).size(12).color(p.text_muted),
            link(tr("save"), Ui::SubmitEdit),
        ]
    ]
    .spacing(4)
    .into()
}

/// "Select Text": the message text in a read-only editor (no border, the
/// chat's own size and colour) with a line saying how to copy and leave.
fn select_box<'a>(app: &'a App, s: &'a crate::app::text_select::Selecting) -> El<'a> {
    use crate::app::text_select::{SELECT_ID, SelectUi};
    let p = app.theme.palette;
    let input = text_editor(&s.content)
        .id(iced::widget::Id::new(SELECT_ID))
        .on_action(|a| ui(Ui::Select(SelectUi::Action(a))))
        .size(app.chat_font())
        .font(INTER)
        .padding(0)
        .style(theme::editor(p, Color::TRANSPARENT));
    let done = button(text(tr("Done")).size(12).color(p.link))
        .padding(0)
        .on_press(ui(Ui::Select(SelectUi::Close)))
        .style(theme::link_button(p));
    column![
        input,
        row![
            text(tr("Ctrl+C copies the selection. Escape to finish."))
                .size(12)
                .color(p.text_muted),
            done,
        ]
        .spacing(8)
    ]
    .spacing(4)
    .into()
}

fn detached_bar<'a>(app: &'a App, c: &Channel) -> El<'a> {
    let p = app.theme.palette;
    let detached = app.chat.messages.get(&c.id).is_some_and(|w| w.detached);
    if !detached {
        return Space::new().into();
    }
    container(
        row![
            text(tr("You're viewing older messages"))
                .size(14)
                .font(INTER_MEDIUM)
                .color(p.accent_text)
                .width(Length::Fill),
            button(
                row![
                    text(tr("Jump To Present"))
                        .size(14)
                        .font(INTER_SEMIBOLD)
                        .color(p.accent_text),
                    icon(Icon::ArrowDown, 16.0, p.accent_text),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
            )
            .padding(0)
            .on_press(ui(Ui::JumpToPresent))
            .style(theme::link_button(p)),
        ]
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([6, 16]))
    .width(Length::Fill)
    .style(theme::bg(p.accent))
    .into()
}

/// An image (attachment, GIF or image link) fitted into 550x400, with a
/// placeholder until it has loaded.
fn image_box<'a>(
    app: &'a App,
    key: &str,
    width: Option<u32>,
    height: Option<u32>,
    zoom: Lightbox,
) -> El<'a> {
    let p = app.theme.palette;
    let (w, h) = super::fit_media(width.unwrap_or(400), height.unwrap_or(300));
    if let Some(a) = app.media_anim(key) {
        return zoomable(
            message_anim(app, a, w as f32, h as f32).border_radius(8.0),
            zoom,
        );
    }
    match app.image(key) {
        Some(handle) => zoomable(
            iced::widget::image(handle.clone())
                .width(w as f32)
                .height(h as f32)
                .border_radius(8.0),
            zoom,
        ),
        None => container(icon(Icon::Image, 32.0, p.text_muted))
            .width(w as f32)
            .height(h as f32)
            .center_x(w as f32)
            .center_y(h as f32)
            .style(theme::rounded_bg(p.embed_bg, 8.0))
            .into(),
    }
}

/// Side of a sticker in a message (the official client's size).
const STICKER_SIZE: f32 = 160.0;

/// A sticker image, or a box with its name while loading and for Lottie
/// stickers (vector animations, not rendered).
pub(super) fn sticker<'a>(app: &'a App, s: &model::Sticker, size: f32) -> El<'a> {
    message_sticker(app, s, size, None)
}

/// A sticker of message `msg` (`None`: outside a message): it animates
/// as "Animate stickers" says (always, while hovered, never).
fn message_sticker<'a>(
    app: &'a App,
    s: &model::Sticker,
    size: f32,
    msg: Option<model::MessageId>,
) -> El<'a> {
    let p = app.theme.palette;
    if app.sticker_animates(msg)
        && let Some(a) = s
            .image_url(&app.cfg.cdn_url)
            .and_then(|url| app.media_anim(&url))
    {
        return message_anim(app, a, size, size)
            .content_fit(iced::ContentFit::Contain)
            .into();
    }
    if let Some(handle) = s
        .image_url(&app.cfg.cdn_url)
        .and_then(|url| app.image(&url))
    {
        return iced::widget::image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(iced::ContentFit::Contain)
            .into();
    }
    container(
        column![
            icon(Icon::Sticker, size / 4.0, p.text_muted),
            text(s.name.clone())
                .size(12)
                .color(p.text_muted)
                .align_x(Alignment::Center),
        ]
        .spacing(4)
        .align_x(Alignment::Center),
    )
    .width(size)
    .height(size)
    .padding(8)
    .center_x(size)
    .center_y(size)
    .style(theme::rounded_bg(p.embed_bg, 8.0))
    .into()
}

/// A message in the "Compact" message display: time, name and text on one
/// line, no avatar; continuation messages show only their (faint) time.
fn compact_line<'a>(
    app: &'a App,
    c: &'a Channel,
    m: &'a model::Message,
    grouped: bool,
    body: iced::widget::Column<'a, Message>,
    preview: Option<&model::ReplyPreview>,
) -> El<'a> {
    let p = app.theme.palette;
    let t = &app.theme.metrics;
    let time = text(format_time(m.timestamp_ms()))
        .size(t.font_xs - 1.0)
        .color(if grouped {
            Color {
                a: 0.0,
                ..p.text_muted
            }
        } else {
            p.text_muted
        });
    let time = container(time)
        .width(COMPACT_TIME_WIDTH)
        .padding(Padding::ZERO.left(16).top(3));
    let row: El<'a> = if grouped {
        row![time, body].into()
    } else {
        let name_color = app
            .chat
            .author_color(m.guild_id.or(c.guild_id), m)
            .filter(|_| app.settings.local.role_colors)
            .map(theme::from_int)
            .unwrap_or(p.header_text);
        let name = cosmetics::clickable(
            cosmetics::name(
                app,
                &m.author,
                app.chat.author_name(m.guild_id.or(c.guild_id), m),
                app.chat_font(),
                INTER_MEDIUM,
                name_color,
            ),
            &m.author,
            m.guild_id.or(c.guild_id),
        );
        row![time, container(name).padding(Padding::ZERO.right(6)), body].into()
    };
    let row = container(row).padding(Padding::from([1, 0]).right(48));
    let header = preview
        .filter(|_| !grouped)
        .map(|pv| reply_header(app, c, m, pv))
        .or_else(|| command_header(app, c, m));
    match header {
        Some(header) => column![container(header).padding(Padding::ZERO.top(6)), row].into(),
        _ => container(row)
            .padding(Padding::ZERO.top(if grouped { 0 } else { 4 }))
            .into(),
    }
}

/// Time column of compact message rows.
const COMPACT_TIME_WIDTH: f32 = 72.0;

/// What replaces media Discord marked as sensitive, when the filter of
/// `channel` says so (never for your own messages).
pub(super) fn sensitive_cover<'a>(
    app: &'a App,
    message: model::MessageId,
    channel: Option<model::ChannelId>,
    own: bool,
) -> Option<El<'a>> {
    use crate::app::settings::Redaction;
    let p = app.theme.palette;
    let label = |s: &'static str| {
        container(text(s).size(app.theme.metrics.font_s).color(p.text_normal))
            .padding(Padding::from([24, 32]))
            .style(theme::rounded_bg(p.bg_elevated, app.theme.metrics.radius))
    };
    match app.redaction(channel) {
        _ if own => None,
        Redaction::Show => None,
        Redaction::Blur if app.revealed_sensitive.contains(&message) => None,
        Redaction::Blur => Some(
            button(label(tr("Sensitive content. Click to show.")))
                .padding(0)
                .on_press(Message::Ui(Ui::RevealSensitive(message)))
                .style(theme::link_button(p))
                .into(),
        ),
        Redaction::Block => Some(label(tr("Sensitive content blocked by your filters.")).into()),
    }
}

fn attachment<'a>(app: &'a App, a: &'a Attachment) -> El<'a> {
    // "Display images, videos and lolcats: when uploaded directly" off:
    // every attachment is a file card (a click opens it in the browser).
    if !app.inline_attachments() {
        return file_card(app, a);
    }
    if a.is_image() {
        let key = preview_key(a);
        // GIFs keep their chat-size animation; still images get a sharper copy.
        let zoom = Lightbox::attachment(a, app.media_anim(&key).is_some());
        return image_box(app, &key, a.width, a.height, zoom);
    }
    if let Some(clip) = Clip::from_sound(a) {
        return super::audio::inline(app, a, &clip);
    }
    if let Some(clip) = Clip::from_attachment(a) {
        return video::inline(app, &clip);
    }
    file_card(app, a)
}

fn file_card<'a>(app: &'a App, a: &'a Attachment) -> El<'a> {
    let p = app.theme.palette;
    let link_spans = vec![
        span::<Ui, Font>(a.filename.clone())
            .color(p.link)
            .font(INTER)
            .link(Ui::OpenUrl(a.url.clone())),
    ];
    let preview = app.previews.get(&a.id);
    let mut head = row![
        icon(Icon::File, 30.0, p.accent),
        column![
            rich_text(link_spans).size(16).on_link_click(Message::Ui),
            text(human_size(a.size)).size(12).color(p.text_muted),
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    if text_preview::previewable(a) {
        let label = if preview.is_some() {
            tr("Hide")
        } else {
            tr("Preview")
        };
        head = head.push(
            button(text(label).size(13).color(p.link))
                .padding(0)
                .on_press(ui(Ui::TogglePreview(Box::new(a.clone()))))
                .style(theme::link_button(p)),
        );
    }
    head = head.push(
        button(icon(Icon::Download, 24.0, p.text_secondary))
            .padding(0)
            .on_press(ui(Ui::Media(MediaUi::SaveFile(
                a.url.clone(),
                a.filename.clone(),
            ))))
            .style(theme::link_button(p)),
    );
    let mut card = column![head].spacing(8);
    let note = |line: &'a str| text(line).size(12).color(p.text_muted);
    match preview {
        None => {}
        Some(Preview::Loading) => card = card.push(note(tr("Loading…"))),
        Some(Preview::Failed(why)) => card = card.push(note(why)),
        Some(Preview::Ready {
            text: body,
            truncated,
        }) => {
            let lang = text_preview::extension(&a.filename);
            let code = markdown::code_text(p, body, Some(&lang), 13.0);
            card = card.push(
                container(code)
                    .width(Length::Fill)
                    .padding(8)
                    .clip(true)
                    .style(theme::rounded_bg(p.code_bg, 4.0)),
            );
            if *truncated {
                card = card.push(note(tr("Only the beginning is shown.")));
            }
        }
    }
    container(card)
        .width(432)
        .padding(16)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.embed_bg)),
            border: Border {
                radius: 8.0.into(),
                width: 1.0,
                color: p.border,
            },
            ..Default::default()
        })
        .into()
}

fn composer<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    if let Some(info) = c.thread
        && let Some(notice) = crate::app::threads::composer_notice(info, app.thread_rights(c))
    {
        return container(thread_closed(app, notice))
            .padding(Padding::from([0, 16]))
            .into();
    }
    // Every row keeps its slot, shown or not: a row appearing above the
    // message box must not move it in the widget tree, or the editor would
    // lose focus while typing.
    let drafts = (!app.draft.is_empty()).then(|| draft_strip(app));
    let uploads = column(
        app.uploads
            .iter()
            .filter(|u| u.channel == c.id)
            .map(|u| upload_strip(app, u)),
    );
    let slot = |row: Option<El<'a>>| row.unwrap_or_else(super::empty);
    let col = column![
        slot(reply_bar(app, c)),
        slot(drafts),
        uploads,
        slot(super::compose::plus_menu(app, c.id)),
        slot(super::compose::suggestions(app)),
        slot(super::compose::format_bar(app)),
        slot(super::compose::counter(app)),
        slot(super::compose::slowmode(app, c.id)),
        composer_bar(app, c),
    ]
    .padding(Padding::from([0, 16]));
    column![col, typing(app, c)].into()
}

/// The message box row: attach button, text, GIF / sticker / emoji buttons.
fn composer_bar<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    let p = app.theme.palette;
    let placeholder = match c.kind {
        ChannelKind::Dm | ChannelKind::GroupDm => {
            trf(tr("Message @{name}"), &[("name", &channel_title(app, c))])
        }
        _ => trf(
            tr("Message #{name}"),
            &[("name", &c.name.as_deref().unwrap_or(""))],
        ),
    };
    let tool = |i: Icon, msg: Option<Ui>| -> El<'a> {
        match msg {
            Some(m) => button(icon(i, 24.0, p.text_secondary))
                .padding(0)
                .on_press(ui(m))
                .style(theme::link_button(p))
                .into(),
            None => icon(i, 24.0, p.text_secondary),
        }
    };
    // Enter sends, Shift+Enter breaks the line; the box grows with its text
    // up to half of the window and then scrolls.
    let empty = app.composer.is_empty();
    let completing = !app.compose.suggestions.is_empty();
    let (min_h, max_h) = composer::text_height_limits(crate::app::input::window_size().height);
    let input = text_editor(app.composer.content())
        .id(composer_id())
        .placeholder(placeholder)
        .on_action(|a| Message::Ui(Ui::ComposerAction(a)))
        .key_binding(move |kp| composer::composer_binding(kp, empty, completing).map(bind))
        .size(16)
        .line_height(iced::widget::text::LineHeight::Absolute(
            composer::LINE_HEIGHT.into(),
        ))
        .font(INTER)
        .padding(Padding::from([composer::PADDING_Y, 0.0]))
        .min_height(min_h)
        .max_height(max_h)
        .style(theme::editor(p, p.composer_bg))
        .highlight_with::<super::compose_preview::Preview>(
            (),
            if app.settings.local.markdown_preview {
                super::compose_preview::format
            } else {
                super::compose_preview::plain
            },
        );
    // Tools are centred on the first line and stay level with the last
    // line of a tall box.
    let tools_end = |e: El<'a>| -> El<'a> {
        container(e)
            .padding(
                Padding::ZERO.bottom(composer::PADDING_Y + (composer::LINE_HEIGHT - 24.0) / 2.0),
            )
            .into()
    };
    container(
        row![
            tools_end(tool(
                Icon::Plus,
                Some(crate::app::compose::ComposeUi::TogglePlus.into())
            )),
            input,
            tools_end(tool(Icon::Gif, Some(Ui::OpenGifPicker))),
            tools_end(tool(Icon::Sticker, Some(Ui::OpenStickerPicker))),
            tools_end(tool(
                Icon::Smile,
                Some(Ui::OpenEmojiPicker(PickerTarget::Composer))
            ))
        ]
        .spacing(16)
        .align_y(Alignment::End),
    )
    // The 1 px keeps the editor from painting over the border.
    .padding(Padding::from([if p.flat() { 1 } else { 0 }, 16]))
    .style(move |_| container::Style {
        background: Some(Background::Color(p.composer_bg)),
        border: Border {
            radius: 8.0.into(),
            width: if p.flat() { 1.0 } else { 0.0 },
            color: p.border,
        },
        ..Default::default()
    })
    .into()
}

/// "Replying to Name   @ ON  x" bar attached to the top of the composer.
fn reply_bar<'a>(app: &'a App, c: &Channel) -> Option<El<'a>> {
    let p = app.theme.palette;
    let r = app.reply.as_ref().filter(|r| r.channel == c.id)?;
    let mine = Some(r.author.id) == app.chat.me_id();
    let mut row_ = row![
        text(tr("Replying to ")).size(14).color(p.text_secondary),
        container(emoji_text(
            app.chat.display_name(c.guild_id, &r.author),
            14.0,
            p.text_primary,
            INTER_SEMIBOLD,
            false
        ))
        .width(Length::Fill),
    ]
    .align_y(Alignment::Center)
    .spacing(0);
    if !mine {
        // "@ ON" / "@ OFF": whether the reply pings the author.
        let label = if r.mention { tr("ON") } else { tr("OFF") };
        let toggle = button(
            row![
                text("@").size(14).font(INTER_BOLD).color(if r.mention {
                    p.accent
                } else {
                    p.text_muted
                }),
                text(label).size(12).font(INTER_BOLD).color(if r.mention {
                    p.accent
                } else {
                    p.text_muted
                }),
            ]
            .spacing(3)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([2, 6]))
        .on_press(ui(Ui::ToggleReplyMention))
        .style(theme::icon_button(p));
        row_ = row_.push(toggle);
    }
    row_ = row_.push(
        button(icon(Icon::X, 18.0, p.text_secondary))
            .padding(Padding::from([0, 4]))
            .on_press(ui(Ui::CancelReply))
            .style(theme::icon_button(p)),
    );
    Some(
        container(row_)
            .padding(Padding::from([8, 12]))
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(p.surface)),
                border: Border {
                    radius: iced::border::Radius::default().top(8.0),
                    ..Default::default()
                },
                ..Default::default()
            })
            .into(),
    )
}

/// Files waiting to be sent: thumbnail or file icon, name, size, remove.
fn draft_strip<'a>(app: &'a App) -> El<'a> {
    let p = app.theme.palette;
    let mut r = row![].spacing(12);
    for (i, a) in app.draft.iter().enumerate() {
        let thumb: El<'a> = match app.image(&a.key()) {
            Some(h) if a.is_image => iced::widget::image(h.clone())
                .width(96)
                .height(96)
                .border_radius(4.0)
                .into(),
            _ => container(icon(
                if a.is_image { Icon::Image } else { Icon::File },
                40.0,
                p.accent,
            ))
            .center(96)
            .into(),
        };
        let remove = button(icon(Icon::Trash, 16.0, p.danger))
            .padding(4)
            .on_press(ui(Ui::RemoveAttachment(i)))
            .style(theme::icon_button(p));
        let options = button(icon(Icon::Pencil, 16.0, p.text_secondary))
            .padding(4)
            .on_press(ui(crate::app::compose::ComposeUi::OpenFile(i).into()))
            .style(theme::icon_button(p));
        r = r.push(
            container(
                column![
                    container(thumb).center_x(Length::Fill),
                    row![
                        text(a.file.name.clone())
                            .size(12)
                            .color(p.text_normal)
                            .wrapping(text::Wrapping::None)
                            .width(Length::Fill),
                        options,
                        remove,
                    ]
                    .align_y(Alignment::Center),
                    text(human_size(a.file.size)).size(11).color(p.text_muted),
                ]
                .spacing(2),
            )
            .width(128)
            .padding(8)
            .clip(true)
            .style(theme::rounded_bg(p.surface, 6.0)),
        );
    }
    container(scrollable(r).direction(scrollable::Direction::Horizontal(
        scrollable::Scrollbar::new().width(4).scroller_width(4),
    )))
    .padding(Padding::from([8, 12]))
    .width(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(p.surface)),
        border: Border {
            radius: iced::border::Radius::default().top(8.0),
            ..Default::default()
        },
        ..Default::default()
    })
    .into()
}

fn upload_strip<'a>(app: &'a App, u: &'a crate::app::upload::ActiveUpload) -> El<'a> {
    let p = app.theme.palette;
    container(
        row![
            icon(Icon::File, 20.0, p.accent),
            column![
                text(trf(tr("Uploading {name}"), &[("name", &u.label)]))
                    .size(13)
                    .color(p.text_normal)
                    .wrapping(text::Wrapping::None),
                progress_bar(0.0..=1.0, u.fraction())
                    .girth(4)
                    .style(move |_| progress_bar::Style {
                        background: Background::Color(p.bg_app),
                        bar: Background::Color(p.accent),
                        border: Border {
                            radius: 2.0.into(),
                            ..Default::default()
                        },
                    }),
            ]
            .spacing(4)
            .width(Length::Fill),
            text(format!("{:.0}%", u.fraction() * 100.0))
                .size(12)
                .color(p.text_muted),
            button(icon(Icon::X, 16.0, p.text_secondary))
                .padding(4)
                .on_press(ui(Ui::CancelUpload(u.id)))
                .style(theme::icon_button(p)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([8, 12]))
    .width(Length::Fill)
    .style(theme::bg(p.surface))
    .into()
}

fn typing<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    let p = app.theme.palette;
    let names = app.chat.typing_names(c.id, now_ms());
    let mut spans: Vec<iced::widget::text::Span<'a, Ui, Font>> = Vec::new();
    let bold = |s: String| span(s).font(INTER_BOLD).color(p.text_normal).size(12);
    let reg = |s: &str| span(s.to_owned()).font(INTER).color(p.text_normal).size(12);
    // Whole sentences with `{a}`, `{b}`, `{c}` name slots (translators may
    // reorder them); the slots become bold spans.
    let template = match names.len() {
        1 => Some(tr("{a} is typing…")),
        2 => Some(tr("{a} and {b} are typing…")),
        3 => Some(tr("{a}, {b} and {c} are typing…")),
        _ => None,
    };
    match template {
        Some(template) => {
            let mut rest = template;
            while let Some(open) = rest.find('{') {
                let Some(len) = rest[open..].find('}') else {
                    break;
                };
                spans.push(reg(&rest[..open]));
                let slot = match &rest[open + 1..open + len] {
                    "a" => 0,
                    "b" => 1,
                    _ => 2,
                };
                if let Some(name) = names.get(slot) {
                    spans.push(bold(name.clone()));
                }
                rest = &rest[open + len + 1..];
            }
            spans.push(reg(rest));
        }
        None if names.len() > 3 => spans.push(reg(tr("Several people are typing…"))),
        None => {}
    }
    let content: El<'a> = if spans.is_empty() {
        Space::new().into()
    } else {
        row![
            text("•••").size(12).font(INTER_BOLD).color(p.text_normal),
            rich_text(spans).size(12)
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    };
    container(content)
        .height(24)
        .padding(Padding::from([0, 16]).left(24))
        .align_y(Alignment::Center)
        .into()
}

/// Actions on the open thread under the header: join / leave, archive,
/// lock, rename, delete. Rename and delete confirm inside the bar.
fn thread_bar<'a>(app: &'a App, c: &'a Channel) -> Option<El<'a>> {
    use crate::app::threads::ThreadUi as T;
    let info = c.thread?;
    let p = app.theme.palette;
    let r = app.thread_rights(c);
    let ts = &app.threads;
    let label = |s: &'static str| text(s).size(13).font(INTER_SEMIBOLD).color(p.header_text);
    let act = |s: &'static str, m: T| -> El<'a> {
        button(label(s))
            .padding(Padding::from([4, 10]))
            .on_press(ui(Ui::Thread(m)))
            .style(theme::menu_item(p, false))
            .into()
    };
    let mut bar = row![icon(Icon::MessageSquareText, 16.0, p.text_muted)]
        .spacing(8)
        .align_y(Alignment::Center);
    if let Some((_, name)) = ts.rename.as_ref().filter(|(id, _)| *id == c.id) {
        bar = bar
            .push(
                text_input(tr("Thread name"), name)
                    .on_input(|s| Message::Ui(Ui::Thread(T::RenameInput(s))))
                    .on_submit(Message::Ui(Ui::Thread(T::RenameSubmit)))
                    .size(14)
                    .font(INTER)
                    .padding(Padding::from([2, 6]))
                    .width(260)
                    .style(theme::input(p, p.bg_app)),
            )
            .push(act(tr("Save"), T::RenameSubmit))
            .push(act(tr("Cancel"), T::RenameCancel));
    } else if ts.confirm_delete == Some(c.id) {
        bar = bar
            .push(label(tr("Delete this thread?")))
            .push(act(tr("Delete"), T::DeleteConfirm(c.id)))
            .push(act(tr("Cancel"), T::DeleteCancel));
    } else {
        if info.archived {
            bar = bar.push(label(tr("This thread is archived.")));
        }
        if info.locked {
            bar = bar.push(icon(Icon::Lock, 14.0, p.text_muted));
        }
        bar = bar.push(Space::new().width(Length::Fill));
        if info.joined {
            bar = bar.push(act(tr("Leave Thread"), T::Leave(c.id)));
        } else if !info.archived {
            bar = bar.push(act(tr("Join Thread"), T::Join(c.id)));
        }
        if r.manage {
            bar = bar.push(act(
                if info.archived {
                    tr("Unarchive")
                } else {
                    tr("Archive")
                },
                T::Archive(c.id, !info.archived),
            ));
            bar = bar.push(act(tr("Rename"), T::RenameStart(c.id)));
            bar = bar.push(act(tr("Delete Thread"), T::DeleteAsk(c.id)));
        }
        if r.lock {
            bar = bar.push(act(
                if info.locked {
                    tr("Unlock")
                } else {
                    tr("Lock")
                },
                T::Lock(c.id, !info.locked),
            ));
        }
    }
    Some(
        container(bar.width(Length::Fill))
            .width(Length::Fill)
            .padding(Padding::from([4, 16]))
            .style(theme::bg(p.surface))
            .into(),
    )
}

/// Replaces the message box of a thread that takes no messages.
fn thread_closed<'a>(app: &App, notice: String) -> El<'a> {
    let p = app.theme.palette;
    container(
        row![
            icon(Icon::Lock, 16.0, p.text_muted),
            text(notice).size(14).color(p.text_muted)
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([14, 16]))
    .width(Length::Fill)
    .style(theme::rounded_bg(p.bg_elevated, 8.0))
    .into()
}

/// The age-restricted notice that stands in for the messages until the
/// user continues (the official client asks the same, once per channel).
fn age_gate<'a>(app: &'a App, c: &'a Channel) -> El<'a> {
    let p = app.theme.palette;
    let root = c
        .thread
        .and(c.parent_id)
        .and_then(|id| app.chat.channels.get(&id))
        .unwrap_or(c);
    let name = root.name.clone().unwrap_or_default();
    container(
        column![
            icon(Icon::Lock, 48.0, p.text_muted),
            text(trf(tr("#{name} is age-restricted"), &[("name", &name)]))
                .size(20)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
            text(tr(
                "This channel may contain content that is not suitable for everyone. Continue only if you are of legal age."
            ))
            .size(14)
            .color(p.text_secondary),
            button(text(tr("Continue")).size(14).font(INTER_SEMIBOLD))
                .padding(Padding::from([8, 24]))
                .on_press(ui(Ui::Thread(
                    crate::app::threads::ThreadUi::AgeContinue(c.id)
                )))
                .style(theme::primary_button(p)),
        ]
        .spacing(12)
        .align_x(Alignment::Center)
        .max_width(420),
    )
    .center(Length::Fill)
    .into()
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use iced::advanced::layout::Limits;
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::Tree;
    use iced::{Pixels, Size};

    fn height_of(mut el: El<'_>) -> f32 {
        let renderer = futures::executor::block_on(<iced::Renderer as Headless>::new(
            INTER,
            Pixels(16.0),
            Some("tiny-skia"),
        ))
        .expect("tiny-skia renderer");
        let mut tree = Tree::new(el.as_widget());
        el.as_widget_mut()
            .layout(
                &mut tree,
                &renderer,
                &Limits::new(Size::ZERO, Size::new(800.0, 5000.0)),
            )
            .size()
            .height
    }

    fn app_and_channel() -> (App, Channel) {
        let app = App::boot(crate::config::Config::for_tests()).0;
        let c = app
            .chat
            .channels
            .get(&crate::mock::CH_GENERAL)
            .cloned()
            .expect("mock channel");
        (app, c)
    }

    #[test]
    fn empty_composer_is_one_official_line_tall() {
        let (app, c) = app_and_channel();
        assert!(app.composer.is_empty());
        // 22 px line + 11 px above and below, like the official client;
        // it used to be 68 px (min height + padding counted twice).
        let h = height_of(composer_bar(&app, &c));
        assert!((h - 44.0).abs() < 0.5, "composer height {h}");
    }

    #[test]
    fn composer_grows_one_line_at_a_time() {
        let (mut app, c) = app_and_channel();
        app.composer.set_text("one\ntwo");
        let two = height_of(composer_bar(&app, &c));
        assert!((two - 66.0).abs() < 0.5, "two lines: {two}");
        app.composer.set_text("one\ntwo\nthree");
        let three = height_of(composer_bar(&app, &c));
        assert!((three - 88.0).abs() < 0.5, "three lines: {three}");
    }

    #[test]
    fn composer_limits_exclude_the_padding() {
        let (min, max) = composer::text_height_limits(800.0);
        assert_eq!(min, composer::LINE_HEIGHT);
        assert_eq!(max + 2.0 * composer::PADDING_Y, 400.0);
        // Tiny windows still get one line.
        assert!(composer::text_height_limits(10.0).1 >= composer::LINE_HEIGHT);
    }
}
