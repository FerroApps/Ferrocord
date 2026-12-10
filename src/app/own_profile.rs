//! Settings > Profiles beyond the text fields: avatar, banner, colours and
//! the per-server profile. Everything is sent only from its own button.

use iced::Task;

use super::{App, Done, Message};
use crate::i18n::{tr, trf};
use crate::net::extras::icon_data_uri;
use crate::net::model::{GuildId, UserId};
use crate::net::rest::{ProfileImage, ServerProfile};

pub const NICK_MAX: usize = 32;

/// A server in the per-server profile picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerChoice {
    pub id: GuildId,
    pub name: String,
}

impl std::fmt::Display for ServerChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// The per-server profile being edited.
#[derive(Debug, Clone)]
pub struct ServerForm {
    pub server: ServerChoice,
    pub fields: ServerProfile,
    /// As read from Discord; `None` while loading.
    pub original: Option<ServerProfile>,
}

impl ServerForm {
    pub fn dirty(&self) -> bool {
        self.original.as_ref().is_some_and(|o| *o != self.fields)
    }
}

#[derive(Debug, Default)]
pub struct OwnProfileState {
    /// A change is on its way.
    pub busy: bool,
    pub accent: String,
    pub theme_primary: String,
    pub theme_accent: String,
    pub server: Option<ServerForm>,
}

/// `#RRGGBB` (the `#` is optional).
pub fn parse_hex(s: &str) -> Option<u32> {
    let s = s.trim().trim_start_matches('#');
    (s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(s, 16).ok())
        .flatten()
}

#[derive(Debug, Clone)]
pub enum OwnProfileUi {
    PickImage(ProfileImage),
    RemoveImage(ProfileImage),
    Accent(String),
    SaveAccent,
    RemoveAccent,
    ThemePrimary(String),
    ThemeAccent(String),
    SaveTheme,
    RemoveTheme,
    Server(ServerChoice),
    ServerNick(String),
    ServerPronouns(String),
    ServerBio(String),
    SaveServer,
}

#[derive(Debug, Clone)]
pub enum OwnProfileDone {
    /// `None`: the file dialog was cancelled.
    Picked(ProfileImage, Option<Result<String, String>>),
    ImageSet(ProfileImage, Result<Option<String>, String>),
    ColorsSet(Result<(), String>),
    ServerLoaded(GuildId, Result<ServerProfile, String>),
    ServerSaved(GuildId, Result<ServerProfile, String>),
}

fn done(d: OwnProfileDone) -> Message {
    Message::Done(Done::OwnProfile(Box::new(d)))
}

impl App {
    pub(super) fn update_own_profile(&mut self, u: OwnProfileUi) -> Task<Message> {
        use OwnProfileUi as U;
        let state = &mut self.own_profile;
        match u {
            U::PickImage(which) => self.pick_profile_image(which),
            U::RemoveImage(which) => self.send_profile_image(which, None),
            U::Accent(s) => {
                state.accent = s.chars().take(7).collect();
                Task::none()
            }
            U::ThemePrimary(s) => {
                state.theme_primary = s.chars().take(7).collect();
                Task::none()
            }
            U::ThemeAccent(s) => {
                state.theme_accent = s.chars().take(7).collect();
                Task::none()
            }
            U::SaveAccent => match parse_hex(&state.accent) {
                Some(c) => self.send_accent(Some(c)),
                None => self.bad_color(),
            },
            U::RemoveAccent => self.send_accent(None),
            U::SaveTheme => {
                let a = parse_hex(&state.theme_primary);
                match a.zip(parse_hex(&state.theme_accent)) {
                    Some(c) => self.send_theme(Some(c)),
                    None => self.bad_color(),
                }
            }
            U::RemoveTheme => self.send_theme(None),
            U::Server(choice) => self.open_server_profile(choice),
            U::ServerNick(s) => {
                if let Some(f) = state.server.as_mut() {
                    f.fields.nick = s.chars().take(NICK_MAX).collect();
                }
                Task::none()
            }
            U::ServerPronouns(s) => {
                if let Some(f) = state.server.as_mut() {
                    f.fields.pronouns = s.chars().take(super::settings::PRONOUNS_MAX).collect();
                }
                Task::none()
            }
            U::ServerBio(s) => {
                if let Some(f) = state.server.as_mut() {
                    f.fields.bio = s.chars().take(super::settings::BIO_MAX).collect();
                }
                Task::none()
            }
            U::SaveServer => self.save_server_profile(),
        }
    }

    fn bad_color(&mut self) -> Task<Message> {
        self.toast = Some(tr("Write the colour as #RRGGBB.").to_owned());
        Task::none()
    }

    fn pick_profile_image(&mut self, which: ProfileImage) -> Task<Message> {
        if self.own_profile.busy || self.cfg.mock {
            return Task::none();
        }
        let pick = async {
            let file = rfd::AsyncFileDialog::new()
                .add_filter(
                    "PNG, JPEG, GIF, WebP",
                    &["png", "jpg", "jpeg", "gif", "webp"],
                )
                .pick_file()
                .await?;
            let bytes = file.read().await;
            Some(icon_data_uri(&bytes).map_err(str::to_owned))
        };
        Task::perform(pick, move |r| done(OwnProfileDone::Picked(which, r)))
    }

    fn send_profile_image(&mut self, which: ProfileImage, uri: Option<String>) -> Task<Message> {
        if self.own_profile.busy {
            return Task::none();
        }
        self.own_profile.busy = true;
        if self.cfg.mock {
            return Task::done(done(OwnProfileDone::ImageSet(which, Ok(None))));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.set_profile_image(which, uri.as_deref())
                    .await
                    .map_err(|e| e.user_message())
            },
            move |r| done(OwnProfileDone::ImageSet(which, r)),
        )
    }

    fn send_accent(&mut self, color: Option<u32>) -> Task<Message> {
        if self.own_profile.busy {
            return Task::none();
        }
        self.own_profile.busy = true;
        if self.cfg.mock {
            return Task::done(done(OwnProfileDone::ColorsSet(Ok(()))));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.set_accent_color(color)
                    .await
                    .map_err(|e| e.user_message())
            },
            |r| done(OwnProfileDone::ColorsSet(r)),
        )
    }

    fn send_theme(&mut self, colors: Option<(u32, u32)>) -> Task<Message> {
        if self.own_profile.busy {
            return Task::none();
        }
        self.own_profile.busy = true;
        if self.cfg.mock {
            return Task::done(done(OwnProfileDone::ColorsSet(Ok(()))));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.set_theme_colors(colors)
                    .await
                    .map_err(|e| e.user_message())
            },
            |r| done(OwnProfileDone::ColorsSet(r)),
        )
    }

    fn open_server_profile(&mut self, server: ServerChoice) -> Task<Message> {
        let guild = server.id;
        self.own_profile.server = Some(ServerForm {
            server,
            fields: ServerProfile::default(),
            original: None,
        });
        let Some(me) = self.chat.me_id() else {
            return Task::none();
        };
        self.load_server_profile(me, guild)
    }

    fn load_server_profile(&mut self, me: UserId, guild: GuildId) -> Task<Message> {
        if self.cfg.mock {
            return Task::done(done(OwnProfileDone::ServerLoaded(
                guild,
                Ok(ServerProfile::default()),
            )));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.server_profile(me, guild)
                    .await
                    .map_err(|e| e.user_message())
            },
            move |r| done(OwnProfileDone::ServerLoaded(guild, r)),
        )
    }

    fn save_server_profile(&mut self) -> Task<Message> {
        let Some(form) = self.own_profile.server.as_ref().filter(|f| f.dirty()) else {
            return Task::none();
        };
        let Some(old) = form.original.clone() else {
            return Task::none();
        };
        if self.own_profile.busy {
            return Task::none();
        }
        let (guild, new) = (form.server.id, form.fields.clone());
        self.own_profile.busy = true;
        if self.cfg.mock {
            return Task::done(done(OwnProfileDone::ServerSaved(guild, Ok(new))));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.save_server_profile(guild, &new, &old)
                    .await
                    .map(|()| new)
                    .map_err(|e| e.user_message())
            },
            move |r| done(OwnProfileDone::ServerSaved(guild, r)),
        )
    }

    pub(super) fn on_own_profile_done(&mut self, d: OwnProfileDone) -> Task<Message> {
        match d {
            OwnProfileDone::Picked(_, None) => {}
            OwnProfileDone::Picked(_, Some(Err(e))) => self.toast = Some(e),
            OwnProfileDone::Picked(which, Some(Ok(uri))) => {
                return self.send_profile_image(which, Some(uri));
            }
            OwnProfileDone::ImageSet(which, r) => {
                self.own_profile.busy = false;
                match r {
                    Ok(hash) => {
                        if let Some(me) = self.chat.me.as_mut() {
                            match which {
                                ProfileImage::Avatar => me.avatar = hash,
                                ProfileImage::Banner => me.banner = hash,
                            }
                            let me = me.clone();
                            self.chat.users.insert(me.id, me);
                        }
                        self.toast = Some(tr("Profile updated.").to_owned());
                        return self.request_images();
                    }
                    Err(e) => self.profile_failed(&e),
                }
            }
            OwnProfileDone::ColorsSet(r) => {
                self.own_profile.busy = false;
                match r {
                    Ok(()) => self.toast = Some(tr("Profile updated.").to_owned()),
                    Err(e) => self.profile_failed(&e),
                }
            }
            OwnProfileDone::ServerLoaded(guild, r) => {
                let form = self
                    .own_profile
                    .server
                    .as_mut()
                    .filter(|f| f.server.id == guild);
                if let Some(f) = form {
                    match r {
                        Ok(p) => {
                            f.fields = p.clone();
                            f.original = Some(p);
                        }
                        Err(e) => {
                            self.own_profile.server = None;
                            self.profile_failed(&e);
                        }
                    }
                }
            }
            OwnProfileDone::ServerSaved(guild, r) => {
                self.own_profile.busy = false;
                match r {
                    Ok(saved) => {
                        let form = self
                            .own_profile
                            .server
                            .as_mut()
                            .filter(|f| f.server.id == guild);
                        if let Some(f) = form {
                            f.original = Some(saved);
                        }
                        self.toast = Some(tr("Profile updated.").to_owned());
                    }
                    Err(e) => self.profile_failed(&e),
                }
            }
        }
        Task::none()
    }

    fn profile_failed(&mut self, e: &str) {
        self.toast = Some(trf(tr("Could not update your profile: {e}"), &[("e", &e)]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_six_hex_digits() {
        assert_eq!(parse_hex("#5865F2"), Some(0x5865F2));
        assert_eq!(parse_hex(" 000000 "), Some(0));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("+12345"), None);
        assert_eq!(parse_hex("zzzzzz"), None);
    }
}
