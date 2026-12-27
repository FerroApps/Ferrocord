//! Popups drawn over the main view: message context menu, emoji, GIF and
//! sticker pickers, delete confirmation and the status menu.

use crate::i18n::{tr, trf};
use iced::widget::{
    Space, button, column, container, image, mouse_area, opaque, row, rule, scrollable, text,
    text_input,
};
use iced::{Alignment, Color, Length, Padding, Point, Size};

use super::emoji_font::emoji_text;
use super::icons::{Icon, icon};
use super::theme::{self, INTER, INTER_MEDIUM, INTER_SEMIBOLD};
use super::{El, avatar, ui};
use crate::app::actions::OpenPicker;
use crate::app::emoji::{self, PickerTarget, Section};
use crate::app::message_actions::{MsgUi, can_forward, is_regular, links, message_gif};
use crate::app::nitro::Usable;
use crate::app::{App, Message, Ui, emoji_url, input};
use crate::net::model::*;

/// Wide enough for the longest Spanish label ("Copiar enlace del mensaje")
/// on one line, so the height estimate below stays exact.
const MENU_W: f32 = 260.0;
/// Space kept free around the message menu.
const MENU_MARGIN: f32 = 16.0;
const PICKER_W: f32 = 408.0;
const PICKER_SIDEBAR_W: f32 = 44.0;
const PICKER_H: f32 = 400.0;
const COLUMNS: usize = 9;

/// Number of popup slots [`layers`] always returns.
pub const SLOTS: usize = 10;

/// The popup layers, bottom to top, always exactly [`SLOTS`] long: a closed
/// popup is an empty placeholder so the widget tree keeps its shape (see
/// `ui::view`).
pub fn layers(app: &App) -> Vec<El<'_>> {
    let window = input::window_size();
    let status = if app.status_menu {
        let size = Size::new(240.0, 188.0);
        let at = Point::new(
            8.0,
            window.height
                - app.theme.metrics.user_panel_height
                - app.theme.metrics.user_card_margin
                - size.height
                - 8.0,
        );
        popup_layer(app, status_menu(app), at, Ui::ToggleStatusMenu)
    } else {
        super::empty()
    };
    let menu = match &app.menu {
        Some(mn) => {
            let h = menu_height(app, mn.message).min(window.height - MENU_MARGIN);
            let at = input::clamp_popup(mn.at, Size::new(MENU_W, h), window);
            popup_layer(app, context_menu(app, mn.message), at, Ui::CloseMenu)
        }
        None => super::empty(),
    };
    let picker = match &app.emoji_picker {
        Some(open) => {
            let at = picker_position(open, window);
            popup_layer(app, emoji_picker(app, open), at, Ui::CloseEmojiPicker)
        }
        None => super::empty(),
    };
    let gif = match &app.gif_picker {
        Some(gp) => {
            let size = Size::new(GIF_PICKER_W, GIF_PICKER_H);
            // Above and to the left of the composer button, like the emoji one.
            let at = input::clamp_popup(
                Point::new(gp.at.x - size.width + 16.0, gp.at.y - size.height - 12.0),
                size,
                window,
            );
            popup_layer(app, gif_picker(app, gp), at, Ui::CloseGifPicker)
        }
        None => super::empty(),
    };
    let sticker = match &app.sticker_picker {
        Some(sp) => {
            let size = Size::new(STICKER_PICKER_W, STICKER_PICKER_H);
            // Above and to the left of the composer button, like the emoji one.
            let at = input::clamp_popup(
                Point::new(sp.at.x - size.width + 16.0, sp.at.y - size.height - 12.0),
                size,
                window,
            );
            popup_layer(app, sticker_picker(app, sp), at, Ui::CloseStickerPicker)
        }
        None => super::empty(),
    };
    let delete = match app.pending_delete {
        Some((c, m)) => delete_dialog(app, c, m),
        None => super::empty(),
    };
    let popover = match app.panels.open {
        Some(kind) => {
            let size = super::popovers::size_of(app, kind);
            let at = super::popovers::position(app, kind, size);
            // The backdrop starts under the header so its buttons stay
            // clickable (switching from one popover to another).
            popup_layer_from(
                app,
                super::popovers::view(app, kind),
                at,
                Ui::ClosePopover,
                super::popovers::top_of(app, kind),
            )
        }
        None => super::empty(),
    };
    let rail_menu = match super::rail::menu(app) {
        Some((card, at)) => popup_layer(app, card, at, Ui::CloseRailMenu),
        None => super::empty(),
    };
    let ctx = match super::context_menu::view(app) {
        Some((card, at)) => popup_layer(app, card, at, Ui::ContextClose),
        None => super::empty(),
    };
    let profile = match super::profile::popout(app) {
        Some((card, at)) => popup_layer(app, card, at, Ui::CloseProfile),
        None => super::empty(),
    };
    vec![
        status, menu, picker, gif, sticker, delete, popover, rail_menu, ctx, profile,
    ]
}

const GIF_PICKER_W: f32 = crate::app::gif_anim::PICKER_W;
const GIF_PICKER_H: f32 = 440.0;

fn gif_picker<'a>(app: &'a App, gp: &'a crate::app::gifs::GifPicker) -> El<'a> {
    use crate::app::gifs::GifPage;
    let p = app.theme.palette;
    let search = text_input(tr("Search Tenor"), &gp.query)
        .id(iced::widget::Id::new("gif-search"))
        .on_input(|s| Message::Ui(Ui::GifQuery(s)))
        .size(14)
        .font(INTER)
        .padding(Padding::from([8, 10]))
        .style(theme::input(p, p.bg_app));
    let page = if gp.searching() { None } else { Some(gp.page) };
    // A page of the home screen has a back arrow, like the official picker.
    let header: El<'a> = match page {
        Some(GifPage::Favorites | GifPage::Trending) => row![
            button(icon(Icon::ArrowLeft, 20.0, p.text_secondary))
                .padding(6)
                .on_press(ui(Ui::GifPage(GifPage::Home)))
                .style(theme::icon_button(p)),
            search,
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into(),
        _ => search.into(),
    };
    let title = match page {
        None => Some(tr("Search results")),
        Some(GifPage::Home) => None,
        Some(GifPage::Favorites) => Some(tr("Favorites")),
        Some(GifPage::Trending) => Some(tr("Trending GIFs")),
    };

    use crate::app::gif_anim::{GAP, GRID_ID, TILE_W, masonry};
    let tile_w = TILE_W;
    // Scrolling reaches `update` only when the tiles near the view change.
    let tiles = std::rc::Rc::new(masonry(&app.picker_grid(), TILE_W, GAP));
    let before = app.gif_anims.scroll_y;
    let scroll = |content: El<'a>| -> El<'a> {
        let tiles = tiles.clone();
        super::smooth_scroll::smooth(
            scrollable(container(content).padding(Padding::from([0, 8])))
                .id(iced::widget::Id::new(GRID_ID))
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .on_scroll_maybe(move |v| {
                    let y = v.absolute_offset().y;
                    crate::app::scroll_notify::gifs_changed(&tiles, before, y)
                        .then_some(Message::Ui(Ui::GifScrolled(y)))
                })
                .style(theme::thin_scrollbar(p, false))
                .height(Length::Fill),
        )
        .into()
    };
    let favorites = app.gif_favorites.items();
    let body: El<'a> = match page {
        Some(GifPage::Home) => {
            let fav_bg = favorites.first().and_then(|g| app.gif_thumb(&g.url));
            let trend_bg = gp.results.first().and_then(|g| app.gif_thumb(&g.url));
            let tiles = row![
                gif_home_tile(
                    app,
                    tile_w,
                    fav_bg,
                    Icon::Star,
                    tr("Favorites"),
                    GifPage::Favorites
                ),
                gif_home_tile(
                    app,
                    tile_w,
                    trend_bg,
                    Icon::Gif,
                    tr("Trending GIFs"),
                    GifPage::Trending
                ),
            ]
            .spacing(GAP);
            let mut home = column![tiles].spacing(GAP);
            for pair in gp.categories.chunks(2) {
                let mut line = row![].spacing(GAP);
                for name in pair {
                    line = line.push(term_button(app, name, Length::Fixed(tile_w)));
                }
                home = home.push(line);
            }
            scroll(home.into())
        }
        Some(GifPage::Favorites) if favorites.is_empty() => notice(
            p,
            if app.gif_favorites.list.is_none() {
                tr("Loading…")
            } else {
                tr("Click the star on a GIF to save it here.")
            },
        ),
        Some(GifPage::Favorites) => scroll(gif_grid(app, &favorites, tile_w, GAP)),
        _ if gp.loading && gp.results.is_empty() => notice(p, tr("Loading…")),
        _ if gp.error.is_some() => notice(p, gp.error.as_deref().unwrap_or_default()),
        _ if gp.results.is_empty() => notice(p, tr("No GIFs found")),
        _ => scroll(gif_grid(app, &gp.results, tile_w, GAP)),
    };
    let title: El<'a> = match title {
        Some(t) => container(
            text(t.to_uppercase())
                .size(12)
                .font(INTER_SEMIBOLD)
                .color(p.text_muted),
        )
        .padding(Padding::from([0, 12]).bottom(4))
        .into(),
        None => Space::new().into(),
    };
    // Related searches, under the box while searching.
    let related: El<'a> = if gp.searching() && !gp.suggestions.is_empty() {
        let mut line = row![].spacing(4);
        for term in &gp.suggestions {
            line = line.push(term_button(app, term, Length::Shrink));
        }
        scrollable(container(line).padding(Padding::from([0, 8])))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::new().width(0).scroller_width(0),
            ))
            .into()
    } else {
        Space::new().into()
    };
    container(column![container(header).padding(8), related, title, body].spacing(4))
        .width(GIF_PICKER_W)
        .height(GIF_PICKER_H)
        .style(theme::popup(p))
        .into()
}

/// A category or related search: clicking it searches for it.
fn term_button<'a>(app: &'a App, term: &'a str, width: Length) -> El<'a> {
    let p = app.theme.palette;
    button(text(term).size(13).font(INTER_MEDIUM))
        .width(width)
        .padding(Padding::from([6, 10]))
        .on_press(ui(Ui::GifQuery(term.to_owned())))
        .style(theme::secondary_button(p))
        .into()
}

/// A home-screen tile: the newest GIF of the page as a dimmed background
/// with the page name on top.
fn gif_home_tile<'a>(
    app: &'a App,
    w: f32,
    bg: Option<&'a iced::widget::image::Handle>,
    glyph: Icon,
    label: &'static str,
    page: crate::app::gifs::GifPage,
) -> El<'a> {
    let p = app.theme.palette;
    const H: f32 = 110.0;
    let back: El<'a> = match bg {
        Some(h) => image(h.clone())
            .width(w)
            .height(H)
            .content_fit(iced::ContentFit::Cover)
            .into(),
        None => Space::new().width(w).height(H).into(),
    };
    let face = container(
        row![
            icon(glyph, 18.0, theme::video_fg()),
            text(label)
                .size(16)
                .font(INTER_SEMIBOLD)
                .color(theme::video_fg()),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .center_x(w)
    .center_y(H)
    .style(theme::rounded_bg(theme::gif_tile_scrim(), 4.0));
    button(iced::widget::stack![back, face])
        .padding(0)
        .on_press(ui(Ui::GifPage(page)))
        .style(theme::icon_button(p))
        .into()
}

/// Two columns of GIFs, each going to the shorter one (masonry), each with
/// a star that saves or unsaves it.
fn gif_grid<'a>(app: &'a App, gifs: &[Gif], tile_w: f32, gap: f32) -> El<'a> {
    let p = app.theme.palette;
    let mut cols: [Vec<El<'a>>; 2] = [Vec::new(), Vec::new()];
    let tiles = crate::app::gif_anim::masonry(gifs, tile_w, gap);
    for (g, t) in gifs.iter().zip(tiles) {
        let h = t.h;
        // The animation once decoded (frames made in `update`, played by
        // the widget itself), the still until then.
        let anim = app.gif_anim(&g.url);
        let face: El<'a> = match (anim, app.gif_thumb(&g.url)) {
            (Some(a), _) => super::anim_image::anim_image(
                a.clone(),
                app.anim.epoch,
                app.picker_playing(&g.url),
                tile_w,
                h,
            )
            .content_fit(iced::ContentFit::Cover)
            .into(),
            (None, Some(handle)) => image(handle.clone())
                .width(tile_w)
                .height(h)
                .content_fit(iced::ContentFit::Cover)
                .into(),
            (None, None) => container(icon(Icon::Image, 24.0, p.text_muted))
                .center_x(tile_w)
                .center_y(h)
                .style(theme::rounded_bg(p.bg_app, 4.0))
                .into(),
        };
        // Hover plays the tile when GIF autoplay is off.
        let tile = iced::widget::mouse_area(
            button(face)
                .padding(0)
                .on_press(ui(Ui::PickGif(g.url.clone())))
                .style(theme::icon_button(p)),
        )
        .on_enter(ui(Ui::GifHoverEnter(g.url.clone())))
        .on_exit(ui(Ui::GifHoverLeave(g.url.clone())));
        let saved = app.gif_favorites.contains(&g.url);
        let star = button(icon(
            if saved { Icon::StarFilled } else { Icon::Star },
            18.0,
            if saved {
                theme::gif_star_saved(p)
            } else {
                theme::video_fg()
            },
        ))
        .padding(5)
        .on_press(ui(Ui::ToggleGifFavorite(Box::new(g.clone()))))
        .style(theme::gif_star(p));
        let cell = iced::widget::stack![
            tile,
            container(star)
                .width(tile_w)
                .align_x(iced::alignment::Horizontal::Right)
                .padding(4),
        ];
        cols[t.col].push(cell.into());
    }
    let [left, right] = cols;
    row![
        iced::widget::Column::with_children(left)
            .spacing(gap)
            .width(tile_w),
        iced::widget::Column::with_children(right)
            .spacing(gap)
            .width(tile_w),
    ]
    .spacing(gap)
    .into()
}

fn notice<'a>(p: theme::Palette, msg: &str) -> El<'a> {
    container(text(msg.to_owned()).size(14).color(p.text_muted))
        .padding(24)
        .center_x(Length::Fill)
        .into()
}

const STICKER_PICKER_W: f32 = 424.0;
const STICKER_PICKER_H: f32 = 440.0;
const STICKER_COLUMNS: usize = 4;

fn sticker_picker<'a>(app: &'a App, sp: &'a crate::app::stickers::StickerPicker) -> El<'a> {
    let p = app.theme.palette;
    let search = text_input(tr("Find the perfect sticker"), &sp.query)
        .id(iced::widget::Id::new("sticker-search"))
        .on_input(|s| Message::Ui(Ui::StickerQuery(s)))
        .size(14)
        .font(INTER)
        .padding(Padding::from([8, 10]))
        .style(theme::input(p, p.bg_app));
    let current = app
        .open_channel()
        .and_then(|c| app.chat.channels.get(&c))
        .and_then(|c| c.guild_id);
    let sections = crate::app::stickers::sections(&app.chat.guilds, current, &sp.query);
    let access = app.nitro_access();
    // Each cell: the sticker plus 4px of button padding on both sides.
    let cell = (STICKER_PICKER_W - 16.0 - 8.0) / STICKER_COLUMNS as f32 - 8.0;
    let mut list = column![].spacing(8).padding(Padding::from([0, 8]));
    let sticker_cell = |g: &crate::net::model::Guild, s: &crate::net::model::Sticker| -> El<'a> {
        let face = super::chat::sticker(app, s, cell);
        // Nitro-locked here: a lock badge, like the official picker.
        let face: El<'a> = if access.sticker(g, s).locked() {
            iced::widget::stack![
                face,
                container(
                    container(icon(Icon::Lock, 12.0, p.text_normal))
                        .padding(4)
                        .style(theme::popup(p))
                )
                .align_right(cell)
                .align_bottom(cell),
            ]
            .into()
        } else {
            face
        };
        iced::widget::mouse_area(
            button(face)
                .padding(4)
                .on_press(ui(Ui::PickSticker(s.id)))
                .style(theme::icon_button(p)),
        )
        .on_right_press(ui(
            crate::app::compose::ComposeUi::FavoriteSticker(s.id).into()
        ))
        .into()
    };
    let starred: Vec<_> = if sp.query.trim().is_empty() {
        app.favorites
            .stickers
            .iter()
            .filter_map(|id| {
                crate::app::stickers::find_with_guild(
                    &app.chat.guilds,
                    crate::net::model::Snowflake(*id),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    if !starred.is_empty() {
        let mut grid = column![].spacing(4);
        for chunk in starred.chunks(STICKER_COLUMNS) {
            let mut line = row![].spacing(4);
            for (g, s) in chunk {
                line = line.push(sticker_cell(g, s));
            }
            grid = grid.push(line);
        }
        list = list.push(
            text(tr("Favorites").to_uppercase())
                .size(12)
                .font(INTER_SEMIBOLD)
                .color(p.text_muted),
        );
        list = list.push(grid);
    }
    for (g, stickers) in &sections {
        list = list.push(
            text(g.name.to_uppercase())
                .size(12)
                .font(INTER_SEMIBOLD)
                .color(p.text_muted),
        );
        let mut grid = column![].spacing(4);
        for chunk in stickers.chunks(STICKER_COLUMNS) {
            let mut line = row![].spacing(4);
            for s in chunk {
                line = line.push(sticker_cell(g, s));
            }
            grid = grid.push(line);
        }
        list = list.push(grid);
    }
    let body: El<'a> = if sections.is_empty() {
        let msg = if sp.query.trim().is_empty() {
            tr("None of your servers have stickers yet.")
        } else {
            tr("No stickers found")
        };
        container(text(msg).size(14).color(p.text_muted))
            .padding(24)
            .center_x(Length::Fill)
            .into()
    } else {
        super::smooth_scroll::smooth(
            scrollable(list)
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .style(theme::thin_scrollbar(p, false))
                .height(Length::Fill),
        )
        .into()
    };
    // Last child, so opening it keeps the list's scroll state.
    let footer: El<'a> = match sp
        .locked
        .and_then(|id| crate::app::stickers::find(&app.chat.guilds, id))
    {
        Some(s) => {
            let (why, send): (&str, El<'a>) = if s.format == StickerFormat::Lottie {
                (
                    tr(
                        "Stickers from other servers need Nitro, and animated vector (Lottie) stickers cannot be sent as an image.",
                    ),
                    Space::new().into(),
                )
            } else {
                (
                    tr(
                        "Stickers from other servers need Nitro here. You can send it as an image instead.",
                    ),
                    button(text(tr("Send as image")).size(14).font(INTER_MEDIUM))
                        .padding(Padding::from([6, 12]))
                        .on_press(ui(Ui::SendLockedAsImage))
                        .style(theme::primary_button(p))
                        .into(),
                )
            };
            lock_footer(
                app,
                super::chat::sticker(app, s, 40.0),
                s.name.clone(),
                why,
                send,
            )
        }
        None => Space::new().into(),
    };
    container(column![container(search).padding(8), body, footer].spacing(4))
        .width(STICKER_PICKER_W)
        .height(STICKER_PICKER_H)
        .style(theme::popup(p))
        .into()
}

fn picker_position(open: &OpenPicker, window: Size) -> Point {
    let size = Size::new(PICKER_W, PICKER_H);
    let at = match open.picker.target {
        // Opened from the composer: above and to the left of the button.
        PickerTarget::Composer => Point::new(
            open.at.x - size.width + 16.0,
            open.at.y - size.height - 12.0,
        ),
        // Opened from a message toolbar: below-left of the button.
        PickerTarget::Reaction { .. } => {
            Point::new(open.at.x - size.width + 16.0, open.at.y + 16.0)
        }
    };
    input::clamp_popup(at, size, window)
}

/// A click-away backdrop plus the popup at `at`.
pub(crate) fn popup_layer<'a>(app: &'a App, card: El<'a>, at: Point, close: Ui) -> El<'a> {
    popup_layer_from(app, card, at, close, 0.0)
}

/// Like [`popup_layer`], but the backdrop leaves the top `top` pixels
/// (the channel header) alone.
fn popup_layer_from<'a>(app: &'a App, card: El<'a>, at: Point, close: Ui, top: f32) -> El<'a> {
    let _ = app;
    // `Idle` makes the layers below see a "levitating" cursor while the
    // popup is open: no row under the backdrop reacts to hover. Without it
    // the message row under the pointer toggled its hover toolbar every
    // time the pointer crossed the menu's edge (the menu opens exactly at
    // the pointer), which showed as flicker.
    let backdrop = container(
        mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(ui(close.clone()))
            .on_right_press(ui(close))
            .interaction(iced::mouse::Interaction::Idle),
    )
    .padding(Padding::ZERO.top(top))
    .width(Length::Fill)
    .height(Length::Fill);
    let positioned = container(opaque(card))
        .padding(Padding::ZERO.top(at.y).left(at.x))
        .width(Length::Fill)
        .height(Length::Fill);
    iced::widget::stack![backdrop, positioned].into()
}

/// Height of a quick-reaction tile row and of a separator, for the estimate
/// of the menu's height (the popup is placed before it is laid out).
const QUICK_H: f32 = 36.0;
const ROW_H: f32 = 32.0;
const SEP_H: f32 = 7.0;
const MENU_GAP: f32 = 2.0;
const MENU_PAD: f32 = 8.0;

fn menu_height(app: &App, m: MessageId) -> f32 {
    let entries = menu_entries(app, m);
    let heights: f32 = entries
        .iter()
        .map(|e| match e {
            Entry::Quick => QUICK_H,
            Entry::Sep => SEP_H,
            Entry::Row { .. } => ROW_H,
        })
        .sum();
    heights + MENU_GAP * entries.len().saturating_sub(1) as f32 + 2.0 * MENU_PAD
}

/// A line of the message menu.
enum Entry {
    /// The row of frequent reactions on top.
    Quick,
    Sep,
    Row {
        icon: Option<Icon>,
        label: String,
        action: Box<crate::app::Message>,
        danger: bool,
        /// Opens something further (a chevron on the right).
        more: bool,
    },
}

struct Item {
    /// Which block of the menu it belongs to; blocks are set apart by a
    /// line, in Discord's order: reactions / reply and forward / copy, pin,
    /// mark... / dangerous ones.
    group: u8,
    icon: Icon,
    label: &'static str,
    action: Ui,
    danger: bool,
    more: bool,
}

const G_REACT: u8 = 0;
const G_REPLY: u8 = 1;
const G_COPY: u8 = 2;
const G_DANGER: u8 = 3;

impl Item {
    fn new(group: u8, icon: Icon, label: &'static str, action: Ui) -> Self {
        Self {
            group,
            icon,
            label,
            action,
            danger: false,
            more: false,
        }
    }

    fn danger(group: u8, icon: Icon, label: &'static str, action: Ui) -> Self {
        Self {
            danger: true,
            ..Self::new(group, icon, label, action)
        }
    }
}

fn menu_items(app: &App, m: MessageId) -> Vec<Item> {
    let Some(c) = app.open_channel() else {
        return vec![];
    };
    let Some(msg) = app.chat.message(c, m) else {
        return vec![];
    };
    let mine = Some(msg.author.id) == app.chat.me_id();
    let mut v = vec![Item {
        more: true,
        ..Item::new(
            G_REACT,
            Icon::SmilePlus,
            tr("Add Reaction"),
            Ui::OpenEmojiPicker(PickerTarget::Reaction {
                channel: c,
                message: m,
            }),
        )
    }];
    if !msg.reactions.is_empty() {
        v.push(Item::new(
            G_REACT,
            Icon::Smile,
            tr("Reactions"),
            Ui::OpenReactors(m, None),
        ));
    }
    if mine && matches!(msg.kind, 0 | 19) {
        v.push(Item::new(
            G_REPLY,
            Icon::Pencil,
            tr("Edit Message"),
            Ui::StartEdit(m),
        ));
    }
    v.push(Item::new(
        G_REPLY,
        Icon::Reply,
        tr("Reply"),
        Ui::StartReply(m),
    ));
    let regular = is_regular(msg);
    if can_forward(msg) {
        v.push(Item::new(
            G_REPLY,
            Icon::Forward,
            tr("Forward"),
            MsgUi::OpenForward(m).into(),
        ));
    }
    if app.can_start_thread(c, msg) {
        v.push(Item::new(
            G_REPLY,
            Icon::MessagesSquare,
            tr("Create Thread"),
            MsgUi::OpenThread(m).into(),
        ));
    }
    if app.can_publish(c, msg) {
        v.push(Item::new(
            G_REPLY,
            Icon::Megaphone,
            tr("Publish"),
            MsgUi::Publish(m).into(),
        ));
    }
    if !msg.content.is_empty() {
        v.push(Item::new(
            G_COPY,
            Icon::Copy,
            tr("Copy Text"),
            Ui::CopyText(m),
        ));
        v.push(Item::new(
            G_COPY,
            Icon::MessageSquareText,
            tr("Select Text"),
            Ui::Select(crate::app::text_select::SelectUi::Open(m)),
        ));
    }
    if regular && app.chat.can_pin(c) {
        v.push(Item::new(
            G_COPY,
            Icon::Pin,
            tr("Pin Message"),
            MsgUi::Pin(m).into(),
        ));
    }
    if regular {
        v.push(Item::new(
            G_COPY,
            Icon::Mail,
            tr("Mark Unread"),
            MsgUi::MarkUnread(m).into(),
        ));
    }
    v.push(Item::new(
        G_COPY,
        Icon::Link,
        tr("Copy Message Link"),
        Ui::CopyLink(m),
    ));
    if regular && !msg.content.is_empty() {
        let speaking = app.msg.speaking.as_ref().is_some_and(|(s, _)| *s == m);
        v.push(Item::new(
            G_COPY,
            if speaking {
                Icon::VolumeX
            } else {
                Icon::Volume2
            },
            if speaking {
                tr("Stop Speaking")
            } else {
                tr("Speak Message")
            },
            if speaking {
                MsgUi::StopSpeaking.into()
            } else {
                MsgUi::Speak(m).into()
            },
        ));
    }
    if let Some(gif) = message_gif(msg) {
        let saved = app.gif_favorites.contains(&gif.url);
        v.push(Item::new(
            G_COPY,
            if saved { Icon::StarFilled } else { Icon::Star },
            if saved {
                tr("Remove GIF from Favorites")
            } else {
                tr("Add GIF to Favorites")
            },
            MsgUi::FavoriteGif(Box::new(gif)).into(),
        ));
    }
    if let Some(s) = msg.stickers.first()
        && crate::app::stickers::find(&app.chat.guilds, s.id).is_some()
    {
        let saved = app.favorites.stickers.contains(&s.id.0);
        v.push(Item::new(
            G_COPY,
            if saved { Icon::StarFilled } else { Icon::Star },
            if saved {
                tr("Remove Sticker from Favorites")
            } else {
                tr("Add Sticker to Favorites")
            },
            crate::app::compose::ComposeUi::FavoriteSticker(s.id).into(),
        ));
    }
    let custom = crate::app::emoji::used_in(&msg.content)
        .into_iter()
        .find(|e| {
            e.id.is_some_and(|id| crate::app::emoji::find_custom(&app.chat.guilds, id).is_some())
        });
    if let Some(e) = custom {
        let saved = app.favorites.emoji.contains(&e);
        v.push(Item::new(
            G_COPY,
            if saved { Icon::StarFilled } else { Icon::Star },
            if saved {
                tr("Remove Emoji from Favorites")
            } else {
                tr("Add Emoji to Favorites")
            },
            crate::app::compose::ComposeUi::FavoriteEmoji(e).into(),
        ));
    }
    if app.developer_mode() {
        v.push(Item::new(
            G_COPY,
            Icon::Copy,
            tr("Copy Message ID"),
            Ui::CopyToClipboard(m.to_string()),
        ));
    }
    if !msg.reactions.is_empty() && app.chat.can_moderate_reactions(c) {
        v.push(Item::danger(
            G_DANGER,
            Icon::X,
            tr("Remove All Reactions"),
            MsgUi::ClearReactions(m).into(),
        ));
    }
    if mine {
        v.push(Item::danger(
            G_DANGER,
            Icon::Trash,
            tr("Delete Message"),
            Ui::DeleteClicked(m),
        ));
    }
    v
}

/// The whole menu, top to bottom: the frequent reactions, then the blocks
/// of [`menu_items`] (plus the message's links and the plugins' actions in
/// the copy block) with a separator between blocks.
fn menu_entries(app: &App, m: MessageId) -> Vec<Entry> {
    let mut groups: [Vec<Entry>; 4] = Default::default();
    for it in menu_items(app, m) {
        groups[usize::from(it.group)].push(Entry::Row {
            icon: Some(it.icon),
            label: it.label.to_owned(),
            action: Box::new(ui(it.action)),
            danger: it.danger,
            more: it.more,
        });
    }
    for (i, label, action) in link_entries(app, m) {
        groups[usize::from(G_COPY)].push(Entry::Row {
            icon: Some(i),
            label,
            action: Box::new(ui(action)),
            danger: false,
            more: false,
        });
    }
    // Plugin actions (labels from their manifests), after the built-ins.
    for (label, action) in super::plugins::menu_entries(app, m) {
        groups[usize::from(G_COPY)].push(Entry::Row {
            icon: None,
            label,
            action: Box::new(action),
            danger: false,
            more: false,
        });
    }
    let mut out = Vec::new();
    if quick_row(app, m).is_some() {
        out.push(Entry::Quick);
    }
    let mut first = out.is_empty();
    for g in groups.into_iter().filter(|g| !g.is_empty()) {
        if !first {
            out.push(Entry::Sep);
        }
        first = false;
        out.extend(g);
    }
    out
}

/// The quick reactions at the top of the message menu: four tiles that share
/// the width.
fn quick_row(app: &App, m: MessageId) -> Option<El<'_>> {
    let msg = app.chat.message(app.open_channel()?, m)?;
    if !is_regular(msg) {
        return None;
    }
    let buttons = super::chat::quick_buttons(app, emoji::MENU_REACTIONS, None, |e| {
        MsgUi::React(m, e).into()
    });
    (!buttons.is_empty()).then(|| {
        buttons
            .into_iter()
            .fold(row![].spacing(4), |r, b| r.push(b))
            .into()
    })
}

/// "Copy Link" / "Open Link" for the links written in the message. The text
/// widget does not say which one was right-clicked, so each has its rows.
fn link_entries(app: &App, m: MessageId) -> Vec<(Icon, String, Ui)> {
    let Some(msg) = app.open_channel().and_then(|c| app.chat.message(c, m)) else {
        return vec![];
    };
    let found = links(&app.parsed_markdown(m, &msg.content));
    let several = found.len() > 1;
    let mut out = Vec::new();
    for l in found {
        let label = |plain: &str, with_host: &str| {
            if several {
                trf(with_host, &[("host", &l.host())])
            } else {
                plain.to_owned()
            }
        };
        out.push((
            Icon::Copy,
            label(tr("Copy Link"), tr("Copy Link ({host})")),
            MsgUi::CopyUrl(l.url.clone()).into(),
        ));
        out.push((
            Icon::ExternalLink,
            label(tr("Open Link"), tr("Open Link ({host})")),
            MsgUi::OpenLink {
                url: l.url.clone(),
                masked: l.masked,
            }
            .into(),
        ));
    }
    out
}

fn context_menu(app: &App, m: MessageId) -> El<'_> {
    let p = app.theme.palette;
    let mut col = column![].spacing(MENU_GAP).padding(MENU_PAD);
    for e in menu_entries(app, m) {
        match e {
            Entry::Quick => {
                if let Some(q) = quick_row(app, m) {
                    col = col.push(q);
                }
            }
            Entry::Sep => {
                col = col.push(
                    container(rule::horizontal(1).style(move |_| rule::Style {
                        color: p.border,
                        radius: 0.0.into(),
                        fill_mode: rule::FillMode::Full,
                        snap: true,
                    }))
                    .padding(Padding::from([3, 4])),
                );
            }
            Entry::Row {
                icon: i,
                label,
                action,
                danger,
                more,
            } => {
                let fg = if danger { p.danger } else { p.text_secondary };
                let mut line = row![].spacing(10).align_y(Alignment::Center);
                line = line.push(match i {
                    Some(i) => icon(i, 18.0, fg),
                    None => Space::new().width(18).into(),
                });
                line = line.push(
                    text(label)
                        .size(14)
                        .font(INTER_MEDIUM)
                        .width(Length::Fill)
                        .wrapping(text::Wrapping::None),
                );
                if more {
                    line = line.push(icon(Icon::ChevronRight, 16.0, p.text_muted));
                }
                col = col.push(
                    button(line)
                        .padding(Padding::from([6, 8]))
                        .width(Length::Fill)
                        .on_press(*action)
                        .style(theme::menu_item(p, danger)),
                );
            }
        }
    }
    // Taller than the window (many links or plugin entries): scroll instead
    // of running off the screen, so the last rows (Delete) stay reachable.
    let max_h = input::window_size().height - MENU_MARGIN;
    let body: El<'_> = if menu_height(app, m) > max_h {
        container(
            scrollable(col.width(Length::Fill))
                .width(Length::Fill)
                .style(theme::thin_scrollbar(p, false))
                .height(Length::Fill),
        )
        .height(max_h)
        .into()
    } else {
        col.into()
    };
    container(body).width(MENU_W).style(theme::popup(p)).into()
}

fn status_menu(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let mut col = column![].spacing(2).padding(8);
    for s in [
        Presence::Online,
        Presence::Idle,
        Presence::Dnd,
        Presence::Offline,
    ] {
        let dot = container(Space::new())
            .width(10)
            .height(10)
            .style(theme::rounded_bg(theme::presence_color(&p, s), 5.0));
        let mut r = row![
            dot,
            text(s.label())
                .size(14)
                .font(INTER_MEDIUM)
                .width(Length::Fill)
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if app.chat.my_status == s {
            r = r.push(icon(Icon::Check, 16.0, p.text_secondary));
        }
        col = col.push(
            button(r)
                .padding(Padding::from([8, 10]))
                .width(Length::Fill)
                .on_press(ui(Ui::SetStatus(s)))
                .style(theme::menu_item(p, false)),
        );
    }
    container(col).width(240).style(theme::popup(p)).into()
}

fn emoji_picker<'a>(app: &'a App, open: &'a OpenPicker) -> El<'a> {
    let p = app.theme.palette;
    let pk = &open.picker;
    let access = app.nitro_access();

    let search = text_input(tr("Find the perfect emoji"), &pk.query)
        .id(iced::widget::Id::new("emoji-search"))
        .on_input(|s| Message::Ui(Ui::EmojiQuery(s)))
        .size(14)
        .font(INTER)
        .padding(Padding::from([8, 10]))
        .style(theme::input(p, p.bg_app));

    // Sidebar, like the official picker: the servers with emoji (the open
    // one first), then the Unicode categories.
    let tab = |label: El<'a>, section: Section| -> El<'a> {
        let active = pk.section == section && pk.query.is_empty();
        button(container(label).center(32))
            .padding(0)
            .on_press(ui(Ui::EmojiSection(section)))
            .style(move |t, s| {
                let mut st = theme::icon_button(p)(t, s);
                if active {
                    st.background = Some(iced::Background::Color(p.bg_selected));
                }
                st
            })
            .into()
    };
    let servers = emoji::server_sections(&app.chat.guilds, &access);
    let mut side = column![].spacing(2).align_x(Alignment::Center);
    if !app.recent_emoji.is_empty() {
        side = side.push(tab(
            icon(Icon::Clock, 18.0, p.text_secondary),
            Section::Recent,
        ));
    }
    if !app.favorites.emoji.is_empty() {
        side = side.push(tab(
            icon(Icon::Star, 18.0, p.text_secondary),
            Section::Favorites,
        ));
    }
    for g in &servers {
        let face: El<'a> = match app.guild_icon(g) {
            Some(h) => image(h.clone())
                .width(24)
                .height(24)
                .border_radius(12.0)
                .into(),
            None => text(
                g.acronym()
                    .chars()
                    .next()
                    .map(String::from)
                    .unwrap_or_default(),
            )
            .size(14)
            .font(INTER_SEMIBOLD)
            .color(p.text_secondary)
            .into(),
        };
        side = side.push(tab(face, Section::Server(g.id)));
    }
    if !servers.is_empty() {
        side = side.push(container(Space::new().width(20).height(1)).style(theme::bg(p.border)));
    }
    const FACES: [&str; 9] = [
        "\u{1F600}",
        "\u{270B}",
        "\u{1F43B}",
        "\u{1F354}",
        "\u{26BD}",
        "\u{1F697}",
        "\u{1F4A1}",
        "\u{2764}",
        "\u{1F3C1}",
    ];
    for (i, face) in FACES.iter().enumerate() {
        side = side.push(tab(
            emoji_text(*face, 18.0, p.text_normal, INTER, false),
            Section::Unicode(i),
        ));
    }
    let sidebar = container(super::smooth_scroll::smooth(
        scrollable(container(side).padding(Padding::from([0, 4])))
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new().width(0).scroller_width(0),
            ))
            .height(Length::Fill),
    ))
    .width(PICKER_SIDEBAR_W)
    .height(Length::Fill)
    .style(theme::bg(p.bg_app));

    // Grid.
    let custom_face = |ce: &CustomEmoji, usable: Usable| -> El<'a> {
        match app.image(&emoji_url(&app.cfg.cdn_url, ce.id)) {
            // Locked emoji are greyed out, as in the official picker.
            Some(h) => image(h.clone())
                .width(28)
                .height(28)
                .opacity(if usable.locked() { 0.35_f32 } else { 1.0_f32 })
                .into(),
            None => text(":").size(14).color(p.text_muted).into(),
        }
    };
    let mut cells: Vec<El<'a>> = Vec::new();
    let listed = match pk.section {
        Section::Recent => emoji::recent_shown(&app.recent_emoji, &app.chat.guilds, &access),
        Section::Favorites => app.favorites.shown(&app.chat.guilds, &access),
        _ => Vec::new(),
    };
    if pk.query.is_empty() {
        for item in listed {
            cells.push(match item {
                emoji::RecentItem::Unicode(s) => emoji_button(
                    p,
                    emoji_text(s, 24.0, p.text_normal, INTER, false),
                    Emoji::unicode(s),
                ),
                emoji::RecentItem::Custom(_, ce, usable) => {
                    emoji_button(p, custom_face(ce, usable), Emoji::custom(ce))
                }
            });
        }
    }
    for (_, ce, usable) in emoji::shown_custom(pk, &app.chat.guilds, &access) {
        cells.push(emoji_button(p, custom_face(ce, usable), Emoji::custom(ce)));
    }
    let unicode: Vec<&'static emojis::Emoji> = if !pk.query.is_empty() {
        emoji::search(&pk.query)
    } else if let Section::Unicode(i) = pk.section {
        emoji::category(i)
    } else {
        vec![]
    };
    for e in unicode {
        let e = emoji::toned(e, app.skin_tone);
        cells.push(emoji_button(
            p,
            emoji_text(e.as_str(), 24.0, p.text_normal, INTER, false),
            Emoji::unicode(e.as_str()),
        ));
    }
    let empty = cells.is_empty();
    let mut grid = column![].spacing(2);
    let mut line = row![].spacing(2);
    let mut n = 0;
    for c in cells {
        line = line.push(c);
        n += 1;
        if n == COLUMNS {
            grid = grid.push(line);
            line = row![].spacing(2);
            n = 0;
        }
    }
    if n > 0 {
        grid = grid.push(line);
    }
    if empty {
        grid = grid.push(
            container(text(tr("No emoji found")).size(14).color(p.text_muted))
                .padding(24)
                .center_x(Length::Fill),
        );
    }
    let title = if !pk.query.is_empty() {
        tr("Search results").to_owned()
    } else {
        match pk.section {
            Section::Recent => tr("Recently Used").to_owned(),
            Section::Favorites => tr("Favorites").to_owned(),
            Section::Server(id) => app
                .chat
                .guild(id)
                .map(|g| g.name.clone())
                .unwrap_or_default(),
            Section::Unicode(i) => emoji::category_name(i).to_owned(),
        }
    };
    let main = column![
        container(
            text(title.to_uppercase())
                .size(12)
                .font(INTER_SEMIBOLD)
                .color(p.text_muted)
        )
        .padding(Padding::from([4, 8]).bottom(4)),
        super::smooth_scroll::smooth(
            scrollable(container(grid).padding(Padding::from([0, 4])))
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(4).scroller_width(4),
                ))
                .style(theme::thin_scrollbar(p, false))
                .height(Length::Fill)
        ),
    ]
    .spacing(4)
    .width(Length::Fill);

    // The Nitro lock footer stays the last child, so opening it never
    // rebuilds the scrollables above (`ui::view` tree-shape rule).
    let footer: El<'a> = match &pk.locked {
        Some(e) => emoji_lock_footer(app, e, pk.target),
        None => Space::new().into(),
    };
    container(
        column![
            row![
                search,
                button(emoji_text(
                    emoji::tone_sample(app.skin_tone),
                    20.0,
                    p.text_normal,
                    INTER,
                    false
                ))
                .padding(4)
                .on_press(ui(crate::app::compose::ComposeUi::CycleSkinTone.into()))
                .style(theme::icon_button(p)),
            ]
            .spacing(4)
            .padding(8)
            .align_y(Alignment::Center),
            row![sidebar, main].spacing(4).height(Length::Fill),
            footer,
        ]
        .spacing(4),
    )
    .width(PICKER_W)
    .height(PICKER_H)
    .style(theme::popup(p))
    .into()
}

/// Footer shown when a Nitro-locked emoji was picked: why, and (from the
/// composer) the explicit "Send as image".
fn emoji_lock_footer<'a>(app: &'a App, e: &Emoji, target: PickerTarget) -> El<'a> {
    let p = app.theme.palette;
    let face: El<'a> = match e
        .id
        .and_then(|id| app.image(&emoji_url(&app.cfg.cdn_url, id)))
    {
        Some(h) => image(h.clone()).width(32).height(32).into(),
        None => icon(Icon::Lock, 20.0, p.text_muted),
    };
    let here = app.nitro_access().here;
    let same_server =
        e.id.and_then(|id| emoji::find_custom(&app.chat.guilds, id))
            .is_some_and(|(g, _)| Some(g.id) == here);
    let why = match (target, e.animated && same_server) {
        (PickerTarget::Reaction { .. }, _) => tr("Reacting with this emoji here needs Nitro."),
        (PickerTarget::Composer, true) => {
            tr("Animated emoji need Nitro. You can send it as an image instead.")
        }
        (PickerTarget::Composer, false) => {
            tr("Emoji from other servers need Nitro here. You can send it as an image instead.")
        }
    };
    let send: El<'a> = if target == PickerTarget::Composer {
        button(text(tr("Send as image")).size(14).font(INTER_MEDIUM))
            .padding(Padding::from([6, 12]))
            .on_press(ui(Ui::SendLockedAsImage))
            .style(theme::primary_button(p))
            .into()
    } else {
        Space::new().into()
    };
    lock_footer(app, face, format!(":{}:", e.name), why, send)
}

fn lock_footer<'a>(app: &'a App, face: El<'a>, name: String, why: &'a str, send: El<'a>) -> El<'a> {
    let p = app.theme.palette;
    container(
        row![
            container(face).center(40),
            column![
                row![
                    icon(Icon::Lock, 12.0, p.text_muted),
                    text(name)
                        .size(14)
                        .font(INTER_SEMIBOLD)
                        .color(p.header_text),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
                text(why).size(12).color(p.text_secondary),
            ]
            .spacing(2)
            .width(Length::Fill),
            send,
            button(icon(Icon::X, 14.0, p.text_muted))
                .padding(4)
                .on_press(ui(Ui::DismissLocked))
                .style(theme::icon_button(p)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(8)
    .width(Length::Fill)
    .style(theme::bg(p.bg_app))
    .into()
}

fn emoji_button<'a>(p: theme::Palette, face: El<'a>, emoji: Emoji) -> El<'a> {
    let star = crate::app::compose::ComposeUi::FavoriteEmoji(emoji.clone());
    iced::widget::mouse_area(
        button(container(face).center(34))
            .padding(0)
            .on_press(ui(Ui::PickEmoji(emoji)))
            .style(theme::icon_button(p)),
    )
    .on_right_press(ui(star.into()))
    .into()
}

/// "Delete Message" confirmation with a preview of the message.
fn delete_dialog(app: &App, c: ChannelId, m: MessageId) -> El<'_> {
    let p = app.theme.palette;
    let preview: El<'_> = match app.chat.message(c, m) {
        Some(msg) => container(
            row![
                avatar(app, &msg.author, 40.0),
                column![
                    text(
                        app.chat
                            .author_name(
                                msg.guild_id.or_else(|| app
                                    .chat
                                    .channels
                                    .get(&c)
                                    .and_then(|ch| ch.guild_id)),
                                msg
                            )
                            .to_owned()
                    )
                    .size(15)
                    .font(INTER_MEDIUM)
                    .color(p.header_text),
                    text(truncate_chars(&msg.content.replace('\n', " "), 140))
                        .size(14)
                        .color(p.text_normal),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(12),
        )
        .padding(12)
        .width(Length::Fill)
        .style(move |_| container::Style {
            border: iced::Border {
                radius: 6.0.into(),
                width: 1.0,
                color: p.border,
            },
            ..Default::default()
        })
        .into(),
        None => Space::new().into(),
    };
    let card = container(
        column![
            text(tr("Delete Message"))
                .size(20)
                .font(INTER_SEMIBOLD)
                .color(p.header_text),
            text(tr("Are you sure you want to delete this message?"))
                .size(14)
                .color(p.text_secondary),
            preview,
            text(tr("PROTIP: You can hold down shift when clicking delete message to bypass this confirmation entirely."))
                .size(12)
                .color(p.text_muted),
            row![
                Space::new().width(Length::Fill),
                button(text(tr("Cancel")).size(14).color(p.text_normal))
                    .padding(Padding::from([8, 16]))
                    .on_press(ui(Ui::CancelDelete))
                    .style(theme::icon_button(p)),
                button(text(tr("Delete")).size(14).color(p.accent_text))
                    .padding(Padding::from([8, 20]))
                    .on_press(ui(Ui::ConfirmDelete))
                    .style(move |_, status| {
                        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                        button::Style {
                            background: Some(iced::Background::Color(if hovered {
                                Color { r: p.danger.r * 0.85, g: p.danger.g * 0.85, b: p.danger.b * 0.85, a: 1.0 }
                            } else {
                                p.danger
                            })),
                            text_color: p.accent_text,
                            border: iced::Border { radius: 4.0.into(), ..Default::default() },
                            ..Default::default()
                        }
                    }),
            ]
            .spacing(8),
        ]
        .spacing(12),
    )
    .width(440)
    .padding(16)
    .style(theme::rounded_bg(p.bg_panel, 8.0));
    opaque(
        mouse_area(
            container(opaque(card))
                .center(Length::Fill)
                .style(theme::bg(Color {
                    a: 0.7,
                    ..Color::BLACK
                })),
        )
        .on_press(ui(Ui::CancelDelete)),
    )
}

#[cfg(test)]
mod dev_mode_tests {
    use super::*;
    use crate::net::user_settings::{Synced, Value};

    fn labels(app: &App) -> Vec<String> {
        let m = app
            .open_channel()
            .and_then(|c| app.chat.messages.get(&c))
            .and_then(|w| w.messages.back())
            .map(|m| m.id)
            .unwrap();
        let mut out: Vec<String> = menu_items(app, m)
            .into_iter()
            .map(|i| i.label.to_owned())
            .collect();
        let user = app.chat.me_id().unwrap();
        for r in super::super::context_menu::user_rows_for_tests(app, user) {
            if let super::super::context_menu::Row::Item { label, .. } = r {
                out.push(label);
            }
        }
        out
    }

    #[test]
    fn developer_mode_adds_copy_id_items() {
        let mut app = App::boot(crate::config::Config::for_tests()).0;
        let off = labels(&app);
        assert!(!off.iter().any(|l| l.contains("ID")), "{off:?}");
        let _ = app.update(crate::app::Message::Ui(Ui::Settings(
            crate::app::settings::SettingsUi::Set(Synced::DeveloperMode, Value::Bool(true)),
        )));
        let on = labels(&app);
        assert!(on.contains(&"Copy Message ID".to_owned()), "{on:?}");
        assert!(on.contains(&"Copy User ID".to_owned()), "{on:?}");
    }
}
