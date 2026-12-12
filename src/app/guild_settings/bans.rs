//! Server Settings > Bans: who is banned, and lifting a ban.

use iced::Task;

use super::{Confirm, ServerDone, ServerUi};
use crate::app::channel_settings::Fetch;
use crate::app::role_admin::SettingsPage;
use crate::app::{App, Message};
use crate::net::model::*;
use crate::net::rest::server::Ban;

/// Longest text of a list filter.
pub(super) const FILTER_MAX: usize = 100;

#[derive(Debug, Clone, Default)]
pub struct BansState {
    pub list: Fetch<Ban>,
    pub filter: String,
}

impl BansState {
    /// The bans the filter keeps (name, username or id).
    pub fn shown(&self) -> Vec<&Ban> {
        let Fetch::Ready(list) = &self.list else {
            return vec![];
        };
        let q = self.filter.trim().to_lowercase();
        list.iter()
            .filter(|b| {
                q.is_empty()
                    || b.name.to_lowercase().contains(&q)
                    || b.username.to_lowercase().contains(&q)
                    || b.user.to_string() == q
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BanUi {
    Filter(String),
    AskUnban(UserId),
}

#[derive(Debug, Clone)]
pub enum BanDone {
    List(Result<Vec<Ban>, String>),
    Unbanned {
        user: UserId,
        result: Result<(), String>,
    },
}

fn mock_bans() -> Vec<Ban> {
    let ban = |id: u64, name: &str, reason: Option<&str>| Ban {
        user: Snowflake(id),
        name: name.to_owned(),
        username: name.to_lowercase(),
        reason: reason.map(str::to_owned),
    };
    vec![
        ban(9001, "Spammer", Some("Posting ads")),
        ban(9002, "Troll", None),
    ]
}

impl App {
    pub(super) fn load_bans(&mut self, g: GuildId) -> Task<Message> {
        self.admin.server.bans.list = Fetch::Loading;
        self.server_call(
            g,
            mock_bans(),
            move |rest| async move { rest.guild_bans(g).await },
            |r| ServerDone::Bans(BanDone::List(r)),
        )
    }

    pub(super) fn update_bans(&mut self, u: BanUi) -> Task<Message> {
        if self.on_page(SettingsPage::Bans).is_none() {
            return Task::none();
        }
        match u {
            BanUi::Filter(s) => {
                self.admin.server.bans.filter = s.chars().take(FILTER_MAX).collect();
            }
            BanUi::AskUnban(user) => self.ask(Confirm::Unban(user)),
        }
        Task::none()
    }

    pub(super) fn unban(&mut self, g: GuildId, user: UserId) -> Task<Message> {
        if self.on_page(SettingsPage::Bans) != Some(g) {
            return Task::none();
        }
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.unban(g, user).await },
            move |result| ServerDone::Bans(BanDone::Unbanned { user, result }),
        )
    }

    pub(super) fn on_bans_done(&mut self, d: BanDone) {
        match d {
            BanDone::List(r) => {
                self.admin.server.bans.list = match self.answered(r) {
                    Some(list) => Fetch::Ready(list),
                    None => Fetch::Idle,
                };
            }
            BanDone::Unbanned { user, result } => {
                if self.answered(result).is_some()
                    && let Fetch::Ready(list) = &mut self.admin.server.bans.list
                {
                    list.retain(|b| b.user != user);
                }
            }
        }
    }
}

/// The message a bans page row sends.
impl From<BanUi> for ServerUi {
    fn from(u: BanUi) -> Self {
        Self::Bans(u)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Ui;
    use crate::app::guild_admin::AdminUi;
    use crate::app::role_admin::RoleUi;
    use crate::mock::GUILD_GAMES;

    fn app() -> App {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::OpenSettings(GUILD_GAMES))));
        let _ = a.update(Message::Ui(Ui::Roles(RoleUi::Page(SettingsPage::Bans))));
        a.on_bans_done(BanDone::List(Ok(mock_bans())));
        a
    }

    #[test]
    fn unbanning_asks_first_and_removes_the_row() {
        let mut a = app();
        let user = Snowflake(9001);
        let _ = a.update_server(BanUi::AskUnban(user).into());
        assert_eq!(a.admin.server.confirm, Some(Confirm::Unban(user)));
        assert!(!a.admin.server.busy, "nothing is sent before confirming");
        // Escape closes the question, not the screen.
        let _ = a.update(Message::Ui(Ui::Escape));
        assert!(a.admin.server.confirm.is_none());
        assert!(a.admin.settings.is_some());
        let _ = a.update_server(BanUi::AskUnban(user).into());
        let _ = a.update_server(ServerUi::Confirm);
        assert!(a.admin.server.busy);
        a.on_bans_done(BanDone::Unbanned {
            user,
            result: Ok(()),
        });
        assert_eq!(a.admin.server.bans.shown().len(), 1);
    }

    #[test]
    fn the_filter_matches_names() {
        let mut a = app();
        let _ = a.update_server(BanUi::Filter("tro".into()).into());
        assert_eq!(a.admin.server.bans.shown().len(), 1);
    }
}
