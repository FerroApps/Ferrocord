//! The picture, colour and per-server parts of Settings > Profiles.

use iced::widget::{Space, button, column, container, pick_list, row, text, text_input};
use iced::{Alignment, Length, Padding};

use super::color_picker;
use super::profile::Card;
use super::settings::{heading, note};
use super::theme;
use super::{El, ui};
use crate::app::color::{parse_hex, theme_pair, to_hex};
use crate::app::cosmetics::Phase;
use crate::app::own_profile::{ColorSlot, OwnProfileUi, ServerChoice};
use crate::app::profile::CARD_W;
use crate::app::{App, Message, Ui};
use crate::i18n::tr;
use crate::net::rest::ProfileImage;

fn own(u: OwnProfileUi) -> Message {
    ui(Ui::OwnProfile(u))
}

fn action<'a>(app: &'a App, label: &'static str, msg: OwnProfileUi, main: bool) -> El<'a> {
    let t = &app.theme;
    let p = t.palette;
    let color = if main { p.accent_text } else { p.text_normal };
    let b = button(text(label).size(t.metrics.font_s).color(color)).padding(Padding::from([8, 16]));
    let b = if app.own_profile.busy {
        b
    } else {
        b.on_press(own(msg))
    };
    if main {
        b.style(theme::primary_button(p)).into()
    } else {
        b.style(theme::secondary_button(p)).into()
    }
}

fn field<'a>(
    app: &'a App,
    placeholder: &'static str,
    value: &str,
    msg: fn(String) -> OwnProfileUi,
) -> iced::widget::TextInput<'a, Message> {
    let t = &app.theme;
    let p = t.palette;
    text_input(placeholder, value)
        .on_input(move |s| own(msg(s)))
        .padding(10)
        .size(t.metrics.font_m)
        .style(theme::input(p, p.bg_app))
}

/// The sample next to a colour's field.
fn sample(app: &App, slot: ColorSlot, color: Option<u32>) -> El<'_> {
    let open = app.own_profile.picker == Some(slot);
    color_picker::sample(&app.theme, color, open, own(OwnProfileUi::Picker(slot)))
}

/// The picker of a colour, writing what is picked into its field.
fn picker(app: &App, color: Option<u32>, msg: fn(String) -> OwnProfileUi) -> El<'_> {
    let start = color.unwrap_or(theme::PICKER_PRESETS[0]);
    color_picker::panel(&app.theme, start, color, move |c| own(msg(to_hex(c))))
}

pub(super) fn pictures(app: &App) -> El<'_> {
    use OwnProfileUi as U;
    let state = &app.own_profile;
    let nitro = app.chat.premium_type == 2;
    let image = |which: ProfileImage, change: &'static str| -> El<'_> {
        let mut buttons = row![action(app, change, U::PickImage(which), true)].spacing(12);
        if state.pending(which).is_some() {
            buttons = buttons
                .push(action(app, tr("Save"), U::SaveImage(which), true))
                .push(action(app, tr("Cancel"), U::DiscardImage(which), false));
        } else {
            buttons = buttons.push(action(app, tr("Remove"), U::RemoveImage(which), false));
        }
        buttons.into()
    };
    let (saved_accent, saved_theme) = app.saved_colors();
    let accent = parse_hex(&state.accent).or(saved_accent);
    let mut col = column![
        heading(app, tr("AVATAR")),
        image(ProfileImage::Avatar, tr("Change Avatar")),
        heading(app, tr("BANNER COLOR")),
        row![
            sample(app, ColorSlot::Accent, accent),
            field(app, "#5865F2", &state.accent, U::Accent).width(140),
            action(app, tr("Apply"), U::SaveAccent, true),
            action(app, tr("Remove"), U::RemoveAccent, false),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    ]
    .spacing(12);
    if state.picker == Some(ColorSlot::Accent) {
        col = col.push(picker(app, accent, U::Accent));
    }
    if nitro {
        let colors = theme_pair(
            parse_hex(&state.theme_primary),
            parse_hex(&state.theme_accent),
            saved_theme,
        );
        let (first, second) = (colors.map(|c| c.0), colors.map(|c| c.1));
        col = col
            .push(heading(app, tr("PROFILE BANNER")))
            .push(image(ProfileImage::Banner, tr("Change Banner")))
            .push(heading(app, tr("PROFILE THEME")))
            .push(
                row![
                    row![
                        sample(app, ColorSlot::ThemePrimary, first),
                        field(app, "#5865F2", &state.theme_primary, U::ThemePrimary).width(140),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    row![
                        sample(app, ColorSlot::ThemeAccent, second),
                        field(app, "#EB459E", &state.theme_accent, U::ThemeAccent).width(140),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    action(app, tr("Apply"), U::SaveTheme, true),
                    action(app, tr("Remove"), U::RemoveTheme, false),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .wrap(),
            );
        match state.picker {
            Some(ColorSlot::ThemePrimary) => {
                col = col.push(picker(app, first, U::ThemePrimary));
            }
            Some(ColorSlot::ThemeAccent) => {
                col = col.push(picker(app, second, U::ThemeAccent));
            }
            _ => {}
        }
    } else {
        col = col.push(note(app, tr("Banners and profile themes need Nitro.")));
    }
    col.into()
}

pub(super) fn server_profile(app: &App) -> El<'_> {
    use OwnProfileUi as U;
    let t = &app.theme;
    let p = t.palette;
    let form = app.own_profile.server.as_ref();
    let choices: Vec<ServerChoice> = app
        .chat
        .guilds
        .iter()
        .map(|g| ServerChoice {
            id: g.id,
            name: g.name.clone(),
        })
        .collect();
    let mut col = column![
        heading(app, tr("SERVER PROFILE")),
        pick_list(choices, form.map(|f| f.server.clone()), |c| own(U::Server(
            c
        )))
        .placeholder(tr("Choose a server"))
        .text_size(t.metrics.font_s)
        .width(Length::Fill),
    ]
    .spacing(12);
    let Some(f) = form else {
        return col.into();
    };
    if f.original.is_none() {
        return col.push(note(app, tr("Loading…"))).into();
    }
    col = col
        .push(heading(app, tr("NICKNAME")))
        .push(field(app, tr("Nickname"), &f.fields.nick, U::ServerNick))
        .push(heading(app, tr("PRONOUNS")))
        .push(field(
            app,
            tr("Add your pronouns"),
            &f.fields.pronouns,
            U::ServerPronouns,
        ));
    if app.chat.premium_type == 2 {
        col = col.push(heading(app, tr("ABOUT ME"))).push(field(
            app,
            tr("Tell people about yourself"),
            &f.fields.bio,
            U::ServerBio,
        ));
    }
    if f.dirty() {
        col = col.push(
            row![
                text(tr("Careful — you have unsaved changes!"))
                    .size(t.metrics.font_s)
                    .color(p.text_normal),
                Space::new().width(Length::Fill),
                action(app, tr("Save Changes"), U::SaveServer, true),
            ]
            .align_y(Alignment::Center),
        );
    }
    col.into()
}

/// The card as others will see it, with what is being edited and not saved
/// yet. `None` until we know who you are.
pub(super) fn preview(app: &App) -> Option<El<'_>> {
    use OwnProfileUi as U;
    let t = &app.theme;
    let p = t.palette;
    let me = app.chat.me.as_ref()?;
    let key = app.own_preview_key()?;
    let state = &app.own_profile;
    let forms = &app.settings.forms;
    let server = state.previewed_server();
    let profile = app.profiles.get(key);

    let mut user = profile.map_or_else(|| me.clone(), |pr| pr.user.clone());
    user.username = me.username.clone();
    user.avatar = me.avatar.clone();
    user.avatar_decoration = user
        .avatar_decoration
        .or_else(|| me.avatar_decoration.clone());
    user.collectibles = user.collectibles.or_else(|| me.collectibles.clone());
    user.name_style = user.name_style.or_else(|| me.name_style.clone());
    user.primary_guild = user.primary_guild.or_else(|| me.primary_guild.clone());

    // Until your pronouns and bio arrive the fields are empty, not edited.
    let edited = forms.profile_loaded || forms.profile_dirty();
    user.global_name = if edited {
        Some(forms.name.trim().to_owned()).filter(|n| !n.is_empty())
    } else {
        me.global_name.clone()
    };
    let mut pronouns = match profile {
        Some(pr) if !edited => pr.pronouns.clone(),
        _ => forms.pronouns.trim().to_owned(),
    };
    let mut bio = match profile {
        Some(pr) if !edited => pr.bio.clone(),
        _ => forms.bio_text(),
    };
    let mut name = user.display_name().to_owned();
    // A server shows its own values where they are set.
    if let Some(f) = server {
        let set = |s: &str| Some(s.trim().to_owned()).filter(|s| !s.is_empty());
        name = set(&f.fields.nick).unwrap_or(name);
        pronouns = set(&f.fields.pronouns).unwrap_or(pronouns);
        bio = set(&f.fields.bio).unwrap_or(bio);
    }

    let mut accent = profile.and_then(|pr| pr.accent_color).or(me.accent_color);
    let mut colors = profile.and_then(|pr| pr.theme_colors);
    if server.is_none() {
        accent = parse_hex(&state.accent).or(accent);
        colors = theme_pair(
            parse_hex(&state.theme_primary),
            parse_hex(&state.theme_accent),
            colors,
        );
    }
    // A server's own banner stays over a new main one.
    let server_banner = profile.is_some_and(|pr| pr.banner_guild.is_some());
    let card = Card {
        name,
        pronouns,
        bio,
        accent,
        theme: colors,
        new_avatar: state.new_avatar.as_ref().map(|i| i.handle.clone()),
        new_banner: state
            .new_banner
            .as_ref()
            .filter(|_| !server_banner)
            .map(|i| i.handle.clone()),
        preview: true,
        guild: key.1,
        profile,
        user,
    };

    let mut col = column![heading(app, tr("PREVIEW"))]
        .spacing(12)
        .width(CARD_W);
    if let Some(f) = state.server.as_ref() {
        let tab = |label: String, on: bool, show_server: bool| -> El<'_> {
            let color = if on { p.accent_text } else { p.text_normal };
            let b = button(text(label).size(t.metrics.font_s).color(color))
                .padding(Padding::from([4, 10]))
                .on_press(own(U::Preview(show_server)));
            if on {
                b.style(theme::primary_button(p)).into()
            } else {
                b.style(theme::secondary_button(p)).into()
            }
        };
        col = col.push(
            row![
                tab(tr("Main profile").to_owned(), server.is_none(), false),
                tab(f.server.name.clone(), server.is_some(), true),
            ]
            .spacing(8)
            .wrap(),
        );
    }
    col = col.push(super::profile::card(app, &card, CARD_W, true));
    // The nameplate only shows in lists.
    let plated = card
        .user
        .collectibles
        .as_ref()
        .is_some_and(|c| c.nameplate.is_some());
    if plated {
        let face = super::members::row_face(
            app,
            &card.user,
            &card.name,
            p.text_secondary,
            app.chat.presence_of(card.user.id),
            Phase::Still,
            false,
        );
        col = col.push(
            container(face)
                .width(Length::Fill)
                .style(theme::rounded_bg(p.bg_sidebar, t.metrics.radius_large)),
        );
    }
    Some(col.into())
}
