//! The profile card: the popout opened from names and avatars, and the
//! right-hand panel of a 1:1 DM. Banner or accent colour, theme-colour
//! gradient, avatar with decoration, styled name and server tag, badges,
//! activity / custom status, bio, member-since dates, roles and mutual
//! servers / friends, plus the profile-effect overlay on the popout.

use crate::i18n::{tr, trf};
use chrono::{DateTime, Local};
use iced::widget::image::Handle;
use iced::widget::{Space, column, container, image, row, scrollable, text};
use iced::{Alignment, Background, Border, Color, Gradient, Length, Padding, Point, Radians, Size};

use super::cosmetics::{self, Placed};
use super::theme::{self, INTER_BOLD, INTER_MEDIUM, INTER_SEMIBOLD};
use super::{El, with_presence};
use crate::app::App;
use crate::app::cosmetics::{EffectImage, Phase};
use crate::app::profile::CARD_W;
use crate::net::cosmetics::{self as cos, Activity, ActivityKind, Profile, elapsed_label};
use crate::net::model::*;

/// Banners are 17:6 (600x212 and 340x120 on the official card).
fn banner_height(width: f32) -> f32 {
    (width * 6.0 / 17.0).round()
}
const AVATAR: f32 = 80.0;
const OVERLAP: f32 = 40.0;
const RADIUS: f32 = 8.0;
const BADGE: f32 = 22.0;

/// The popout card and where to put it, when one is open.
pub fn popout(app: &App) -> Option<(El<'_>, Point)> {
    let (po, profile) = app.open_profile()?;
    let user = known_user(app, po.user, profile);
    let data = Card::of(app, user, profile, po.guild);
    let card = card(app, &data, CARD_W, true);
    Some((card, po.at))
}

/// Width of the 1:1 DM profile panel, margin included.
pub const PANEL_W: f32 = 296.0;
/// Gap between the DM profile card and the window edges / header.
const PANEL_MARGIN: f32 = 8.0;
/// Corner radius of the DM profile card.
const CARD_RADIUS: f32 = 12.0;

/// Fill of the DM profile card (also the ring behind the avatar).
fn card_bg(p: &theme::Palette) -> Color {
    p.surface
}

/// The DM panel's profile: a rounded, bordered card with a margin around it
/// (like the official client), banner with the friend and "..." buttons,
/// "View Full Profile" pinned at the bottom.
pub fn panel<'a>(app: &'a App, u: &User) -> El<'a> {
    let p = app.theme.palette;
    let profile = app.profiles.get((u.id, None));
    let user = known_user(app, u.id, profile);
    let data = Card::of(app, user, profile, None);
    // Inside the margin and the 1 px border.
    let inner_w = PANEL_W - 2.0 * PANEL_MARGIN - 2.0;
    let scroll = super::smooth_scroll::smooth(
        scrollable(panel_body(app, &data, inner_w))
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(4).scroller_width(4),
            ))
            .style(theme::thin_scrollbar(p, false))
            .height(Length::Fill),
    );
    let full = iced::widget::button(
        text(tr("View Full Profile"))
            .size(14)
            .font(INTER_SEMIBOLD)
            .color(p.header_text)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .padding(Padding::from([8, 12]))
    .width(Length::Fill)
    .on_press(crate::app::Message::Ui(crate::app::Ui::OpenProfile {
        user: u.id,
        guild: None,
    }))
    .style(theme::secondary_button(p));
    let colors = data.theme;
    let card = container(column![scroll, container(full).padding(16)])
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(1)
        .clip(true)
        .style(move |_: &iced::Theme| container::Style {
            background: Some(match colors {
                Some((a, b)) => Background::Gradient(Gradient::Linear(
                    iced::gradient::Linear::new(Radians(std::f32::consts::PI))
                        .add_stop(0.0, darken(theme::from_int(a), 0.55))
                        .add_stop(1.0, darken(theme::from_int(b), 0.45)),
                )),
                None => Background::Color(card_bg(&p)),
            }),
            border: Border {
                radius: CARD_RADIUS.into(),
                color: p.border,
                width: 1.0,
            },
            ..container::Style::default()
        });
    container(card)
        .width(PANEL_W)
        .height(Length::Fill)
        .padding(PANEL_MARGIN)
        .style(theme::bg(p.bg_sidebar))
        .into()
}

/// A round 32 px button over the banner.
fn banner_button<'a>(app: &App, i: super::icons::Icon, msg: Option<crate::app::Message>) -> El<'a> {
    let p = app.theme.palette;
    let mut b = iced::widget::button(
        container(super::icons::icon(i, 16.0, p.header_text)).center(Length::Fill),
    )
    .width(32)
    .height(32)
    .padding(0)
    .style(theme::round_action(p));
    if let Some(m) = msg {
        b = b.on_press(m);
    }
    b.into()
}

/// Friend-state and "..." buttons for the banner corner.
fn banner_buttons<'a>(app: &App, user: &User) -> El<'a> {
    use super::icons::Icon;
    use crate::app::Ui;
    use crate::app::context::CtxTarget;
    use crate::app::friends::FriendsUi;
    let msg = crate::app::Message::Ui;
    let mut r = row![].spacing(8).align_y(Alignment::Center);
    if app.chat.me_id() != Some(user.id) {
        let rel = app.chat.relationship(user.id);
        let busy = app.friends.busy.contains(&user.id);
        let friend = match rel {
            Some(RelationshipKind::Friend) => Some(banner_button(app, Icon::Check, None)),
            Some(RelationshipKind::Outgoing) => Some(banner_button(app, Icon::Clock, None)),
            Some(RelationshipKind::Blocked) => None,
            Some(RelationshipKind::Incoming | RelationshipKind::Implicit) | None if !user.bot => {
                Some(banner_button(
                    app,
                    Icon::UserPlus,
                    (!busy).then(|| msg(Ui::Friends(FriendsUi::Add(user.id)))),
                ))
            }
            _ => None,
        };
        if let Some(b) = friend {
            r = r.push(b);
        }
    }
    r = r.push(banner_button(
        app,
        Icon::Ellipsis,
        Some(msg(Ui::ContextOpen(CtxTarget::User {
            user: user.id,
            guild: None,
        }))),
    ));
    r.into()
}

/// "1 friend in common - 2 servers in common", with small pictures.
fn mutual_line<'a>(app: &'a App, pr: &Profile) -> Option<El<'a>> {
    let p = app.theme.palette;
    let mut r = row![].spacing(6).align_y(Alignment::Center);
    let mut any = false;
    let n = pr.mutual_friends_count;
    if n > 0 {
        let mut faces = row![].spacing(2);
        for f in pr.mutual_friends.iter().take(3) {
            faces = faces.push(super::avatar_circle(app, f, 16.0, Phase::Still));
        }
        let label = if n == 1 {
            tr("1 mutual friend").to_owned()
        } else {
            trf(tr("{count} mutual friends"), &[("count", &n)])
        };
        r = r.push(faces).push(small_text(app, label));
        any = true;
    }
    let servers: Vec<_> = pr
        .mutual_guilds
        .iter()
        .filter_map(|(id, _)| app.chat.guild(*id))
        .collect();
    let m = pr.mutual_guilds.len();
    if m > 0 {
        if any {
            r = r.push(small_text(app, "\u{2022}".to_owned()));
        }
        let mut icons = row![].spacing(2);
        for g in servers.iter().take(3) {
            icons = icons.push(match app.guild_icon(g) {
                Some(h) => image(h.clone())
                    .width(16)
                    .height(16)
                    .border_radius(8.0)
                    .into(),
                None => {
                    super::initials_circle(&p, &g.name, theme::default_avatar_color(g.id.0), 16.0)
                }
            } as El<'a>);
        }
        let label = if m == 1 {
            tr("1 mutual server").to_owned()
        } else {
            trf(tr("{count} mutual servers"), &[("count", &m)])
        };
        r = r.push(icons).push(small_text(app, label));
        any = true;
    }
    any.then(|| r.wrap().vertical_spacing(4).into())
}

fn small_text<'a>(app: &App, s: String) -> El<'a> {
    text(s)
        .size(12)
        .color(app.theme.palette.text_secondary)
        .wrapping(text::Wrapping::None)
        .into()
}

/// Layout of the DM panel (see `panel`).
fn panel_body<'a>(app: &'a App, c: &Card<'_>, width: f32) -> El<'a> {
    let p = app.theme.palette;
    let (user, profile) = (&c.user, c.profile);
    let banner_h = banner_height(width);
    let banner = banner_el(app, c, width, banner_h, CARD_RADIUS - 1.0);
    let avatar = avatar_el(app, c, card_bg(&p));
    let head = iced::widget::stack![
        column![banner, Space::new().height(OVERLAP)].width(Length::Fill),
        container(avatar).padding(Padding::ZERO.top(banner_h - OVERLAP).left(16)),
        container(banner_buttons(app, user))
            .width(Length::Fill)
            .align_x(Alignment::End)
            .padding(8),
    ];

    let mut name_row = row![cosmetics::name(
        app,
        user,
        &c.name,
        20.0,
        INTER_BOLD,
        p.header_text
    )]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(tag) = cosmetics::tag_chip(app, user) {
        name_row = name_row.push(tag);
    }
    if user.bot {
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
    let mut sub = user.username.clone();
    if !c.pronouns.is_empty() {
        sub = format!("{sub} \u{2022} {}", c.pronouns);
    }
    let mut ident = column![
        name_row,
        text(sub)
            .size(14)
            .color(p.text_secondary)
            .wrapping(text::Wrapping::None)
    ]
    .spacing(2);
    if let Some(pr) = profile
        && !pr.badges.is_empty()
    {
        let mut badges = row![].spacing(6).align_y(Alignment::Center);
        for b in pr.badges.iter().take(12) {
            let icon: El<'a> = match app.badge_icon_handle(&b.icon) {
                Some(h) => image(h.clone()).width(BADGE).height(BADGE).into(),
                None => container(Space::new())
                    .width(BADGE)
                    .height(BADGE)
                    .style(theme::rounded_bg(p.bg_hover, BADGE / 2.0))
                    .into(),
            };
            badges = badges.push(icon);
        }
        ident = ident.push(container(badges).padding(Padding::ZERO.top(6)));
    }

    let mut sections = column![ident].spacing(14);
    if let Some(pr) = profile
        && let Some(line) = mutual_line(app, pr)
    {
        sections = sections.push(line);
    }
    let acts = app.chat.activities_of(user.id);
    if let Some(a) = cos::custom_status(acts) {
        sections = sections.push(custom_status(app, a));
    }
    if let Some(a) = cos::headline(acts) {
        sections = sections.push(activity(app, a));
    }
    if !c.bio.is_empty() {
        sections = sections.push(super::markdown::render(
            app,
            Snowflake(user.id.0 ^ (1 << 62)),
            &c.bio,
            p.text_normal,
            14.0,
        ));
    }
    if let Some(pr) = profile {
        sections = sections.push(section(
            app,
            tr("Member since"),
            member_since(app, user, pr, None),
        ));
        if !pr.connections.is_empty() {
            sections = sections.push(section(app, tr("CONNECTIONS"), connections(app, pr)));
        }
    } else {
        sections = sections.push(
            text(tr("Loading profile\u{2026}"))
                .size(13)
                .color(p.text_muted),
        );
    }
    column![
        head,
        container(sections).padding(Padding::from([0, 16]).top(4).bottom(16))
    ]
    .width(width)
    .into()
}

/// The freshest `User`: the profile's, else the one we know from lists.
fn known_user(app: &App, id: UserId, profile: Option<&Profile>) -> User {
    profile
        .map(|p| p.user.clone())
        .or_else(|| app.chat.users.get(&id).cloned())
        .unwrap_or_else(|| User {
            id,
            username: tr("Unknown").into(),
            ..User::default()
        })
}

/// What a profile card shows. The popout and the DM panel take it from the
/// fetched profile; the settings preview overlays what is being edited.
pub(super) struct Card<'p> {
    pub user: User,
    pub profile: Option<&'p Profile>,
    pub guild: Option<GuildId>,
    pub name: String,
    pub pronouns: String,
    pub bio: String,
    pub accent: Option<u32>,
    pub theme: Option<(u32, u32)>,
    /// Chosen pictures that are not uploaded yet.
    pub new_avatar: Option<Handle>,
    pub new_banner: Option<Handle>,
    /// Your own card in the settings: no call button, nothing mutual.
    pub preview: bool,
}

impl<'p> Card<'p> {
    fn of(app: &App, user: User, profile: Option<&'p Profile>, guild: Option<GuildId>) -> Self {
        // Inside a server the nickname is the main name (the username is
        // shown below), like the official popout.
        let name = app
            .chat
            .nick(guild, user.id)
            .or_else(|| {
                guild
                    .and(profile)
                    .and_then(|pr| pr.nick.as_deref())
                    .filter(|n| !n.is_empty())
            })
            .unwrap_or_else(|| user.display_name())
            .to_owned();
        Card {
            name,
            pronouns: profile.map(|pr| pr.pronouns.clone()).unwrap_or_default(),
            bio: profile.map(|pr| pr.bio.clone()).unwrap_or_default(),
            accent: profile.and_then(|pr| pr.accent_color).or(user.accent_color),
            theme: profile.and_then(|pr| pr.theme_colors),
            new_avatar: None,
            new_banner: None,
            preview: false,
            user,
            profile,
            guild,
        }
    }
}

/// `effects` frames the card and draws the profile effect over it.
pub(super) fn card<'a>(app: &'a App, c: &Card<'_>, width: f32, effects: bool) -> El<'a> {
    let p = app.theme.palette;
    let colors = c.theme;
    let base_bg = colors.map_or(p.bg_elevated, |(a, _)| darken(theme::from_int(a), 0.55));
    let content = body(app, c, width, base_bg);
    // The overlay slot always exists (empty when there is no effect) so the
    // tree keeps its shape while effects load.
    let overlay: El<'a> = match c.profile {
        Some(pr) if effects => effect_overlay(app, pr, width),
        _ => Space::new().into(),
    };
    let radius = if effects { RADIUS } else { 0.0 };
    let bg = move |_: &iced::Theme| container::Style {
        background: Some(match colors {
            Some((a, b)) => Background::Gradient(Gradient::Linear(
                iced::gradient::Linear::new(Radians(std::f32::consts::PI))
                    .add_stop(0.0, darken(theme::from_int(a), 0.55))
                    .add_stop(1.0, darken(theme::from_int(b), 0.45)),
            )),
            None => Background::Color(p.bg_elevated),
        }),
        border: Border {
            radius: radius.into(),
            color: p.border,
            width: if effects { 1.0 } else { 0.0 },
        },
        ..container::Style::default()
    };
    container(iced::widget::stack![content, overlay])
        .width(width)
        .clip(true)
        .style(bg)
        .into()
}

/// Mixes `c` towards black by `amount` (0 keeps it).
fn darken(c: Color, amount: f32) -> Color {
    let k = 1.0 - amount;
    Color::from_rgb(c.r * k, c.g * k, c.b * k)
}

fn body<'a>(app: &'a App, c: &Card<'_>, width: f32, ring: Color) -> El<'a> {
    let p = app.theme.palette;
    let (user, profile, guild) = (&c.user, c.profile, c.guild);

    let banner_h = banner_height(width);
    let banner = banner_el(app, c, width, banner_h, 0.0);
    let avatar = avatar_el(app, c, ring);
    let head = iced::widget::stack![
        column![banner, Space::new().height(OVERLAP)].width(Length::Fill),
        container(avatar).padding(Padding::ZERO.top(banner_h - OVERLAP).left(16)),
    ];

    // Name, username, pronouns, badges.
    let mut name_row = row![cosmetics::name(
        app,
        user,
        &c.name,
        20.0,
        INTER_BOLD,
        p.header_text
    )]
    .spacing(8)
    .align_y(Alignment::Center);
    if let Some(tag) = cosmetics::tag_chip(app, user) {
        name_row = name_row.push(tag);
    }
    if user.bot {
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
    let mut sub = user.username.clone();
    if !c.pronouns.is_empty() {
        sub = format!("{sub} \u{b7} {}", c.pronouns);
    }
    let mut ident = column![
        name_row,
        text(sub)
            .size(14)
            .color(p.text_secondary)
            .wrapping(text::Wrapping::None)
    ]
    .spacing(2);
    if let Some(pr) = profile
        && !pr.badges.is_empty()
    {
        let mut badges = row![].spacing(6).align_y(Alignment::Center);
        for b in pr.badges.iter().take(12) {
            let icon: El<'a> = match app.badge_icon_handle(&b.icon) {
                Some(h) => image(h.clone()).width(BADGE).height(BADGE).into(),
                // Neutral placeholder: no brand asset is bundled.
                None => container(Space::new())
                    .width(BADGE)
                    .height(BADGE)
                    .style(theme::rounded_bg(p.bg_hover, BADGE / 2.0))
                    .into(),
            };
            badges = badges.push(icon);
        }
        ident = ident.push(container(badges).padding(Padding::ZERO.top(6)));
    }

    // Inner panel.
    let inner_bg = Color {
        a: 0.45,
        ..p.bg_app
    };
    let mut sections = column![].spacing(14);
    let acts = app.chat.activities_of(user.id);
    if let Some(c) = cos::custom_status(acts) {
        sections = sections.push(custom_status(app, c));
    }
    if let Some(a) = cos::headline(acts) {
        sections = sections.push(activity(app, a));
    }
    if !c.bio.is_empty() {
        sections = sections.push(section(
            app,
            tr("ABOUT ME"),
            super::markdown::render(
                app,
                Snowflake(user.id.0 ^ (1 << 62)),
                &c.bio,
                p.text_normal,
                14.0,
            ),
        ));
    }
    if let Some(pr) = profile {
        sections = sections.push(section(
            app,
            tr("MEMBER SINCE"),
            member_since(app, user, pr, guild),
        ));
        if guild.is_some() && !pr.roles.is_empty() {
            sections = sections.push(section(app, tr("ROLES"), roles(app, pr, guild)));
        }
        if !pr.connections.is_empty() {
            sections = sections.push(section(app, tr("CONNECTIONS"), connections(app, pr)));
        }
        if !c.preview && (!pr.mutual_guilds.is_empty() || pr.mutual_friends_count > 0) {
            sections = sections.push(mutual(app, pr));
        }
    } else if !c.preview {
        sections = sections.push(
            text(tr("Loading profile\u{2026}"))
                .size(13)
                .color(p.text_muted),
        );
    }
    let inner = container(sections)
        .padding(12)
        .width(Length::Fill)
        .style(theme::rounded_bg(inner_bg, RADIUS));

    // "Call" for someone we have a DM with (the official popout offers a
    // voice call next to the message box).
    let mut ident_col = column![ident].spacing(12);
    if let Some(dm) = app.dm_with(user.id).filter(|_| !c.preview) {
        let in_call = app.voice.connected_channel() == Some(dm);
        ident_col = ident_col.push(
            iced::widget::button(
                row![
                    super::icons::icon(super::icons::Icon::Phone, 16.0, p.header_text),
                    text(if in_call { tr("In Call") } else { tr("Call") })
                        .size(14)
                        .font(INTER_SEMIBOLD)
                        .color(p.header_text),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([6, 12]))
            .on_press(crate::app::Message::Ui(crate::app::Ui::Voice(
                crate::app::voice::VoiceUi::StartCall(dm),
            )))
            .style(theme::icon_button(p)),
        );
    }
    column![
        head,
        container(column![ident_col, inner].spacing(12))
            .padding(Padding::from([0, 16]).top(4).bottom(16))
            .width(width),
    ]
    .width(width)
    .into()
}

/// Banner image, or the accent colour when there is none.
fn banner_el<'a>(app: &'a App, c: &Card<'_>, width: f32, banner_h: f32, top_radius: f32) -> El<'a> {
    let p = app.theme.palette;
    let profile = c.profile;
    let banner_anim = profile.and_then(|pr| app.banner_anim(pr));
    if let Some(h) = &c.new_banner {
        image(h.clone())
            .width(Length::Fill)
            .height(banner_h)
            .content_fit(iced::ContentFit::Fill)
            .border_radius(iced::border::top(top_radius))
            .into()
    } else if let Some(a) = banner_anim {
        let (epoch, playing) = app.anim_clock(Phase::Popout);
        super::anim_image::anim_image(a.clone(), epoch, playing, width, banner_h).into()
    } else {
        match profile.and_then(|pr| app.banner_frame(pr)) {
            // Same aspect as the card: no cropping is needed (tiny-skia does not
            // clip a covering image to its bounds).
            Some(h) => image(h.clone())
                .width(Length::Fill)
                .height(banner_h)
                .content_fit(iced::ContentFit::Fill)
                .border_radius(iced::border::top(top_radius))
                .into(),
            None => {
                let color = c
                    .accent
                    .or(c.theme.map(|(a, _)| a))
                    .map(theme::from_int)
                    .unwrap_or(p.accent);
                container(Space::new())
                    .width(Length::Fill)
                    .height(banner_h)
                    .style(move |_: &iced::Theme| container::Style {
                        background: Some(Background::Color(color)),
                        border: Border {
                            radius: iced::border::top(top_radius),
                            ..Border::default()
                        },
                        ..container::Style::default()
                    })
                    .into()
            }
        }
    }
}

/// Avatar with decoration and presence dot; `ring` is the colour behind it.
fn avatar_el<'a>(app: &'a App, c: &Card<'_>, ring: Color) -> El<'a> {
    let user = &c.user;
    let presence = app.chat.presence_of(user.id);
    let face: El<'a> = match &c.new_avatar {
        Some(h) => {
            let base = image(h.clone())
                .width(AVATAR)
                .height(AVATAR)
                .border_radius(AVATAR / 2.0);
            match cosmetics::decoration(app, user, AVATAR, Phase::Popout) {
                Some(d) => iced::widget::stack![base, d]
                    .width(AVATAR)
                    .height(AVATAR)
                    .into(),
                None => base.into(),
            }
        }
        None => cosmetics::avatar_decorated(app, user, AVATAR, Phase::Popout),
    };
    with_presence(app, face, AVATAR, presence, ring)
}

fn section<'a>(app: &App, title: &str, content: El<'a>) -> El<'a> {
    let p = app.theme.palette;
    column![
        text(title.to_owned())
            .size(12)
            .font(INTER_BOLD)
            .color(p.header_text),
        content
    ]
    .spacing(4)
    .into()
}

fn custom_status<'a>(app: &'a App, a: &Activity) -> El<'a> {
    let p = app.theme.palette;
    let mut r = row![].spacing(6).align_y(Alignment::Center);
    if let Some((name, id, _)) = &a.emoji {
        match id.and_then(|id| app.image(&crate::app::emoji_url(&app.cfg.cdn_url, id))) {
            Some(h) => r = r.push(image(h.clone()).width(18).height(18)),
            // A unicode emoji arrives as its glyph (the mock uses names).
            None if id.is_none() && !name.is_ascii() => {
                r = r.push(text(name.clone()).size(15));
            }
            None => {}
        }
    }
    if let Some(s) = &a.state {
        r = r.push(text(s.clone()).size(14).color(p.text_normal));
    }
    r.into()
}

fn activity<'a>(app: &'a App, a: &Activity) -> El<'a> {
    let p = app.theme.palette;
    let header = match a.kind {
        ActivityKind::Playing => tr("PLAYING A GAME").to_owned(),
        k => k.verb().to_uppercase(),
    };
    let art: El<'a> = match a
        .large_image
        .as_deref()
        .and_then(|i| app.activity_image(a, i))
    {
        Some(h) => image(h.clone()).width(56).height(56).into(),
        None => container(Space::new())
            .width(56)
            .height(56)
            .style(theme::rounded_bg(p.bg_hover, 6.0))
            .into(),
    };
    let mut info = column![
        text(a.name.clone())
            .size(14)
            .font(INTER_SEMIBOLD)
            .color(p.header_text)
            .wrapping(text::Wrapping::None)
    ]
    .spacing(1);
    for line in [&a.details, &a.state].into_iter().flatten() {
        info = info.push(
            text(line.clone())
                .size(13)
                .color(p.text_normal)
                .wrapping(text::Wrapping::None),
        );
    }
    if let Some(start) = a.start_ms {
        let now = crate::app::now_ms();
        let label = match a.end_ms {
            Some(end) => format!(
                "{} / {}",
                elapsed_label(start, now.min(end)),
                elapsed_label(start, end)
            ),
            None => format!("{} elapsed", elapsed_label(start, now)),
        };
        info = info.push(text(label).size(12).color(p.text_muted));
    }
    column![
        text(header).size(12).font(INTER_BOLD).color(p.header_text),
        row![art, info.width(Length::Fill)]
            .spacing(10)
            .align_y(Alignment::Center),
    ]
    .spacing(6)
    .into()
}

fn fmt_date(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .map(|d| super::date_short(&d.with_timezone(&Local)))
        .unwrap_or_default()
}

fn member_since<'a>(app: &'a App, user: &User, pr: &Profile, guild: Option<GuildId>) -> El<'a> {
    let p = app.theme.palette;
    let created = fmt_date(user.id.timestamp_ms() as i64);
    let mut r = row![text(created).size(14).color(p.text_normal)]
        .spacing(8)
        .align_y(Alignment::Center);
    if let (Some(g), Some(joined)) = (guild.and_then(|g| app.chat.guild(g)), &pr.joined_at)
        && let Ok(d) = DateTime::parse_from_rfc3339(joined)
    {
        r = r.push(text("\u{b7}").size(14).color(p.text_muted)).push(
            text(format!(
                "{} {}",
                ellipsize_name(&g.name),
                fmt_date(d.timestamp_millis())
            ))
            .size(14)
            .color(p.text_normal)
            .wrapping(text::Wrapping::None),
        );
    }
    r.into()
}

fn ellipsize_name(s: &str) -> String {
    super::ellipsize(s, 110.0, 14.0, false)
}

fn roles<'a>(app: &'a App, pr: &Profile, guild: Option<GuildId>) -> El<'a> {
    let p = app.theme.palette;
    let Some(g) = guild.and_then(|g| app.chat.guild(g)) else {
        return Space::new().into();
    };
    let mut chips: Vec<El<'a>> = Vec::new();
    for r in g.roles.iter().filter(|r| pr.roles.contains(&r.id)) {
        let dot = if r.color != 0 {
            theme::from_int(r.color)
        } else {
            p.text_muted
        };
        chips.push(
            container(
                row![
                    container(Space::new())
                        .width(10)
                        .height(10)
                        .style(theme::rounded_bg(dot, 5.0)),
                    text(r.name.clone())
                        .size(12)
                        .font(INTER_MEDIUM)
                        .color(p.text_normal),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([3, 8]))
            .style(theme::rounded_bg(p.bg_hover, 6.0))
            .into(),
        );
    }
    iced::widget::Row::with_children(chips)
        .spacing(4)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(4)
        .into()
}

fn mutual<'a>(app: &'a App, pr: &Profile) -> El<'a> {
    let p = app.theme.palette;
    let mut col = column![].spacing(10);
    if !pr.mutual_guilds.is_empty() {
        let mut names = row![].spacing(6).align_y(Alignment::Center);
        for (id, _) in pr.mutual_guilds.iter().take(6) {
            if let Some(g) = app.chat.guild(*id) {
                names = names.push(match app.guild_icon(g) {
                    Some(h) => image(h.clone())
                        .width(24)
                        .height(24)
                        .border_radius(12.0)
                        .into(),
                    None => super::initials_circle(
                        &p,
                        &g.name,
                        theme::default_avatar_color(g.id.0),
                        24.0,
                    ),
                } as El<'a>);
            }
        }
        col = col.push(section(
            app,
            &trf(
                tr("Mutual servers \u{2014} {count}"),
                &[("count", &pr.mutual_guilds.len())],
            )
            .to_uppercase(),
            names.into(),
        ));
    }
    if pr.mutual_friends_count > 0 {
        let mut faces = row![].spacing(6).align_y(Alignment::Center);
        for f in pr.mutual_friends.iter().take(8) {
            faces = faces.push(super::avatar_circle(app, f, 24.0, Phase::Still));
        }
        col = col.push(section(
            app,
            &trf(
                tr("Mutual friends \u{2014} {count}"),
                &[("count", &pr.mutual_friends_count)],
            )
            .to_uppercase(),
            faces.into(),
        ));
    }
    col.into()
}

/// Display name of a connection service (`kind` is Discord's key).
pub fn service_label(kind: &str) -> String {
    let known = match kind {
        "github" => "GitHub",
        "steam" => "Steam",
        "twitter" => "X",
        "youtube" => "YouTube",
        "twitch" => "Twitch",
        "spotify" => "Spotify",
        "reddit" => "Reddit",
        "xbox" => "Xbox",
        "playstation" => "PlayStation",
        "battlenet" => "Battle.net",
        "epicgames" => "Epic Games",
        "tiktok" => "TikTok",
        "bluesky" => "Bluesky",
        "mastodon" => "Mastodon",
        "instagram" => "Instagram",
        "facebook" => "Facebook",
        "domain" => "Website",
        "ebay" => "eBay",
        "leagueoflegends" => "League of Legends",
        "riotgames" => "Riot Games",
        "crunchyroll" => "Crunchyroll",
        "paypal" => "PayPal",
        "bungie" => "Bungie",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    let mut cs = kind.chars();
    match cs.next() {
        Some(c) => c.to_uppercase().chain(cs).collect(),
        None => String::new(),
    }
}

/// The linked accounts: service and account name, a check when verified.
fn connections<'a>(app: &'a App, pr: &Profile) -> El<'a> {
    let p = app.theme.palette;
    let mut col = column![].spacing(6);
    for c in &pr.connections {
        let mut line = row![
            text(service_label(&c.kind))
                .size(13)
                .font(INTER_SEMIBOLD)
                .color(p.text_secondary),
            text(c.name.clone())
                .size(14)
                .color(p.text_normal)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if c.verified {
            line = line.push(super::icons::icon(
                super::icons::Icon::Check,
                14.0,
                p.accent,
            ));
        }
        col = col.push(line);
    }
    col.into()
}

/// The profile-effect layers over the card, scaled so the effect canvas
/// spans the card width.
fn effect_overlay<'a>(app: &'a App, pr: &Profile, width: f32) -> El<'a> {
    let layers = app.effect_layers_of(pr);
    if layers.is_empty() {
        return Space::new().into();
    }
    let (cw, _ch) = app.effect_canvas(pr);
    let scale = width / cw;
    let mut stack = iced::widget::Stack::new()
        .width(Length::Fill)
        .height(Length::Fill);
    for l in layers {
        // The static fallback (reduced motion) has no size: fit the card.
        let (w, h, x, y) = if l.w == 0 {
            (width, width * 2.0, 0.0, 0.0)
        } else {
            (
                l.w as f32 * scale,
                l.h as f32 * scale,
                l.x as f32 * scale,
                l.y as f32 * scale,
            )
        };
        let face: El<'a> = match l.image {
            EffectImage::Still(handle) => image(handle.clone()).width(w).height(h).into(),
            EffectImage::Anim(a, timeline) => {
                let (epoch, playing) = app.anim_clock(Phase::Popout);
                super::anim_image::anim_image(a.clone(), epoch, playing, w, h)
                    .timeline(timeline)
                    .into()
            }
        };
        stack = stack.push(
            Placed::new(face, Size::new(w, h), Point::new(x, y))
                .slot(Length::Fill, Length::Fill)
                .clip(true),
        );
    }
    stack.into()
}

#[cfg(test)]
mod tests {
    use super::service_label;

    #[test]
    fn services_get_their_brand_name() {
        assert_eq!(service_label("github"), "GitHub");
        assert_eq!(service_label("twitter"), "X");
        // Unknown services fall back to the capitalised key.
        assert_eq!(service_label("newservice"), "Newservice");
        assert_eq!(service_label(""), "");
    }
}
