//! Server Settings > Integrations: the webhooks of every channel (copy the
//! URL, delete) and the apps and bots added to the server (remove). A
//! webhook URL is a secret: it only ever goes to the clipboard. Webhooks are
//! created and renamed from the channel's own settings.

use iced::Task;

use super::{Confirm, ServerDone, ServerUi};
use crate::app::channel_settings::Fetch;
use crate::app::permissions::{MANAGE_GUILD, MANAGE_WEBHOOKS};
use crate::app::role_admin::SettingsPage;
use crate::app::{App, Message};
use crate::i18n::tr;
use crate::net::model::*;
use crate::net::rest::channel_settings::{Webhook, parse_webhook};
use crate::net::rest::server::{Integration, ServerHook};

#[derive(Debug, Clone, Default)]
pub struct IntegrationsState {
    /// `Idle` without the permission to see them.
    pub hooks: Fetch<ServerHook>,
    pub apps: Fetch<Integration>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IntegrationUi {
    CopyUrl(Snowflake),
    AskDeleteHook(Snowflake),
    AskRemove(Snowflake),
}

#[derive(Debug, Clone)]
pub enum IntegrationDone {
    Hooks(Result<Vec<ServerHook>, String>),
    Apps(Result<Vec<Integration>, String>),
    HookDeleted {
        id: Snowflake,
        result: Result<(), String>,
    },
    Removed {
        id: Snowflake,
        result: Result<(), String>,
    },
}

impl From<IntegrationUi> for ServerUi {
    fn from(u: IntegrationUi) -> Self {
        Self::Integrations(u)
    }
}

fn mock_hooks() -> Vec<ServerHook> {
    let v =
        serde_json::json!({"id": "7001", "type": 1, "name": "Build Bot", "token": "mock-token"});
    parse_webhook(&v)
        .map(|hook| ServerHook {
            hook,
            channel: None,
        })
        .into_iter()
        .collect()
}

fn mock_apps() -> Vec<Integration> {
    vec![Integration {
        id: Snowflake(7101),
        name: "Music Bot".into(),
        kind: "discord".into(),
    }]
}

impl App {
    pub(super) fn load_integrations(&mut self, g: GuildId) -> Task<Message> {
        let mut tasks = Vec::new();
        if self.chat.can_in_guild(g, MANAGE_WEBHOOKS) {
            self.admin.server.integrations.hooks = Fetch::Loading;
            tasks.push(self.server_call(
                g,
                mock_hooks(),
                move |rest| async move { rest.guild_webhooks(g).await },
                |r| ServerDone::Integrations(IntegrationDone::Hooks(r)),
            ));
        }
        if self.can_manage_guild(g) {
            self.admin.server.integrations.apps = Fetch::Loading;
            tasks.push(self.server_call(
                g,
                mock_apps(),
                move |rest| async move { rest.guild_integrations(g).await },
                |r| ServerDone::Integrations(IntegrationDone::Apps(r)),
            ));
        }
        Task::batch(tasks)
    }

    pub(super) fn update_integrations(&mut self, u: IntegrationUi) -> Task<Message> {
        if self.on_page(SettingsPage::Integrations).is_none() {
            return Task::none();
        }
        match u {
            IntegrationUi::CopyUrl(id) => {
                let url = match &self.admin.server.integrations.hooks {
                    Fetch::Ready(list) => list
                        .iter()
                        .find(|h| h.hook.id == id)
                        .and_then(|h| Webhook::url(&h.hook)),
                    _ => None,
                };
                if let Some(url) = url {
                    self.toast = Some(tr("Webhook URL copied. Keep it secret.").to_owned());
                    return iced::clipboard::write(url.expose().to_owned());
                }
            }
            IntegrationUi::AskDeleteHook(id) => self.ask(Confirm::DeleteServerHook(id)),
            IntegrationUi::AskRemove(id) => self.ask(Confirm::RemoveIntegration(id)),
        }
        Task::none()
    }

    pub(super) fn delete_server_hook(&mut self, g: GuildId, id: Snowflake) -> Task<Message> {
        if self.on_page(SettingsPage::Integrations) != Some(g)
            || !self.chat.can_in_guild(g, MANAGE_WEBHOOKS)
        {
            return Task::none();
        }
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.delete_webhook(id).await },
            move |result| ServerDone::Integrations(IntegrationDone::HookDeleted { id, result }),
        )
    }

    pub(super) fn remove_integration(&mut self, g: GuildId, id: Snowflake) -> Task<Message> {
        if self.on_page(SettingsPage::Integrations) != Some(g)
            || !self.chat.can_in_guild(g, MANAGE_GUILD)
        {
            return Task::none();
        }
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.delete_integration(g, id).await },
            move |result| ServerDone::Integrations(IntegrationDone::Removed { id, result }),
        )
    }

    pub(super) fn on_integrations_done(&mut self, d: IntegrationDone) {
        match d {
            IntegrationDone::Hooks(r) => {
                self.admin.server.integrations.hooks = match self.answered(r) {
                    Some(list) => Fetch::Ready(list),
                    None => Fetch::Idle,
                };
            }
            IntegrationDone::Apps(r) => {
                self.admin.server.integrations.apps = match self.answered(r) {
                    Some(list) => Fetch::Ready(list),
                    None => Fetch::Idle,
                };
            }
            IntegrationDone::HookDeleted { id, result } => {
                if self.answered(result).is_some()
                    && let Fetch::Ready(list) = &mut self.admin.server.integrations.hooks
                {
                    list.retain(|h| h.hook.id != id);
                }
            }
            IntegrationDone::Removed { id, result } => {
                if self.answered(result).is_some()
                    && let Fetch::Ready(list) = &mut self.admin.server.integrations.apps
                {
                    list.retain(|i| i.id != id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Ui;
    use crate::app::guild_admin::AdminUi;
    use crate::app::role_admin::RoleUi;
    use crate::mock::GUILD_GAMES;

    #[test]
    fn removing_asks_first_and_logs_no_secret() {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::OpenSettings(GUILD_GAMES))));
        let _ = a.update(Message::Ui(Ui::Roles(RoleUi::Page(
            SettingsPage::Integrations,
        ))));
        a.on_integrations_done(IntegrationDone::Hooks(Ok(mock_hooks())));
        assert!(!format!("{:?}", a.admin.server).contains("mock-token"));
        let id = Snowflake(7001);
        let _ = a.update_server(IntegrationUi::AskDeleteHook(id).into());
        assert_eq!(a.admin.server.confirm, Some(Confirm::DeleteServerHook(id)));
        assert!(!a.admin.server.busy);
    }
}
