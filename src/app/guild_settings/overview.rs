//! Server Overview beyond name and icon: description, inactive and system
//! channels, default notifications, banner and invite splash. They are
//! fetched when the page opens and saved with the same "Save Changes".

use iced::Task;

use super::{ServerDone, ServerUi};
use crate::app::guild_admin::{IconChange, SettingsForm};
use crate::app::{App, Done, Message};
use crate::i18n::tr;
use crate::net::model::*;
use crate::net::rest::server::GuildInfo;

/// Longest server description Discord accepts.
pub const DESCRIPTION_MAX: usize = 120;

/// Inactivity before a member is moved to the inactive channel, in seconds.
pub const AFK_TIMEOUTS: [(u32, &str); 5] = [
    (60, "1 minute"),
    (5 * 60, "5 minutes"),
    (15 * 60, "15 minutes"),
    (30 * 60, "30 minutes"),
    (60 * 60, "1 hour"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum OverviewUi {
    Description(String),
    AfkChannel(Option<ChannelId>),
    AfkTimeout(u32),
    SystemChannel(Option<ChannelId>),
    /// 0 = every message, 1 = only @mentions.
    Notifications(u8),
    /// `true` is the invite splash, `false` the banner.
    PickImage(bool),
    RemoveImage(bool),
}

#[derive(Debug, Clone)]
pub enum OverviewDone {
    Info(Result<GuildInfo, String>),
    Picked {
        splash: bool,
        picked: Option<Result<(std::path::PathBuf, String), String>>,
    },
}

impl From<OverviewUi> for ServerUi {
    fn from(u: OverviewUi) -> Self {
        Self::Overview(u)
    }
}

fn mock_info() -> GuildInfo {
    GuildInfo {
        description: "Friday games and snacks".into(),
        afk_timeout: 300,
        notifications: 1,
        ..Default::default()
    }
}

fn image_slot(f: &mut SettingsForm, splash: bool) -> &mut IconChange {
    if splash { &mut f.splash } else { &mut f.banner }
}

impl App {
    pub(super) fn load_guild_info(&mut self, g: GuildId) -> Task<Message> {
        self.server_call(
            g,
            mock_info(),
            move |rest| async move { rest.guild_info(g).await },
            |r| ServerDone::Overview(OverviewDone::Info(r)),
        )
    }

    pub(super) fn update_overview(&mut self, u: OverviewUi) -> Task<Message> {
        let Some(g) = self
            .open_settings_guild()
            .filter(|g| self.can_manage_guild(*g))
        else {
            return Task::none();
        };
        let mock = self.cfg.mock;
        let Some(f) = self.admin.settings.as_mut().filter(|f| !f.busy) else {
            return Task::none();
        };
        // Nothing to edit until the current values are known.
        if f.info.is_none() {
            return Task::none();
        }
        f.error = None;
        match u {
            OverviewUi::Description(s) => {
                f.draft.description = s.chars().take(DESCRIPTION_MAX).collect();
            }
            OverviewUi::AfkChannel(c) => f.draft.afk_channel = c,
            OverviewUi::AfkTimeout(s) => f.draft.afk_timeout = s,
            OverviewUi::SystemChannel(c) => f.draft.system_channel = c,
            OverviewUi::Notifications(n) => f.draft.notifications = n,
            OverviewUi::PickImage(splash) => {
                if !mock {
                    let title = if splash {
                        tr("Choose an invite background")
                    } else {
                        tr("Choose a server banner")
                    };
                    return Task::perform(
                        crate::app::features::pick_image_file(title),
                        move |picked| {
                            Message::Done(Done::Server {
                                guild: g,
                                done: ServerDone::Overview(OverviewDone::Picked { splash, picked }),
                            })
                        },
                    );
                }
            }
            OverviewUi::RemoveImage(splash) => {
                let stored = f
                    .info
                    .as_ref()
                    .is_some_and(|i| if splash { i.splash } else { i.banner });
                *image_slot(f, splash) = if stored {
                    IconChange::Remove
                } else {
                    IconChange::Keep
                };
            }
        }
        Task::none()
    }

    pub(super) fn on_overview_done(&mut self, d: OverviewDone) {
        let Some(f) = self.admin.settings.as_mut() else {
            return;
        };
        match d {
            OverviewDone::Info(Ok(info)) => {
                f.draft = info.clone();
                f.info = Some(info);
                f.banner = IconChange::Keep;
                f.splash = IconChange::Keep;
            }
            OverviewDone::Info(Err(e)) => f.error = Some(e),
            OverviewDone::Picked { splash, picked } => match picked {
                Some(Ok((path, uri))) => {
                    *image_slot(f, splash) = IconChange::Set { path, uri };
                    f.error = None;
                }
                Some(Err(e)) => f.error = Some(e),
                None => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Ui;
    use crate::app::guild_admin::AdminUi;
    use crate::mock::GUILD_GAMES;

    #[test]
    fn only_what_changed_is_saved() {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::OpenSettings(GUILD_GAMES))));
        a.on_overview_done(OverviewDone::Info(Ok(mock_info())));
        assert!(!a.admin.settings.as_ref().is_some_and(|f| f.dirty()));
        let _ = a.update_server(OverviewUi::Notifications(0).into());
        let _ = a.update_server(OverviewUi::Description("Board games".into()).into());
        let edit = a.admin.settings.as_ref().map(|f| f.edit()).unwrap();
        assert_eq!(edit.notifications, Some(0));
        assert_eq!(edit.description.as_deref(), Some("Board games"));
        assert_eq!(edit.afk_timeout, None);
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::Reset)));
        assert!(!a.admin.settings.as_ref().is_some_and(|f| f.dirty()));
    }
}
