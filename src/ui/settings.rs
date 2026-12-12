//! User Settings: a floating modal over the dimmed app, like the official
//! client. A navigation column on the left (profile card, search box, icons,
//! groups, the open page's sections), the page on the right under a header
//! with its name and a round X; Esc closes it.
//!
//! Flicker rules (see `LESSONS.md`): both scrollables have fixed ids, text
//! fields are bound to `SettingsState::forms` (filled once when the screen
//! opens, never rebuilt from the account each frame), and no image handle
//! is created here.

use crate::i18n::{tr, trf};
use iced::widget::{
    Space, button, column, container, opaque, pick_list, radio, row, scrollable, slider, stack,
    text, text_editor, text_input, toggler,
};
use iced::{Alignment, Color, Length, Padding};

use super::icons::{Icon, icon};
use super::theme::{self, INTER_SEMIBOLD};
use super::{El, ui};
use crate::app::settings::{
    self as st, CHAT_FONT_SIZES, Category, Expiry, LOCALES, LocalChange, Redaction, SettingsUi,
    Spoilers, StickerAnim, ZOOM_LEVELS, anchor_id, sentence_case,
};
use crate::app::voice::VoiceUi;
use crate::app::window::TrayHost;
use crate::app::{App, Message, Ui};
use crate::net::model::Presence;
use crate::net::user_settings::{self as us, Synced, Theme, Value};
use crate::net::voice::keys::Shortcut;
use crate::tray::{autostart, protocol, shortcut};

fn su(s: SettingsUi) -> Message {
    ui(Ui::Settings(s))
}

pub fn view(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let bar = app.titlebar_height();
    let size = theme::settings_modal_size(crate::app::input::window_size(), bar);
    let nav = container(
        scrollable(sidebar(app))
            .id(st::sidebar_id())
            .style(theme::thin_scrollbar(p, false))
            .height(Length::Fill),
    )
    .width(theme::SETTINGS_NAV_W)
    .height(Length::Fill)
    .style(theme::settings_nav(p));
    let header = container(
        row![
            text(app.settings.category().label())
                .size(app.theme.metrics.font_m)
                .font(INTER_SEMIBOLD)
                .color(p.header_text)
                .width(Length::Fill),
            close_button(app),
        ]
        .align_y(Alignment::Center),
    )
    .center_y(theme::SETTINGS_HEADER_H)
    .padding(Padding::from([0, 10]).left(24));
    let page = container(
        container(page(app))
            .max_width(theme::SETTINGS_CONTENT_MAX_W)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .padding(Padding::from([20, 32]).bottom(48));
    let content = column![
        header,
        rule(app),
        scrollable(page)
            .id(st::content_id())
            .style(theme::thin_scrollbar(p, false))
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill);
    let mut columns = row![nav, vertical_rule(app), content];
    // A column of its own: it stays in sight while the fields scroll.
    if preview_beside(size.width)
        && let Some(card) = super::own_profile::preview(app)
    {
        columns = columns.push(
            container(
                scrollable(container(card).padding(Padding::from([24, 16]).bottom(48)))
                    .style(theme::thin_scrollbar(p, false))
                    .height(Length::Fill),
            )
            .height(Length::Fill),
        );
    }
    let modal = container(columns)
        .padding(1)
        .width(size.width)
        .height(size.height)
        .clip(true)
        .style(theme::settings_modal(p));
    // The scrim covers the whole window; the title bar (a later layer) stays
    // on top, and the modal sits in the room below it.
    opaque(
        container(modal)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .padding(Padding::ZERO.top(bar))
            .style(theme::bg(theme::SETTINGS_SCRIM)),
    )
}

fn modal_width(app: &App) -> f32 {
    theme::settings_modal_size(crate::app::input::window_size(), app.titlebar_height()).width
}

/// Whether a modal `modal_w` wide has room for the profile preview next to
/// the page.
fn preview_beside(modal_w: f32) -> bool {
    modal_w >= theme::SETTINGS_PREVIEW_MIN_MODAL_W
}

fn close_button(app: &App) -> El<'_> {
    let p = app.theme.palette;
    button(
        container(icon(Icon::X, 18.0, p.text_secondary))
            .center_x(32)
            .center_y(32),
    )
    .padding(0)
    .width(32)
    .height(32)
    .on_press(ui(Ui::CloseSettings))
    .style(theme::swatch(Color::TRANSPARENT, p.text_secondary, false))
    .into()
}

/// The icon of a category in the navigation column.
fn category_icon(c: Category) -> Icon {
    match c {
        Category::MyAccount => Icon::UserRound,
        Category::Profiles => Icon::IdCard,
        Category::Privacy => Icon::ShieldCheck,
        Category::AuthorizedApps => Icon::LayoutGrid,
        Category::Devices => Icon::MonitorSmartphone,
        Category::Notifications => Icon::Bell,
        Category::Status => Icon::Activity,
        Category::Appearance => Icon::Palette,
        Category::Accessibility => Icon::PersonStanding,
        Category::VoiceVideo => Icon::Mic,
        Category::Chat => Icon::MessageSquareText,
        Category::Keybinds => Icon::Keyboard,
        Category::Language => Icon::Globe,
        Category::Advanced => Icon::Settings,
        Category::Updates => Icon::Download,
        Category::Plugins => Icon::Puzzle,
    }
}

fn sidebar(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let current = app.settings.category();
    let mut col = column![profile_card(app), search_box(app)]
        .spacing(8)
        .width(Length::Fill);
    let query = app.settings.search.trim();
    let mut list = column![].spacing(2).width(Length::Fill);
    if !query.is_empty() {
        let hits = st::search(query);
        if hits.is_empty() {
            list = list.push(
                container(
                    text(tr("No results"))
                        .size(t.metrics.font_s)
                        .color(p.text_muted),
                )
                .padding(Padding::from([8, 10])),
            );
        }
        for hit in hits {
            let msg = match hit.anchor {
                Some(a) => su(SettingsUi::Jump(hit.category, a)),
                None => su(SettingsUi::Select(hit.category)),
            };
            let mut label = column![text(hit.label).size(t.metrics.font_m).color(p.text_normal)];
            if hit.anchor.is_some() {
                label = label.push(
                    text(hit.category.label())
                        .size(t.metrics.font_xs)
                        .color(p.text_muted),
                );
            }
            list = list.push(
                button(
                    row![
                        icon(category_icon(hit.category), 18.0, p.text_secondary),
                        label.spacing(1)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding(Padding::from([6, 10]))
                .on_press(msg)
                .style(theme::list_row(p, false)),
            );
        }
    } else {
        let mut last = None;
        for c in Category::ALL {
            let group = c.group();
            if last != Some(group) {
                if last.is_some() {
                    list = list.push(divider(app));
                }
                if let Some(h) = group.heading() {
                    list = list.push(
                        container(
                            text(h)
                                .size(t.metrics.font_xs)
                                .font(INTER_SEMIBOLD)
                                .color(p.text_muted),
                        )
                        .padding(Padding::from([2, 10])),
                    );
                }
                last = Some(group);
            }
            let selected = c == current;
            let tint = if selected {
                p.header_text
            } else {
                p.text_secondary
            };
            list = list.push(
                container(
                    button(
                        row![
                            icon(category_icon(c), 18.0, tint),
                            text(c.label()).size(t.metrics.font_m).color(tint),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding(Padding::from([5, 10]))
                    .on_press(su(SettingsUi::Select(c)))
                    .style(theme::list_row(p, selected)),
                )
                .id(st::nav_id(c)),
            );
            if selected {
                for a in c.sections() {
                    list = list.push(
                        button(
                            text(super::ellipsize(
                                &sentence_case(a),
                                theme::SETTINGS_NAV_W - 56.0,
                                t.metrics.font_s,
                                false,
                            ))
                            .size(t.metrics.font_s)
                            .color(p.text_secondary),
                        )
                        .width(Length::Fill)
                        .padding(Padding::from([3, 10]).left(38))
                        .on_press(su(SettingsUi::Jump(c, a)))
                        .style(theme::list_row(p, false)),
                    );
                }
            }
        }
        list = list.push(divider(app));
        list = list.push(
            button(
                row![
                    icon(Icon::LogOut, 18.0, p.danger),
                    text(tr("Log Out")).size(t.metrics.font_m).color(p.danger),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([5, 10]))
            .on_press(ui(Ui::Logout))
            .style(theme::list_row(p, false)),
        );
    }
    col = col.push(list);
    // A little more room on the right: the scrollbar's gutter would cut it.
    container(col)
        .padding(Padding::from([16, 8]).right(14))
        .into()
}

/// Avatar, name and "Edit profiles": opens the Profiles page.
fn profile_card(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let Some(me) = app.chat.me.as_ref() else {
        return Space::new().height(0).into();
    };
    let name = me
        .global_name
        .clone()
        .unwrap_or_else(|| me.username.clone());
    button(
        row![
            super::avatar(app, me, 36.0),
            column![
                text(name)
                    .size(t.metrics.font_m)
                    .font(INTER_SEMIBOLD)
                    .color(p.header_text),
                row![
                    text(tr("Edit profiles"))
                        .size(t.metrics.font_xs)
                        .color(p.text_secondary),
                    icon(Icon::Pencil, 11.0, p.text_secondary),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            ]
            .spacing(2),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([6, 8]))
    .on_press(su(SettingsUi::Select(Category::Profiles)))
    .style(theme::list_row(p, false))
    .into()
}

/// The search box that filters pages, sections and options.
fn search_box(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    container(
        row![
            text_input(tr("Search"), &app.settings.search)
                .on_input(|s| su(SettingsUi::Search(s)))
                .padding(Padding::from([6, 0]).left(8))
                .size(t.metrics.font_s)
                .style(theme::input(p, Color::TRANSPARENT))
                .width(Length::Fill),
            icon(Icon::Search, 14.0, p.text_muted),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::ZERO.right(10))
    .style(theme::settings_search(p))
    .into()
}

fn divider(app: &App) -> El<'_> {
    container(
        container(Space::new().height(1).width(Length::Fill))
            .style(theme::bg(app.theme.palette.border)),
    )
    .padding(Padding::from([6, 10]))
    .into()
}

pub(crate) fn rule(app: &App) -> El<'_> {
    container(Space::new().height(1).width(Length::Fill))
        .style(theme::bg(app.theme.palette.border))
        .into()
}

fn vertical_rule(app: &App) -> El<'_> {
    container(Space::new().width(1).height(Length::Fill))
        .style(theme::bg(app.theme.palette.border))
        .into()
}

fn page(app: &App) -> El<'_> {
    match app.settings.category() {
        Category::MyAccount => my_account(app),
        Category::Profiles => profiles(app),
        Category::Privacy => privacy(app),
        Category::AuthorizedApps => super::access::apps(app),
        Category::Devices => super::access::devices(app),
        Category::Status => status(app),
        Category::Appearance => appearance(app),
        Category::Accessibility => accessibility(app),
        Category::VoiceVideo => voice(app),
        Category::Chat => chat(app),
        Category::Notifications => notifications(app),
        Category::Keybinds => keybinds(app),
        Category::Language => language(app),
        Category::Advanced => advanced(app),
        Category::Updates => crate::update::view::page(app),
        Category::Plugins => super::plugins::page(app),
    }
}

// -- building blocks -----------------------------------------------------------

/// The page's name sits in the modal header, so a page's own title takes no
/// room.
pub(crate) fn title<'a>(_app: &'a App, _s: &'a str) -> El<'a> {
    Space::new().height(0).into()
}

/// A large title of a block of a page, a scroll anchor (Discord's
/// "Account Information").
pub(crate) fn block_title<'a>(app: &'a App, s: &'a str) -> El<'a> {
    container(
        text(s)
            .size(app.theme.metrics.font_l)
            .font(INTER_SEMIBOLD)
            .color(app.theme.palette.header_text),
    )
    .id(anchor_id(s))
    .into()
}

/// A small caption over a group of options, a scroll anchor.
pub(crate) fn heading<'a>(app: &'a App, s: &'a str) -> El<'a> {
    container(
        text(s)
            .size(app.theme.metrics.font_xs)
            .font(INTER_SEMIBOLD)
            .color(app.theme.palette.text_secondary),
    )
    .id(anchor_id(s))
    .padding(Padding::ZERO.top(8))
    .into()
}

pub(crate) fn note<'a>(app: &'a App, s: impl Into<String>) -> El<'a> {
    text(s.into())
        .size(app.theme.metrics.font_s)
        .color(app.theme.palette.text_muted)
        .into()
}

pub(crate) fn toggle<'a>(
    app: &'a App,
    title: &'a str,
    hint: &'a str,
    on: bool,
    msg: Message,
) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let mut text_col = column![text(title).size(t.metrics.font_m).color(p.text_normal)].spacing(4);
    if !hint.is_empty() {
        text_col = text_col.push(text(hint).size(t.metrics.font_s).color(p.text_muted));
    }
    container(
        column![
            row![
                text_col.width(Length::Fill),
                toggler(on)
                    .on_toggle(move |_| msg.clone())
                    .size(24.0)
                    .style(theme::switch(p)),
            ]
            .spacing(16)
            .align_y(Alignment::Center),
            rule(app),
        ]
        .spacing(16),
    )
    .id(anchor_id(title))
    .into()
}

/// A toggle bound to a synced boolean setting.
fn synced_toggle<'a>(app: &'a App, s: Synced, title: &'a str, hint: &'a str) -> El<'a> {
    let on = app.settings.synced.bool(s);
    toggle(
        app,
        title,
        hint,
        on,
        su(SettingsUi::Set(s, Value::Bool(!on))),
    )
}

fn radios<'a, V: Copy + Eq + 'a>(
    app: &'a App,
    options: &[(V, &'a str)],
    selected: V,
    msg: impl Fn(V) -> Message + Copy + 'a,
) -> El<'a> {
    let p = app.theme.palette;
    let mut col = column![].spacing(8);
    for (v, label) in options {
        col = col.push(
            container(
                radio(*label, *v, Some(selected), msg)
                    .size(20)
                    .spacing(12)
                    .text_size(app.theme.metrics.font_m)
                    .style(theme::radio(p)),
            )
            .width(Length::Fill)
            .padding(Padding::from([10, 12]))
            .style(theme::rounded_bg(
                if *v == selected {
                    p.bg_selected
                } else {
                    p.bg_hover
                },
                app.theme.metrics.radius,
            )),
        );
    }
    col.into()
}

fn labelled_slider<'a>(
    app: &'a App,
    label: &'a str,
    value: String,
    s: impl Into<El<'a>>,
) -> El<'a> {
    let t = &app.theme;
    column![
        row![
            text(label)
                .size(t.metrics.font_xs)
                .font(INTER_SEMIBOLD)
                .color(t.palette.text_secondary)
                .width(Length::Fill),
            text(value)
                .size(t.metrics.font_xs)
                .color(t.palette.text_muted),
        ],
        s.into(),
    ]
    .spacing(8)
    .into()
}

pub(crate) fn page_col<'a>() -> iced::widget::Column<'a, Message> {
    column![].spacing(20).width(Length::Fill)
}

// -- pages -------------------------------------------------------------------------

fn my_account(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let mut col = page_col().push(block_title(app, tr("Account Information")));
    if let Some(me) = app.chat.me.as_ref() {
        // "label ... value [Edit]", like the official page.
        let line = |label: &'static str, value: String, edit: bool| -> El<'_> {
            let mut r = row![
                text(sentence_case(label))
                    .size(t.metrics.font_m)
                    .color(p.header_text)
                    .width(Length::Fill),
                text(value).size(t.metrics.font_m).color(p.text_secondary),
            ]
            .spacing(16)
            .align_y(Alignment::Center);
            if edit {
                r = r.push(
                    button(text(tr("Edit")).size(t.metrics.font_s).color(p.header_text))
                        .padding(Padding::from([6, 16]))
                        .on_press(su(SettingsUi::Select(Category::Profiles)))
                        .style(theme::secondary_button(p)),
                );
            }
            container(r).height(36).center_y(36).into()
        };
        let display = me
            .global_name
            .clone()
            .unwrap_or_else(|| me.username.clone());
        col = col.push(line(tr("DISPLAY NAME"), display, true)).push(line(
            tr("USERNAME"),
            me.username.clone(),
            false,
        ));
    }
    col.push(rule(app))
        .push(block_title(app, tr("Password & Security")))
        .push(note(
            app,
            tr("Email, phone number, password, two-factor authentication, username changes and disabling or deleting the account are managed on discord.com or in the official app: Ferrocord does not change them."),
        ))
        .into()
}

fn profiles(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let f = &app.settings.forms;
    let input = |placeholder: &'static str, value: &str, on: fn(String) -> SettingsUi| {
        text_input(placeholder, value)
            .on_input(move |s| su(on(s)))
            .padding(10)
            .size(t.metrics.font_m)
            .style(theme::input(p, p.bg_app))
    };
    let username = app.chat.me.as_ref().map_or("", |u| u.username.as_str());
    let bio_len = f.bio.text().trim_end_matches('\n').chars().count();
    let mut col = page_col().push(title(app, tr("Profiles")));
    // A narrow window has no room beside the page.
    if !preview_beside(modal_width(app))
        && let Some(card) = super::own_profile::preview(app)
    {
        col = col.push(card);
    }
    col = col
        .push(heading(app, tr("DISPLAY NAME")))
        .push(
            text_input(username, &f.name)
                .on_input(|s| su(SettingsUi::ProfileName(s)))
                .padding(10)
                .size(t.metrics.font_m)
                .style(theme::input(p, p.bg_app)),
        )
        .push(heading(app, tr("PRONOUNS")))
        .push(input(
            tr("Add your pronouns"),
            &f.pronouns,
            SettingsUi::ProfilePronouns,
        ))
        .push(heading(app, tr("ABOUT ME")))
        .push(note(
            app,
            tr("You can use markdown and links if you'd like.").to_owned(),
        ))
        .push(
            text_editor(&f.bio)
                .placeholder(tr("Tell people about yourself"))
                .on_action(|a| su(SettingsUi::BioAction(a)))
                .height(120)
                .padding(10)
                .size(t.metrics.font_m)
                .style(theme::editor(p, p.bg_app)),
        )
        .push(
            container(note(
                app,
                format!("{}", st::BIO_MAX.saturating_sub(bio_len)),
            ))
            .align_right(Length::Fill),
        );
    if f.profile_dirty() || f.saving {
        let save = button(
            text(if f.saving {
                tr("Saving…")
            } else {
                tr("Save Changes")
            })
            .size(t.metrics.font_s)
            .color(p.accent_text),
        )
        .padding(Padding::from([8, 16]))
        .style(theme::primary_button(p));
        let save = if f.saving {
            save
        } else {
            save.on_press(su(SettingsUi::SaveProfile))
        };
        col = col.push(
            container(
                row![
                    text(tr("Careful — you have unsaved changes!"))
                        .size(t.metrics.font_s)
                        .color(p.text_normal)
                        .width(Length::Fill),
                    button(
                        text(tr("Reset"))
                            .size(t.metrics.font_s)
                            .color(p.text_normal)
                    )
                    .padding(Padding::from([8, 12]))
                    .on_press(su(SettingsUi::ResetProfile))
                    .style(theme::link_button(p)),
                    save,
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding(Padding::from([10, 16]))
            .style(theme::rounded_bg(p.bg_elevated, t.metrics.radius_large)),
        );
    }
    col.push(super::own_profile::pictures(app))
        .push(super::own_profile::server_profile(app))
        .push(note(
            app,
            tr("Avatar decorations and profile effects are not edited here."),
        ))
        .into()
}

fn privacy(app: &App) -> El<'_> {
    let s = &app.settings.synced;
    let spam = s.u32(Synced::DmSpamFilter);
    let flags = s.u32(Synced::FriendSourceFlags);
    let friend = |bit: u32, label: &'static str, hint: &'static str| -> El<'_> {
        let on = flags & bit == bit;
        let next = st::toggle_friend_source(flags, bit);
        toggle(
            app,
            label,
            hint,
            on,
            su(SettingsUi::Set(Synced::FriendSourceFlags, Value::U32(next))),
        )
    };
    page_col()
        .push(title(app, tr("Privacy & Safety")))
        .push(heading(app, tr("DIRECT MESSAGE SPAM")))
        .push(note(
            app,
            tr("Discord moves messages it thinks are spam into a separate Spam inbox."),
        ))
        .push(radios(
            app,
            &[
                (3u32, tr("Filter all direct messages")),
                (2, tr("Filter direct messages from non-friends")),
                (1, tr("Do not filter direct messages")),
            ],
            // Unset: Discord's default filters non-friends.
            if spam == 0 { 2 } else { spam },
            |v| su(SettingsUi::Set(Synced::DmSpamFilter, Value::U32(v))),
        ))
        .push(heading(app, tr("SENSITIVE MEDIA FILTERS")))
        .push(note(
            app,
            tr("What to do with images and videos Discord marks as sensitive."),
        ))
        .push(redaction_choice(
            app,
            Synced::ExplicitFriendDm,
            tr("Direct messages from friends"),
        ))
        .push(redaction_choice(
            app,
            Synced::ExplicitNonFriendDm,
            tr("Direct messages from others"),
        ))
        .push(redaction_choice(
            app,
            Synced::ExplicitGuilds,
            tr("Messages in servers"),
        ))
        .push(heading(app, tr("SERVER PRIVACY DEFAULTS")))
        .push(toggle(
            app,
            tr("Allow DMs from other members in servers"),
            tr("Applies to servers you join from now on."),
            !s.bool(Synced::DefaultGuildsRestricted),
            su(SettingsUi::Set(
                Synced::DefaultGuildsRestricted,
                Value::Bool(!s.bool(Synced::DefaultGuildsRestricted)),
            )),
        ))
        .push(heading(app, tr("WHO CAN SEND YOU A FRIEND REQUEST")))
        .push(friend(us::FRIENDS_NO_RELATION, tr("Everyone"), ""))
        .push(friend(
            us::FRIENDS_MUTUAL_FRIENDS,
            tr("Friends of Friends"),
            "",
        ))
        .push(friend(us::FRIENDS_MUTUAL_GUILDS, tr("Server Members"), ""))
        .into()
}

/// One of the sensitive media filters: show, blur or block.
fn redaction_choice<'a>(app: &'a App, s: Synced, title: &'a str) -> El<'a> {
    let t = &app.theme;
    column![
        text(title)
            .size(t.metrics.font_m)
            .color(t.palette.text_normal),
        radios(
            app,
            &[
                (Redaction::Show, tr("Show")),
                (Redaction::Blur, tr("Blur")),
                (Redaction::Block, tr("Block")),
            ],
            app.redaction_setting(s),
            move |v| su(SettingsUi::Set(s, Value::U32(v.wire()))),
        ),
    ]
    .spacing(8)
    .into()
}

fn status(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let f = &app.settings.forms;
    let current = app.chat.my_status;
    let mut presence = column![].spacing(8);
    for s in [
        Presence::Online,
        Presence::Idle,
        Presence::Dnd,
        Presence::Offline,
    ] {
        let dot = container(Space::new().width(10).height(10))
            .style(theme::rounded_bg(theme::presence_color(&p, s), 5.0));
        presence = presence.push(
            button(
                row![
                    dot,
                    text(s.label())
                        .size(t.metrics.font_m)
                        .color(p.text_normal)
                        .width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([10, 12]))
            .on_press(su(SettingsUi::SetStatus(s)))
            .style(theme::list_row(p, s == current)),
        );
    }
    let now = crate::app::now_ms();
    let active = app
        .settings
        .synced
        .custom
        .as_ref()
        .filter(|c| c.active(now));
    let current_custom: El<'_> = match active {
        Some(c) => {
            let current = trf(
                tr("Current: {emoji} {text}"),
                &[("emoji", &c.emoji_name), ("text", &c.text)],
            );
            let text = if c.expires_at_ms > 0 {
                let time = super::format_time(c.expires_at_ms);
                let clears = trf(tr("clears at {time}"), &[("time", &time)]);
                format!("{current} ({clears})")
            } else {
                current
            };
            note(app, text)
        }
        None => note(app, tr("No custom status.")),
    };
    page_col()
        .push(title(app, tr("Activity & Status")))
        .push(heading(app, tr("ONLINE STATUS")))
        .push(presence)
        .push(note(
            app,
            tr("Saved to your account, so every client and the tray show the same status."),
        ))
        .push(heading(app, tr("CUSTOM STATUS")))
        .push(current_custom)
        .push(
            row![
                text_input("🙂", &f.custom_emoji)
                    .on_input(|s| su(SettingsUi::CustomEmoji(s)))
                    .padding(10)
                    .width(64)
                    .size(t.metrics.font_m)
                    .style(theme::input(p, p.bg_app)),
                text_input(tr("What's cookin', good lookin'?"), &f.custom_text)
                    .on_input(|s| su(SettingsUi::CustomText(s)))
                    .on_submit(su(SettingsUi::SaveCustomStatus))
                    .padding(10)
                    .size(t.metrics.font_m)
                    .style(theme::input(p, p.bg_app)),
            ]
            .spacing(8),
        )
        .push(
            row![
                text(tr("Clear after"))
                    .size(t.metrics.font_s)
                    .color(p.text_secondary),
                pick_list(&Expiry::ALL[..], f.expiry.or(Some(Expiry::Never)), |e| su(
                    SettingsUi::CustomExpiry(e)
                ))
                .text_size(t.metrics.font_s),
                Space::new().width(Length::Fill),
                button(
                    text(tr("Clear"))
                        .size(t.metrics.font_s)
                        .color(p.text_normal)
                )
                .padding(Padding::from([8, 16]))
                .on_press(su(SettingsUi::ClearCustomStatus))
                .style(theme::link_button(p)),
                button(text(tr("Save")).size(t.metrics.font_s).color(p.accent_text))
                    .padding(Padding::from([8, 16]))
                    .on_press(su(SettingsUi::SaveCustomStatus))
                    .style(theme::primary_button(p)),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
        .into()
}

fn appearance(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let current = app.settings.synced.theme();
    let mut swatches = row![].spacing(16);
    for th in Theme::ALL {
        let fill = match th {
            Theme::Light => theme::Palette::LIGHT.bg_panel,
            Theme::Dark => theme::Palette::DARK.bg_panel,
            Theme::Darker => theme::Palette::ASH.bg_panel,
            Theme::Midnight => theme::Palette::ONYX.bg_panel,
        };
        swatches = swatches.push(
            column![
                button(Space::new())
                    .width(theme::SETTINGS_SWATCH)
                    .height(theme::SETTINGS_SWATCH)
                    .on_press(su(SettingsUi::Set(Synced::Theme, Value::U32(th.wire()))))
                    .style(theme::swatch(fill, p.accent, th == current)),
                text(th.label())
                    .size(t.metrics.font_s)
                    .color(p.text_secondary),
            ]
            .spacing(6)
            .align_x(Alignment::Center),
        );
    }
    let local = &app.settings.local;
    let font_i = CHAT_FONT_SIZES
        .iter()
        .position(|s| *s >= local.chat_font)
        .unwrap_or(3) as u8;
    let zoom_i = ZOOM_LEVELS
        .iter()
        .position(|z| *z >= local.zoom)
        .unwrap_or(5) as u8;
    let last_font = (CHAT_FONT_SIZES.len() - 1) as u8;
    let last_zoom = (ZOOM_LEVELS.len() - 1) as u8;
    let hour = app.settings.synced.u32(Synced::HourCycle);
    page_col()
        .push(title(app, tr("Appearance")))
        .push(heading(app, tr("THEME")))
        .push(swatches)
        .push(heading(app, tr("ACCENT COLOR")))
        .push(accent_swatches(app))
        .push(heading(app, tr("MESSAGE DISPLAY")))
        .push(radios(
            app,
            &[
                (false, tr("Cozy: modern, beautiful, and easy on your eyes.")),
                (
                    true,
                    tr("Compact: fit more messages on screen at one time."),
                ),
            ],
            app.compact(),
            |v| {
                su(SettingsUi::Set(
                    Synced::MessageDisplayCompact,
                    Value::Bool(v),
                ))
            },
        ))
        .push(labelled_slider(
            app,
            "CHAT FONT SCALING",
            format!("{}px", local.chat_font),
            slider(0..=last_font, font_i, move |i| {
                su(SettingsUi::LocalPreview(LocalChange::ChatFont(
                    CHAT_FONT_SIZES[usize::from(i.min(last_font))],
                )))
            })
            .on_release(su(SettingsUi::SaveLocal)),
        ))
        .push(labelled_slider(
            app,
            tr("ZOOM LEVEL"),
            format!("{}%", local.zoom),
            slider(0..=last_zoom, zoom_i, move |i| {
                su(SettingsUi::LocalPreview(LocalChange::Zoom(
                    ZOOM_LEVELS[usize::from(i.min(last_zoom))],
                )))
            })
            .on_release(su(SettingsUi::SaveLocal)),
        ))
        .push(labelled_slider(
            app,
            tr("SPACE BETWEEN MESSAGE GROUPS"),
            format!("{}px", local.group_spacing),
            slider(0..=24u8, local.group_spacing, |v| {
                su(SettingsUi::LocalPreview(LocalChange::GroupSpacing(v)))
            })
            .step(4u8)
            .on_release(su(SettingsUi::SaveLocal)),
        ))
        .push(heading(app, tr("TIME FORMAT")))
        .push(radios(
            app,
            &[
                (0u32, tr("Automatic (from your system language)")),
                (1, "12-hour (2:03 PM)"),
                (2, "24-hour (14:03)"),
            ],
            hour,
            |v| su(SettingsUi::Set(Synced::HourCycle, Value::U32(v))),
        ))
        .push(heading(app, tr("WINDOW")))
        .push(toggle(
            app,
            tr("Use the system title bar"),
            tr("Off: Ferrocord draws its own title bar, like Discord. On: the one your desktop provides."),
            local.system_titlebar,
            su(SettingsUi::Local(LocalChange::SystemTitlebar(
                !local.system_titlebar,
            ))),
        ))
        .into()
}

/// Discord's blurple (the default) and the folder colours.
fn accent_swatches(app: &App) -> El<'_> {
    let p = app.theme.palette;
    let mut r = row![].spacing(12);
    for (i, rgb) in crate::app::folders::FOLDER_COLORS.iter().enumerate() {
        let choice = (i > 0).then_some(*rgb);
        r = r.push(
            button(Space::new())
                .width(theme::SETTINGS_SWATCH / 2.0)
                .height(theme::SETTINGS_SWATCH / 2.0)
                .on_press(su(SettingsUi::Local(LocalChange::Accent(choice))))
                .style(theme::swatch(
                    theme::from_int(*rgb),
                    p.header_text,
                    app.settings.local.accent == choice,
                )),
        );
    }
    r.into()
}

fn accessibility(app: &App) -> El<'_> {
    let local = &app.settings.local;
    let sticker = app.sticker_anim();
    page_col()
        .push(title(app, tr("Accessibility")))
        .push(heading(app, tr("SATURATION")))
        .push(labelled_slider(
            app,
            tr("SATURATION"),
            format!("{}%", local.saturation),
            slider(0..=100u8, local.saturation, |v| {
                su(SettingsUi::LocalPreview(LocalChange::Saturation(v)))
            })
            .step(5u8)
            .on_release(su(SettingsUi::SaveLocal)),
        ))
        .push(toggle(
            app,
            tr("Show role colors in names"),
            "",
            local.role_colors,
            su(SettingsUi::Local(LocalChange::RoleColors(!local.role_colors))),
        ))
        .push(toggle(
            app,
            tr("Always underline links"),
            "",
            local.underline_links,
            su(SettingsUi::Local(LocalChange::UnderlineLinks(
                !local.underline_links,
            ))),
        ))
        .push(labelled_slider(
            app,
            tr("TEXT-TO-SPEECH SPEED"),
            format!("{}%", local.tts_rate),
            slider(50..=200u8, local.tts_rate, |v| {
                su(SettingsUi::LocalPreview(LocalChange::TtsRate(v)))
            })
            .step(10u8)
            .on_release(su(SettingsUi::SaveLocal)),
        ))
        .push(heading(app, tr("MOTION")))
        .push(toggle(
            app,
            tr("Enable Reduced Motion"),
            tr("Keeps animated avatars, decorations, emoji, GIFs, banners and profile effects still."),
            app.prefs.reduce_motion,
            ui(Ui::ToggleReduceMotion),
        ))
        .push(synced_toggle(
            app,
            Synced::GifAutoPlay,
            tr("Automatically play GIFs when Ferrocord is focused."),
            tr("Off: GIFs play while you hover their message."),
        ))
        .push(synced_toggle(
            app,
            Synced::AnimateEmoji,
            tr("Play animated emoji"),
            tr("Animated custom emoji in messages and reactions move."),
        ))
        .push(heading(app, tr("STICKERS")))
        .push(note(app, tr("Animate stickers")))
        .push(radios(
            app,
            &[
                (StickerAnim::Always, tr("Always animate")),
                (
                    StickerAnim::OnInteraction,
                    tr("Animate on interaction (while you hover the message)"),
                ),
                (StickerAnim::Never, tr("Never animate")),
            ],
            sticker,
            |v| {
                su(SettingsUi::Set(
                    Synced::AnimateStickers,
                    Value::U32(v.wire()),
                ))
            },
        ))
        .into()
}

fn voice(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let v = &app.voice;
    let default = tr("Default").to_owned();
    let with_default = |list: &[String]| -> Vec<String> {
        std::iter::once(default.clone())
            .chain(list.iter().cloned())
            .collect()
    };
    let pick = |s: String| if s == tr("Default") { None } else { Some(s) };
    let sel_in = v.prefs.input.clone().unwrap_or_else(|| default.clone());
    let sel_out = v.prefs.output.clone().unwrap_or_else(|| default.clone());
    let testing = app.settings.mic_test.is_some();
    let live = v.conn.is_some() || app.settings.mic_test.is_some() || app.cfg.mock;
    let level = if live {
        v.control.input_level()
    } else {
        crate::net::voice::mixer::FLOOR_DB
    };
    let threshold = v.prefs.threshold_db;
    let frac = ((level + 100.0) / 100.0).clamp(0.0, 1.0);
    let filled = ((frac * 1000.0) as u16).max(1);
    let active_threshold = if v.prefs.auto_sensitivity {
        v.control.active_threshold()
    } else {
        threshold
    };
    let meter_color = if level >= active_threshold {
        p.success
    } else {
        p.status_idle
    };
    let meter = stack![
        container(Space::new().width(Length::Fill).height(8))
            .style(theme::rounded_bg(p.bg_app, 4.0)),
        row![
            container(Space::new().width(Length::Fill).height(8))
                .width(Length::FillPortion(filled))
                .style(theme::rounded_bg(meter_color, 4.0)),
            Space::new()
                .width(Length::FillPortion(1000u16.saturating_sub(filled).max(1)))
                .height(8),
        ],
    ];
    let vui = |x: VoiceUi| ui(Ui::Voice(x));
    let in_call = v.conn.is_some();
    let test_button = button(
        text(if testing {
            tr("Stop Testing")
        } else {
            tr("Let's Check")
        })
        .size(t.metrics.font_s)
        .color(p.accent_text),
    )
    .padding(Padding::from([8, 16]))
    .style(theme::primary_button(p));
    let test_button = if in_call {
        test_button
    } else {
        test_button.on_press(su(SettingsUi::ToggleMicTest))
    };
    page_col()
        .push(title(app, tr("Voice & Video")))
        .push(
            row![
                column![
                    heading(app, tr("INPUT DEVICE")),
                    pick_list(with_default(&v.devices.0), Some(sel_in), move |s| vui(
                        VoiceUi::InputDevice(pick(s))
                    ))
                    .width(Length::Fill),
                ]
                .spacing(8)
                .width(Length::Fill),
                column![
                    heading(app, tr("OUTPUT DEVICE")),
                    pick_list(with_default(&v.devices.1), Some(sel_out), move |s| vui(
                        VoiceUi::OutputDevice(pick(s))
                    ))
                    .width(Length::Fill),
                ]
                .spacing(8)
                .width(Length::Fill),
            ]
            .spacing(16),
        )
        .push(
            row![
                container(labelled_slider(
                    app,
                    tr("INPUT VOLUME"),
                    format!("{:.0}%", v.prefs.input_volume),
                    slider(0.0..=200.0, v.prefs.input_volume, move |x| vui(
                        VoiceUi::InputVolume(x)
                    ))
                    .step(1.0_f32),
                ))
                .width(Length::Fill),
                container(labelled_slider(
                    app,
                    tr("OUTPUT VOLUME"),
                    format!("{:.0}%", v.prefs.output_volume),
                    slider(0.0..=200.0, v.prefs.output_volume, move |x| vui(
                        VoiceUi::OutputVolume(x)
                    ))
                    .step(1.0_f32),
                ))
                .width(Length::Fill),
            ]
            .spacing(16),
        )
        .push(heading(app, tr("MIC TEST")))
        .push(note(
            app,
            if in_call {
                tr("You are in a call: the meter shows your microphone live.")
            } else {
                tr("Having mic issues? Start a test and say something fun: we'll play your voice back to you.")
            },
        ))
        .push(
            row![test_button, container(meter).width(Length::Fill)]
                .spacing(16)
                .align_y(Alignment::Center),
        )
        .push(heading(app, tr("INPUT MODE")))
        .push(radios(
            app,
            &[(false, tr("Voice Activity")), (true, tr("Push to Talk"))],
            v.prefs.push_to_talk,
            |on| ui(Ui::Voice(VoiceUi::PushToTalk(on))),
        ))
        .push(input_mode(app, threshold))
        .push(heading(app, tr("VOICE PROCESSING")))
        .push(toggle(
            app,
            tr("Noise Suppression"),
            tr("Removes background noise from your microphone."),
            v.prefs.noise_suppression,
            vui(VoiceUi::NoiseSuppression(!v.prefs.noise_suppression)),
        ))
        .push(toggle(
            app,
            tr("Automatic Gain Control"),
            tr("Raises a quiet voice and lowers a loud one."),
            v.prefs.auto_gain,
            vui(VoiceUi::AutoGain(!v.prefs.auto_gain)),
        ))
        .into()
}

/// The settings of the chosen input mode.
fn input_mode(app: &App, threshold: f32) -> El<'_> {
    let v = &app.voice;
    let vui = |x: VoiceUi| ui(Ui::Voice(x));
    if !v.prefs.push_to_talk {
        let auto = v.prefs.auto_sensitivity;
        let mut col = column![toggle(
            app,
            tr("Automatically determine input sensitivity"),
            "",
            auto,
            vui(VoiceUi::AutoSensitivity(!auto)),
        )]
        .spacing(20);
        if !auto {
            col = col.push(labelled_slider(
                app,
                tr("INPUT SENSITIVITY"),
                format!("{threshold:.0} dB"),
                slider(-100.0..=0.0, threshold, move |x| vui(VoiceUi::Threshold(x))).step(1.0_f32),
            ));
        }
        return col
            .push(note(app, tr("Your voice is sent when the bar is green.")))
            .into();
    }
    let release = v.prefs.ptt_release_ms;
    column![
        shortcut_row(app, tr("Push to Talk shortcut"), Shortcut::PushToTalk),
        note(
            app,
            if crate::net::voice::keys::GLOBAL_KEYS {
                tr("Hold it to talk, also while another window is focused.")
            } else {
                tr("On this system it only works while the Ferrocord window is focused.")
            },
        ),
        labelled_slider(
            app,
            tr("PUSH TO TALK RELEASE DELAY"),
            format!("{release} ms"),
            slider(0..=2000, release, move |x| vui(VoiceUi::ReleaseDelay(x))).step(20_u32),
        ),
    ]
    .spacing(20)
    .into()
}

/// A shortcut: its keys, a button to record them and one to clear them.
fn shortcut_row<'a>(app: &'a App, label: &'a str, which: Shortcut) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let v = &app.voice;
    let bound = v.prefs.keys(which);
    let current = if v.recording == Some(which) {
        tr("Press a key… (Escape cancels)").to_owned()
    } else {
        bound.map_or_else(|| tr("Not set").to_owned(), |c| c.label())
    };
    let small = |s: &'static str, msg: VoiceUi| {
        button(text(s).size(t.metrics.font_s).color(p.accent_text))
            .padding(Padding::from([6, 12]))
            .style(theme::primary_button(p))
            .on_press(ui(Ui::Voice(msg)))
    };
    let mut r = row![
        text(label)
            .size(t.metrics.font_m)
            .color(p.text_normal)
            .width(Length::Fill),
        container(
            text(current)
                .size(t.metrics.font_s)
                .font(INTER_SEMIBOLD)
                .color(p.header_text)
        )
        .padding(Padding::from([4, 8]))
        .style(theme::rounded_bg(p.bg_app, t.metrics.radius)),
        small(tr("Record"), VoiceUi::Record(which)),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    if bound.is_some() {
        r = r.push(small(tr("Clear"), VoiceUi::ClearShortcut(which)));
    }
    r.into()
}

fn chat(app: &App) -> El<'_> {
    let spoilers = app.spoilers();
    page_col()
        .push(title(app, tr("Chat")))
        .push(heading(app, tr("DISPLAY IMAGES, VIDEOS, AND LOLCATS")))
        .push(synced_toggle(
            app,
            Synced::InlineEmbedMedia,
            tr("When posted as links to chat"),
            "",
        ))
        .push(synced_toggle(
            app,
            Synced::InlineAttachmentMedia,
            tr("When uploaded directly to Discord"),
            tr("Off: attachments show as files you can open."),
        ))
        .push(heading(app, tr("MESSAGE BOX")))
        .push(toggle(
            app,
            tr("Show suggestions while typing"),
            tr("Mentions, channels, emoji and commands."),
            app.settings.local.typing_suggestions,
            su(SettingsUi::Local(LocalChange::TypingSuggestions(
                !app.settings.local.typing_suggestions,
            ))),
        ))
        .push(toggle(
            app,
            tr("Preview formatting as you type"),
            "",
            app.settings.local.markdown_preview,
            su(SettingsUi::Local(LocalChange::MarkdownPreview(
                !app.settings.local.markdown_preview,
            ))),
        ))
        .push(heading(app, tr("EMBEDS AND LINK PREVIEWS")))
        .push(synced_toggle(
            app,
            Synced::RenderEmbeds,
            tr("Show embeds and preview website links pasted into chat"),
            "",
        ))
        .push(heading(app, tr("EMOJI")))
        .push(synced_toggle(
            app,
            Synced::RenderReactions,
            tr("Show emoji reactions on messages"),
            "",
        ))
        .push(synced_toggle(
            app,
            Synced::ConvertEmoticons,
            tr("Automatically convert emoticons in your messages to emoji"),
            tr("For example, when you type :-) Ferrocord sends 🙂"),
        ))
        .push(heading(app, tr("SHOW SPOILER CONTENT")))
        .push(radios(
            app,
            &[
                (Spoilers::OnClick, tr("On click")),
                (Spoilers::IfModerator, tr("On servers I moderate")),
                (Spoilers::Always, tr("Always")),
            ],
            spoilers,
            |v| {
                su(SettingsUi::Set(
                    Synced::RenderSpoilers,
                    Value::Str(v.wire().into()),
                ))
            },
        ))
        .into()
}

fn notifications(app: &App) -> El<'_> {
    let local = &app.settings.local;
    let mut col = page_col()
        .push(title(app, tr("Notifications")))
        .push(toggle(
            app,
            tr("Enable Desktop Notifications"),
            tr("Mentions and direct messages while you are elsewhere. The tray menu has the same switch."),
            !app.prefs.muted,
            ui(Ui::ToggleMuted),
        ))
        .push(toggle(
            app,
            tr("Show message content"),
            tr("Off: notifications show only who wrote, not what."),
            local.notify_preview,
            su(SettingsUi::Local(LocalChange::NotifyPreview(!local.notify_preview))),
        ))
        .push(toggle(
            app,
            tr("Enable Notification Sounds"),
            tr("Desktop notifications play your system's message sound."),
            local.notify_sound,
            su(SettingsUi::Local(LocalChange::NotifySound(!local.notify_sound))),
        ))
        .push(toggle(
            app,
            tr("Enable Unread Message Badge"),
            tr("The tray icon shows how many mentions are waiting."),
            local.unread_badge,
            su(SettingsUi::Local(LocalChange::UnreadBadge(!local.unread_badge))),
        ))
        .push(toggle(
            app,
            tr("Enable Taskbar Flashing"),
            tr("Flash the taskbar entry when you get a mention while Ferrocord is in the background."),
            local.taskbar_flash,
            su(SettingsUi::Local(LocalChange::TaskbarFlash(!local.taskbar_flash))),
        ))
        .push(toggle(
            app,
            tr("Reactions in direct messages"),
            tr("Notify when somebody reacts to your message."),
            local.notify_reactions,
            su(SettingsUi::Local(LocalChange::NotifyReactions(!local.notify_reactions))),
        ))
        .push(toggle(
            app,
            tr("Read notifications aloud"),
            tr("Uses your system's voice."),
            local.notify_read_aloud,
            su(SettingsUi::Local(LocalChange::NotifyReadAloud(!local.notify_read_aloud))),
        ));
    if !app.cfg.notification_preview {
        col = col.push(note(
            app,
            "FERROCORD_NOTIFY_PREVIEW=0 is set: message content stays hidden.",
        ));
    }
    col.push(note(
        app,
        tr("Per-server and per-channel levels are in each server's and channel's bell menu."),
    ))
    .into()
}

/// The shortcuts Ferrocord handles (not editable).
fn keybinds_list() -> [(&'static str, &'static str); 19] {
    [
        ("Enter", tr("Send the message")),
        ("Shift + Enter", tr("New line in the message")),
        ("Up", tr("Edit your last message (empty message box)")),
        (
            "Escape",
            tr("Close a menu, dialog or these settings; cancel a reply or edit"),
        ),
        ("Ctrl + V", tr("Paste text, images or files")),
        ("Ctrl + K", tr("Find or start a conversation")),
        ("Alt + Up / Down", tr("Previous or next channel")),
        (
            "Alt + Shift + Up / Down",
            tr("Previous or next unread channel"),
        ),
        ("Ctrl + Alt + Up / Down", tr("Previous or next server")),
        ("Ctrl + E", tr("Open the emoji picker")),
        ("Ctrl + G", tr("Open the GIF picker")),
        ("Ctrl + P", tr("Pinned messages")),
        ("Ctrl + I", tr("Open the inbox")),
        ("Ctrl + F", tr("Search")),
        ("Ctrl + /", tr("Show these shortcuts")),
        ("Escape", tr("Mark the channel as read (nothing else open)")),
        ("Ctrl + Shift + M", tr("Mute or unmute your microphone")),
        ("Ctrl + Shift + D", tr("Deafen or undeafen")),
        (
            tr("Right click"),
            tr("Context menu of a message, user, channel or server"),
        ),
    ]
}

fn keybinds(app: &App) -> El<'_> {
    let t = &app.theme;
    let p = t.palette;
    let mut table = column![].spacing(12);
    for (keys, action) in keybinds_list() {
        table = table.push(
            row![
                text(action)
                    .size(t.metrics.font_m)
                    .color(p.text_normal)
                    .width(Length::Fill),
                container(
                    text(keys)
                        .size(t.metrics.font_s)
                        .font(INTER_SEMIBOLD)
                        .color(p.header_text)
                )
                .padding(Padding::from([4, 8]))
                .style(theme::rounded_bg(p.bg_app, t.metrics.radius)),
            ]
            .align_y(Alignment::Center),
        );
    }
    page_col()
        .push(title(app, tr("Keybinds")))
        .push(note(
            app,
            tr("These shortcuts work while the Ferrocord window is focused and cannot be changed."),
        ))
        .push(
            container(table)
                .padding(16)
                .width(Length::Fill)
                .style(theme::settings_card(p)),
        )
        .push(heading(app, tr("VOICE SHORTCUTS")))
        .push(note(
            app,
            if crate::net::voice::keys::GLOBAL_KEYS {
                tr("Your own shortcuts also work while another window is focused, during a call.")
            } else {
                tr("On this system they only work while the Ferrocord window is focused.")
            },
        ))
        .push(shortcut_row(
            app,
            tr("Mute or unmute your microphone"),
            Shortcut::ToggleMute,
        ))
        .push(shortcut_row(
            app,
            tr("Deafen or undeafen"),
            Shortcut::ToggleDeafen,
        ))
        .into()
}

fn language(app: &App) -> El<'_> {
    use crate::i18n::LangPref;
    let current = app.settings.synced.get(Synced::Locale);
    let current = current.as_str();
    let options: Vec<(usize, &'static str)> = LOCALES
        .iter()
        .enumerate()
        .map(|(i, (_, name))| (i, *name))
        .collect();
    let selected = LOCALES
        .iter()
        .position(|(code, _)| *code == current)
        .unwrap_or(4);
    // Option names are shown in their own language, never translated.
    let app_langs = [
        (LangPref::System, "System"),
        (LangPref::En, "English"),
        (LangPref::Es, "Español"),
    ];
    page_col()
        .push(title(app, tr("Language")))
        .push(heading(app, tr("APP LANGUAGE")))
        .push(note(
            app,
            tr("Language of the Ferrocord window, menus and notifications. System follows your operating system."),
        ))
        .push(radios(app, &app_langs, app.settings.local.language, |p| {
            su(SettingsUi::Local(LocalChange::Language(p)))
        }))
        .push(heading(app, tr("DISCORD ACCOUNT LANGUAGE")))
        .push(note(
            app,
            tr("Sets your Discord account language (emails, system messages and the official apps)."),
        ))
        .push(heading(app, tr("SELECT A LANGUAGE")))
        .push(radios(app, &options, selected, |i| {
            let code = LOCALES.get(i).map_or("en-US", |(c, _)| *c);
            su(SettingsUi::Set(Synced::Locale, Value::Str(code.into())))
        }))
        .into()
}

fn advanced(app: &App) -> El<'_> {
    let tray_missing = app.cfg.tray && app.win.host == TrayHost::Unavailable;
    let tray_note: Option<&'static str> = if !app.cfg.tray {
        Some(tr(
            "The system tray is turned off (--no-tray): closing the window quits.",
        ))
    } else if tray_missing {
        Some(tr(
            "No system tray was found on this desktop: closing the window quits.",
        ))
    } else {
        None
    };
    let mut col = page_col()
        .push(title(app, tr("Advanced")))
        .push(synced_toggle(
            app,
            Synced::DeveloperMode,
            tr("Developer Mode"),
            tr("Adds \"Copy ID\" to the context menus of messages, users, channels and servers."),
        ))
        .push(heading(app, tr("SYSTEM TRAY AND STARTUP")))
        .push(toggle(
            app,
            tr("Minimize to Tray"),
            tr("The close button keeps Ferrocord running in the tray so notifications keep arriving."),
            app.prefs.close_to_tray,
            ui(Ui::ToggleCloseToTray),
        ))
        .push(toggle(
            app,
            tr("Start Minimized"),
            tr("Launch without opening a window; click the tray icon to show it."),
            app.prefs.start_minimized,
            ui(Ui::ToggleStartMinimized),
        ));
    if autostart::SUPPORTED {
        col = col.push(toggle(
            app,
            open_at_login(),
            if cfg!(windows) {
                tr("Starts Ferrocord when you sign in to Windows.")
            } else {
                tr("Adds an autostart entry that starts minimized to the tray.")
            },
            app.autostart,
            ui(Ui::ToggleAutostart),
        ));
    }
    if shortcut::SUPPORTED {
        col = col.push(toggle(
            app,
            tr("Add Ferrocord to the Start menu"),
            tr("Creates a shortcut for your Windows user; turning this off removes it."),
            app.start_menu,
            ui(Ui::ToggleStartMenu),
        ));
    }
    if let Some(n) = tray_note {
        col = col.push(note(app, n));
    }
    if protocol::SUPPORTED {
        col = col
            .push(heading(app, tr("LINKS")))
            .push(toggle(
                app,
                tr("Open discord:// links with Ferrocord"),
                tr("Registers Ferrocord for your Windows user; turning this off restores what was there before. The official Discord app takes these links back when it starts."),
                app.link_handler,
                ui(Ui::ToggleLinkHandler),
            ));
    }
    col.into()
}

fn open_at_login() -> &'static str {
    tr("Open Ferrocord when I log in")
}
