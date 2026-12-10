//! Settings > Authorized Apps and Devices. Nothing here changes by itself:
//! revoking an app or logging a device out takes a click and then a
//! confirmation.

use iced::Task;

use super::settings::Category;
use super::{App, Done, Message};
use crate::i18n::{tr, trf};
use crate::net::model::Snowflake;
use crate::net::rest::{AuthorizedApp, DeviceSession};

/// The action waiting for a confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    Revoke { id: Snowflake, name: String },
    LogOut { id_hashes: Vec<String> },
}

#[derive(Debug, Default)]
pub struct AccessState {
    /// This client's own session (READY `auth_session_id_hash`).
    pub current_session: String,
    pub apps: Option<Result<Vec<AuthorizedApp>, String>>,
    pub sessions: Option<Result<Vec<DeviceSession>, String>>,
    pub confirm: Option<Confirm>,
    /// A confirmed action is on its way.
    pub busy: bool,
}

impl AccessState {
    /// Every known device but this one; empty when Ferrocord does not know
    /// which one it is.
    pub fn other_sessions(&self) -> Vec<String> {
        if self.current_session.is_empty() {
            return Vec::new();
        }
        self.sessions
            .iter()
            .flatten()
            .flatten()
            .filter(|s| s.id_hash != self.current_session)
            .map(|s| s.id_hash.clone())
            .collect()
    }
}

#[derive(Debug, Clone)]
pub enum AccessUi {
    Ask(Confirm),
    Cancel,
    /// The button of the confirmation.
    Confirm,
}

#[derive(Debug, Clone)]
pub enum AccessDone {
    Apps(Result<Vec<AuthorizedApp>, String>),
    Sessions(Result<Vec<DeviceSession>, String>),
    Revoked {
        id: Snowflake,
        result: Result<(), String>,
    },
    LoggedOut {
        id_hashes: Vec<String>,
        result: Result<(), String>,
    },
}

fn done(d: AccessDone) -> Message {
    Message::Done(Done::Access(Box::new(d)))
}

impl App {
    /// Reads the list of the page being opened.
    pub(super) fn open_access_page(&mut self, c: Category) -> Task<Message> {
        self.access.confirm = None;
        if self.cfg.mock {
            self.mock_access();
            return Task::none();
        }
        let rest = self.rest.clone();
        match c {
            Category::AuthorizedApps => Task::perform(
                async move { rest.authorized_apps().await.map_err(|e| e.user_message()) },
                |r| done(AccessDone::Apps(r)),
            ),
            Category::Devices => Task::perform(
                async move { rest.device_sessions().await.map_err(|e| e.user_message()) },
                |r| done(AccessDone::Sessions(r)),
            ),
            _ => Task::none(),
        }
    }

    pub(super) fn mock_access(&mut self) {
        self.access.current_session = "this".into();
        self.access.apps.get_or_insert_with(|| {
            Ok(vec![AuthorizedApp {
                id: Snowflake(900),
                name: "Crab Stats".into(),
                description: "Charts for your server.".into(),
                scopes: vec!["identify".into(), "guilds".into()],
            }])
        });
        self.access.sessions.get_or_insert_with(|| {
            let device = |id: &str, os: &str, platform: &str| DeviceSession {
                id_hash: id.into(),
                os: os.into(),
                platform: platform.into(),
                location: "Springfield".into(),
                last_used_ms: None,
            };
            Ok(vec![
                device("this", "Linux", "Discord Client"),
                device("phone", "Android", "Discord Android"),
            ])
        });
    }

    pub(super) fn update_access(&mut self, u: AccessUi) -> Task<Message> {
        match u {
            AccessUi::Ask(c) => {
                if !self.access.busy {
                    self.access.confirm = Some(c);
                }
                Task::none()
            }
            AccessUi::Cancel => {
                self.access.confirm = None;
                Task::none()
            }
            AccessUi::Confirm => self.run_access_action(),
        }
    }

    fn run_access_action(&mut self) -> Task<Message> {
        let Some(c) = self.access.confirm.take() else {
            return Task::none();
        };
        self.access.busy = true;
        let rest = self.rest.clone();
        match c {
            Confirm::Revoke { id, .. } => {
                if self.cfg.mock {
                    return Task::done(done(AccessDone::Revoked { id, result: Ok(()) }));
                }
                Task::perform(
                    async move { rest.revoke_app(id).await.map_err(|e| e.user_message()) },
                    move |result| done(AccessDone::Revoked { id, result }),
                )
            }
            Confirm::LogOut { id_hashes } => {
                if self.cfg.mock {
                    return Task::done(done(AccessDone::LoggedOut {
                        id_hashes,
                        result: Ok(()),
                    }));
                }
                let sent = id_hashes.clone();
                Task::perform(
                    async move {
                        rest.log_out_sessions(&sent)
                            .await
                            .map_err(|e| e.user_message())
                    },
                    move |result| {
                        done(AccessDone::LoggedOut {
                            id_hashes: id_hashes.clone(),
                            result,
                        })
                    },
                )
            }
        }
    }

    pub(super) fn on_access_done(&mut self, d: AccessDone) -> Task<Message> {
        match d {
            AccessDone::Apps(r) => self.access.apps = Some(r),
            AccessDone::Sessions(r) => self.access.sessions = Some(r),
            AccessDone::Revoked { id, result } => {
                self.access.busy = false;
                match result {
                    Ok(()) => {
                        if let Some(Ok(apps)) = self.access.apps.as_mut() {
                            apps.retain(|a| a.id != id);
                        }
                    }
                    Err(e) => {
                        self.toast = Some(trf(tr("Could not remove the app: {e}"), &[("e", &e)]));
                    }
                }
            }
            AccessDone::LoggedOut { id_hashes, result } => {
                self.access.busy = false;
                match result {
                    Ok(()) => {
                        if let Some(Ok(list)) = self.access.sessions.as_mut() {
                            list.retain(|s| !id_hashes.contains(&s.id_hash));
                        }
                    }
                    Err(e) => {
                        self.toast = Some(trf(
                            tr(
                                "Discord did not log the device out ({e}). If it asks for your password or a security code, do it in the official app.",
                            ),
                            &[("e", &e)],
                        ));
                    }
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Ui;
    use crate::app::settings::SettingsUi;
    use crate::config::Config;

    fn send(a: &mut App, u: AccessUi) {
        let _ = a.update(Message::Ui(Ui::Access(u)));
    }

    #[test]
    fn nothing_is_revoked_without_a_confirmation() {
        let mut a = App::boot(Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::OpenSettings));
        let _ = a.update(Message::Ui(Ui::Settings(SettingsUi::Select(
            Category::AuthorizedApps,
        ))));
        let count = |a: &App| match &a.access.apps {
            Some(Ok(l)) => l.len(),
            _ => 0,
        };
        assert_eq!(count(&a), 1);
        // Confirming with nothing asked does nothing.
        send(&mut a, AccessUi::Confirm);
        assert!(!a.access.busy);
        let ask = Confirm::Revoke {
            id: Snowflake(900),
            name: "Crab Stats".into(),
        };
        send(&mut a, AccessUi::Ask(ask));
        // Escape cancels the confirmation, not the settings.
        let _ = a.update(Message::Ui(Ui::Escape));
        assert!(a.access.confirm.is_none() && a.settings_open);
        assert_eq!(count(&a), 1);
    }

    #[test]
    fn this_device_is_never_among_the_others() {
        let mut a = App::boot(Config::for_tests()).0;
        a.mock_access();
        assert_eq!(a.access.other_sessions(), ["phone".to_owned()]);
        a.access.current_session.clear();
        assert!(a.access.other_sessions().is_empty());
    }
}
