//! Settings > Profiles beyond the text fields: avatar, banner, colours and
//! the per-server profile. Everything is sent only from its own button.

use iced::Task;
use iced::widget::image::Handle;

use super::color::{parse_hex, theme_pair};
use super::settings::Category;
use super::{App, Done, Message, profile};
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

/// A picture read from disk: what to upload and how the card will draw it.
#[derive(Clone)]
pub struct PickedImage {
    uri: String,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl std::fmt::Debug for PickedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PickedImage")
    }
}

impl PickedImage {
    /// Checks the file and crops it, centred, to the shape of its slot.
    pub fn read(which: ProfileImage, bytes: &[u8]) -> Result<Self, String> {
        let uri = icon_data_uri(bytes).map_err(str::to_owned)?;
        let (w, h) = match which {
            ProfileImage::Avatar => (160, 160),
            ProfileImage::Banner => (600, 212),
        };
        let img = image::load_from_memory(bytes)
            .map_err(|_| tr("Pick a PNG, JPEG, GIF or WebP image.").to_owned())?
            .resize_to_fill(w, h, image::imageops::FilterType::Triangle)
            .to_rgba8();
        Ok(Self {
            uri,
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
        })
    }
}

/// A picture chosen but not uploaded yet.
#[derive(Clone)]
pub struct PendingImage {
    uri: String,
    pub handle: Handle,
}

impl std::fmt::Debug for PendingImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PendingImage")
    }
}

/// A colour of the main profile with its own field and picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorSlot {
    Accent,
    ThemePrimary,
    ThemeAccent,
}

#[derive(Debug, Default)]
pub struct OwnProfileState {
    /// The colour whose picker is open.
    pub picker: Option<ColorSlot>,
    /// A change is on its way.
    pub busy: bool,
    pub accent: String,
    pub theme_primary: String,
    pub theme_accent: String,
    pub server: Option<ServerForm>,
    pub new_avatar: Option<PendingImage>,
    pub new_banner: Option<PendingImage>,
    /// The preview shows the per-server profile: it was edited last.
    pub show_server: bool,
}

impl OwnProfileState {
    pub fn pending(&self, which: ProfileImage) -> Option<&PendingImage> {
        match which {
            ProfileImage::Avatar => self.new_avatar.as_ref(),
            ProfileImage::Banner => self.new_banner.as_ref(),
        }
    }

    fn pending_mut(&mut self, which: ProfileImage) -> &mut Option<PendingImage> {
        match which {
            ProfileImage::Avatar => &mut self.new_avatar,
            ProfileImage::Banner => &mut self.new_banner,
        }
    }

    /// The server form the preview follows, if it is the one being edited.
    pub fn previewed_server(&self) -> Option<&ServerForm> {
        self.server.as_ref().filter(|_| self.show_server)
    }
}

#[derive(Debug, Clone)]
pub enum OwnProfileUi {
    PickImage(ProfileImage),
    SaveImage(ProfileImage),
    DiscardImage(ProfileImage),
    /// Which profile the preview shows: the server one or the main one.
    Preview(bool),
    RemoveImage(ProfileImage),
    /// Opens the picker of a colour, or closes it if it is open.
    Picker(ColorSlot),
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
    Picked(ProfileImage, Option<Result<PickedImage, String>>),
    ImageSet(ProfileImage, Result<Option<String>, String>),
    ColorsSet(ColorChange, Result<(), String>),
    ServerLoaded(GuildId, Result<ServerProfile, String>),
    ServerSaved(GuildId, Result<ServerProfile, String>),
}

/// The colours that were sent.
#[derive(Debug, Clone, Copy)]
pub enum ColorChange {
    Accent(Option<u32>),
    Theme(Option<(u32, u32)>),
}

fn done(d: OwnProfileDone) -> Message {
    Message::Done(Done::OwnProfile(Box::new(d)))
}

impl App {
    /// Profile key of the preview card in Settings > Profiles.
    pub fn own_preview_key(&self) -> Option<profile::Key> {
        if !self.settings_open || self.settings.category() != Category::Profiles {
            return None;
        }
        let guild = self.own_profile.previewed_server().map(|f| f.server.id);
        Some((self.chat.me_id()?, guild))
    }

    /// Points the preview at the main or the server profile.
    pub(super) fn show_preview(&mut self, server: bool) -> Task<Message> {
        if self.own_profile.show_server == server {
            return Task::none();
        }
        self.own_profile.show_server = server;
        self.request_images()
    }

    pub(super) fn update_own_profile(&mut self, u: OwnProfileUi) -> Task<Message> {
        use OwnProfileUi as U;
        // The preview follows what is being edited.
        let shown = match &u {
            U::PickImage(_)
            | U::RemoveImage(_)
            | U::Picker(_)
            | U::Accent(_)
            | U::ThemePrimary(_)
            | U::ThemeAccent(_) => self.show_preview(false),
            U::ServerNick(_) | U::ServerPronouns(_) | U::ServerBio(_) => self.show_preview(true),
            _ => Task::none(),
        };
        let state = &mut self.own_profile;
        let task = match u {
            U::PickImage(which) => self.pick_profile_image(which),
            U::SaveImage(which) => match state.pending(which).map(|i| i.uri.clone()) {
                Some(uri) => self.send_profile_image(which, Some(uri)),
                None => Task::none(),
            },
            U::DiscardImage(which) => {
                if !state.busy {
                    *state.pending_mut(which) = None;
                }
                Task::none()
            }
            U::Preview(server) => self.show_preview(server),
            U::RemoveImage(which) => {
                if !state.busy {
                    *state.pending_mut(which) = None;
                }
                self.send_profile_image(which, None)
            }
            U::Picker(slot) => {
                state.picker = (state.picker != Some(slot)).then_some(slot);
                Task::none()
            }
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
            U::SaveTheme => match self.theme_to_save() {
                Some(c) => self.send_theme(Some(c)),
                None => self.bad_color(),
            },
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
        };
        Task::batch([shown, task])
    }

    /// Your saved accent and theme colours.
    pub fn saved_colors(&self) -> (Option<u32>, Option<(u32, u32)>) {
        let Some(me) = self.chat.me.as_ref() else {
            return (None, None);
        };
        let profile = self.profiles.get((me.id, None));
        (
            profile.and_then(|p| p.accent_color).or(me.accent_color),
            profile.and_then(|p| p.theme_colors),
        )
    }

    /// `None`: neither field was filled, or one is not a colour.
    fn theme_to_save(&self) -> Option<(u32, u32)> {
        let read = |s: &str| {
            if s.trim().is_empty() {
                Some(None)
            } else {
                parse_hex(s).map(Some)
            }
        };
        let first = read(&self.own_profile.theme_primary)?;
        let second = read(&self.own_profile.theme_accent)?;
        first.or(second)?;
        theme_pair(first, second, self.saved_colors().1)
    }

    fn bad_color(&mut self) -> Task<Message> {
        self.toast = Some(tr("Write the colour as #RRGGBB.").to_owned());
        Task::none()
    }

    fn pick_profile_image(&mut self, which: ProfileImage) -> Task<Message> {
        if self.own_profile.busy {
            return Task::none();
        }
        let pick = async move {
            let file = rfd::AsyncFileDialog::new()
                .add_filter(
                    "PNG, JPEG, GIF, WebP",
                    &["png", "jpg", "jpeg", "gif", "webp"],
                )
                .pick_file()
                .await?;
            let bytes = file.read().await;
            // Decoding a large picture would stall the interface.
            let read = tokio::task::spawn_blocking(move || PickedImage::read(which, &bytes));
            Some(read.await.unwrap_or_else(|e| Err(e.to_string())))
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
            let change = ColorChange::Accent(color);
            return Task::done(done(OwnProfileDone::ColorsSet(change, Ok(()))));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.set_accent_color(color)
                    .await
                    .map_err(|e| e.user_message())
            },
            move |r| done(OwnProfileDone::ColorsSet(ColorChange::Accent(color), r)),
        )
    }

    fn send_theme(&mut self, colors: Option<(u32, u32)>) -> Task<Message> {
        if self.own_profile.busy {
            return Task::none();
        }
        self.own_profile.busy = true;
        if self.cfg.mock {
            let change = ColorChange::Theme(colors);
            return Task::done(done(OwnProfileDone::ColorsSet(change, Ok(()))));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.set_theme_colors(colors)
                    .await
                    .map_err(|e| e.user_message())
            },
            move |r| done(OwnProfileDone::ColorsSet(ColorChange::Theme(colors), r)),
        )
    }

    fn open_server_profile(&mut self, server: ServerChoice) -> Task<Message> {
        let guild = server.id;
        self.own_profile.server = Some(ServerForm {
            server,
            fields: ServerProfile::default(),
            original: None,
        });
        self.own_profile.show_server = true;
        let Some(me) = self.chat.me_id() else {
            return Task::none();
        };
        let card = self.request_images();
        Task::batch([card, self.load_server_profile(me, guild)])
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
            OwnProfileDone::Picked(which, Some(Ok(i))) => {
                let handle = Handle::from_rgba(i.width, i.height, i.rgba);
                *self.own_profile.pending_mut(which) = Some(PendingImage { uri: i.uri, handle });
            }
            OwnProfileDone::ImageSet(which, r) => {
                self.own_profile.busy = false;
                match r {
                    Ok(hash) => {
                        *self.own_profile.pending_mut(which) = None;
                        if let Some(me) = self.chat.me_id() {
                            self.profiles.patch(me, |p| match which {
                                ProfileImage::Avatar => p.user.avatar = hash.clone(),
                                ProfileImage::Banner => p.banner = hash.clone(),
                            });
                        }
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
            OwnProfileDone::ColorsSet(change, r) => {
                self.own_profile.busy = false;
                match r {
                    Ok(()) => {
                        self.apply_colors(change);
                        self.toast = Some(tr("Profile updated.").to_owned());
                        return self.request_images();
                    }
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

    /// Shows saved colours at once; a removed one also empties its field,
    /// which would otherwise keep showing in the preview.
    fn apply_colors(&mut self, change: ColorChange) {
        let Some(me) = self.chat.me_id() else {
            return;
        };
        match change {
            ColorChange::Accent(c) => {
                if c.is_none() {
                    self.own_profile.accent.clear();
                }
                if let Some(u) = self.chat.me.as_mut() {
                    u.accent_color = c;
                }
                self.profiles.patch(me, |p| {
                    p.accent_color = c;
                    p.user.accent_color = c;
                });
            }
            ColorChange::Theme(c) => {
                if c.is_none() {
                    self.own_profile.theme_primary.clear();
                    self.own_profile.theme_accent.clear();
                }
                self.profiles.patch(me, |p| p.theme_colors = c);
            }
        }
    }

    fn profile_failed(&mut self, e: &str) {
        self.toast = Some(trf(tr("Could not update your profile: {e}"), &[("e", &e)]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Ui;
    use crate::app::settings::SettingsUi;

    fn settings_on_profiles() -> App {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::OpenSettings));
        let select = SettingsUi::Select(Category::Profiles);
        let _ = a.update(Message::Ui(Ui::Settings(select)));
        a
    }

    fn edit(a: &mut App, u: OwnProfileUi) {
        let _ = a.update(Message::Ui(Ui::OwnProfile(u)));
    }

    #[test]
    fn preview_follows_the_profile_being_edited() {
        let mut a = settings_on_profiles();
        let me = a.chat.me_id().unwrap();
        assert_eq!(a.own_preview_key(), Some((me, None)));
        let guild = a.chat.guilds[0].id;
        let name = a.chat.guilds[0].name.clone();
        edit(
            &mut a,
            OwnProfileUi::Server(ServerChoice { id: guild, name }),
        );
        assert_eq!(a.own_preview_key(), Some((me, Some(guild))));
        let _ = crate::ui::view(&a);
        let typed = SettingsUi::ProfilePronouns("they".into());
        let _ = a.update(Message::Ui(Ui::Settings(typed)));
        assert_eq!(a.own_preview_key(), Some((me, None)));
        edit(&mut a, OwnProfileUi::ServerNick("Crab".into()));
        assert_eq!(a.own_preview_key(), Some((me, Some(guild))));
        let _ = a.update(Message::Ui(Ui::Escape));
        assert_eq!(a.own_preview_key(), None);
    }

    #[test]
    fn picked_colors_wait_for_apply() {
        let mut a = settings_on_profiles();
        edit(&mut a, OwnProfileUi::Picker(ColorSlot::Accent));
        assert_eq!(a.own_profile.picker, Some(ColorSlot::Accent));
        edit(&mut a, OwnProfileUi::Accent("#112233".into()));
        let _ = crate::ui::view(&a);
        assert!(!a.own_profile.busy);
        assert_ne!(a.saved_colors().0, Some(0x112233));
        edit(&mut a, OwnProfileUi::Picker(ColorSlot::Accent));
        assert_eq!(a.own_profile.picker, None);

        assert_eq!(a.theme_to_save(), None);
        edit(&mut a, OwnProfileUi::ThemePrimary("#445566".into()));
        let pair = a.theme_to_save().unwrap();
        assert_eq!(pair.0, 0x445566);
        edit(&mut a, OwnProfileUi::ThemeAccent("#77".into()));
        assert_eq!(a.theme_to_save(), None);
    }

    #[test]
    fn a_chosen_picture_waits_for_save() {
        let mut a = settings_on_profiles();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(8, 4)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let which = ProfileImage::Avatar;
        let picked = PickedImage::read(which, png.get_ref()).unwrap();
        assert_eq!((picked.width, picked.height), (160, 160));
        assert!(PickedImage::read(which, b"text").is_err());
        let _ = a.on_own_profile_done(OwnProfileDone::Picked(which, Some(Ok(picked))));
        assert!(a.own_profile.pending(which).is_some() && !a.own_profile.busy);
        let _ = crate::ui::view(&a);
        edit(&mut a, OwnProfileUi::DiscardImage(which));
        assert!(a.own_profile.pending(which).is_none());
    }
}
