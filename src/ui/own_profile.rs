//! The picture, colour and per-server parts of Settings > Profiles.

use iced::widget::{Space, button, column, pick_list, row, text, text_input};
use iced::{Alignment, Length, Padding};

use super::settings::{heading, note};
use super::theme;
use super::{El, ui};
use crate::app::own_profile::{OwnProfileUi, ServerChoice};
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

pub(super) fn pictures(app: &App) -> El<'_> {
    use OwnProfileUi as U;
    let state = &app.own_profile;
    let nitro = app.chat.premium_type == 2;
    let image = |which: ProfileImage, change: &'static str| -> El<'_> {
        row![
            action(app, change, U::PickImage(which), true),
            action(app, tr("Remove"), U::RemoveImage(which), false),
        ]
        .spacing(12)
        .into()
    };
    let mut col = column![
        heading(app, tr("AVATAR")),
        image(ProfileImage::Avatar, tr("Change Avatar")),
        heading(app, tr("BANNER COLOR")),
        row![
            field(app, "#5865F2", &state.accent, U::Accent).width(140),
            action(app, tr("Apply"), U::SaveAccent, true),
            action(app, tr("Remove"), U::RemoveAccent, false),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    ]
    .spacing(12);
    if nitro {
        col = col
            .push(heading(app, tr("PROFILE BANNER")))
            .push(image(ProfileImage::Banner, tr("Change Banner")))
            .push(heading(app, tr("PROFILE THEME")))
            .push(
                row![
                    field(app, "#5865F2", &state.theme_primary, U::ThemePrimary).width(140),
                    field(app, "#EB459E", &state.theme_accent, U::ThemeAccent).width(140),
                    action(app, tr("Apply"), U::SaveTheme, true),
                    action(app, tr("Remove"), U::RemoveTheme, false),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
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
