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

/// How long a pause of invites or direct messages lasts.
const PAUSE_MS: u64 = 24 * 60 * 60 * 1000;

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
    /// Safety: how verified members must be to talk.
    Verification(u8),
    /// Safety: whose media Discord scans.
    ContentFilter(u8),
    /// Safety: pauses new invites for a day, or resumes them. Sent at once.
    PauseInvites(bool),
    /// Safety: the same for direct messages between members.
    PauseDms(bool),
}

#[derive(Debug, Clone)]
pub enum OverviewDone {
    Info(Result<GuildInfo, String>),
    Paused {
        invites: Option<u64>,
        dms: Option<u64>,
        result: Result<(), String>,
    },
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
            OverviewUi::Verification(v) => f.draft.verification = v,
            OverviewUi::ContentFilter(c) => f.draft.content_filter = c,
            OverviewUi::PauseInvites(on) => return self.pause(g, true, on),
            OverviewUi::PauseDms(on) => return self.pause(g, false, on),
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

    /// Pauses or resumes invites (`invites`) or direct messages.
    fn pause(&mut self, g: GuildId, invites: bool, on: bool) -> Task<Message> {
        if self.admin.server.busy {
            return Task::none();
        }
        let Some(info) = self.admin.settings.as_ref().and_then(|f| f.info.as_ref()) else {
            return Task::none();
        };
        let now = crate::mock::now_ms();
        // The other pause is sent as it is.
        let running = |until: Option<u64>| until.filter(|t| *t > now);
        let until = on.then_some(now + PAUSE_MS);
        let (inv, dms) = if invites {
            (until, running(info.dms_paused_ms))
        } else {
            (running(info.invites_paused_ms), until)
        };
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.set_incident_actions(g, inv, dms).await },
            move |result| {
                ServerDone::Overview(OverviewDone::Paused {
                    invites: inv,
                    dms,
                    result,
                })
            },
        )
    }

    pub(super) fn on_overview_done(&mut self, d: OverviewDone) {
        if let OverviewDone::Paused {
            invites,
            dms,
            result,
        } = d
        {
            if self.answered(result).is_some()
                && let Some(f) = self.admin.settings.as_mut()
            {
                for info in f.info.iter_mut().chain([&mut f.draft]) {
                    info.invites_paused_ms = invites;
                    info.dms_paused_ms = dms;
                }
            }
            return;
        }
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
            // Handled above.
            OverviewDone::Paused { .. } => {}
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
