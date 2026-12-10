//! Server Settings > Members: the newest members with name and role filters,
//! kick and ban from the list, and pruning inactive members. A prune is
//! counted first and only sent after confirming that number.

use iced::Task;

use super::{Confirm, ServerDone, ServerUi};
use crate::app::channel_settings::Fetch;
use crate::app::permissions::KICK_MEMBERS;
use crate::app::role_admin::SettingsPage;
use crate::app::{App, Message};
use crate::i18n::{tr, trf};
use crate::net::model::*;
use crate::net::rest::server::MemberEntry;

/// Days of inactivity a prune can ask for.
pub const PRUNE_DAYS: [u32; 2] = [7, 30];

#[derive(Debug, Clone)]
pub struct MembersState {
    pub list: Fetch<MemberEntry>,
    pub filter: String,
    pub role: Option<RoleId>,
    pub days: u32,
}

impl Default for MembersState {
    fn default() -> Self {
        Self {
            list: Fetch::Idle,
            filter: String::new(),
            role: None,
            days: PRUNE_DAYS[0],
        }
    }
}

impl MembersState {
    /// The members the name and role filters keep.
    pub fn shown(&self) -> Vec<&MemberEntry> {
        let Fetch::Ready(list) = &self.list else {
            return vec![];
        };
        let q = self.filter.trim().to_lowercase();
        list.iter()
            .filter(|m| {
                q.is_empty()
                    || m.name.to_lowercase().contains(&q)
                    || m.username.to_lowercase().contains(&q)
                    || m.user.to_string() == q
            })
            .filter(|m| self.role.is_none_or(|r| m.roles.contains(&r)))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MemberUi {
    Filter(String),
    Role(Option<RoleId>),
    PruneDays(u32),
    /// Asks Discord how many a prune would remove.
    CountPrune,
}

#[derive(Debug, Clone)]
pub enum MemberDone {
    List(Result<Vec<MemberEntry>, String>),
    Counted {
        days: u32,
        result: Result<u32, String>,
    },
    Pruned(Result<(), String>),
}

impl From<MemberUi> for ServerUi {
    fn from(u: MemberUi) -> Self {
        Self::Members(u)
    }
}

fn mock_members() -> Vec<MemberEntry> {
    let member = |id: u64, name: &str| MemberEntry {
        user: Snowflake(id),
        name: name.to_owned(),
        username: name.to_lowercase(),
        roles: vec![],
        joined_ms: None,
    };
    vec![member(2, "Alice"), member(3, "Bob")]
}

impl App {
    /// Whether the user may remove inactive members of `g`.
    pub fn can_prune(&self, g: GuildId) -> bool {
        self.can_manage_guild(g) && self.chat.can_in_guild(g, KICK_MEMBERS)
    }

    pub(super) fn load_members(&mut self, g: GuildId) -> Task<Message> {
        self.admin.server.members.list = Fetch::Loading;
        self.server_call(
            g,
            mock_members(),
            move |rest| async move { rest.search_members(g).await },
            |r| ServerDone::Members(MemberDone::List(r)),
        )
    }

    pub(super) fn update_members(&mut self, u: MemberUi) -> Task<Message> {
        let Some(g) = self.on_page(SettingsPage::Members) else {
            return Task::none();
        };
        let state = &mut self.admin.server.members;
        match u {
            MemberUi::Filter(s) => state.filter = s.chars().take(100).collect(),
            MemberUi::Role(r) => state.role = r,
            MemberUi::PruneDays(d) => state.days = d,
            MemberUi::CountPrune => {
                let days = state.days;
                if !self.can_prune(g) || self.admin.server.busy {
                    return Task::none();
                }
                self.sending();
                return self.server_call(
                    g,
                    3,
                    move |rest| async move { rest.prune_count(g, days).await },
                    move |result| ServerDone::Members(MemberDone::Counted { days, result }),
                );
            }
        }
        Task::none()
    }

    pub(super) fn prune(&mut self, g: GuildId, days: u32) -> Task<Message> {
        if self.on_page(SettingsPage::Members) != Some(g) || !self.can_prune(g) {
            return Task::none();
        }
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.prune(g, days).await },
            |r| ServerDone::Members(MemberDone::Pruned(r)),
        )
    }

    pub(super) fn on_members_done(&mut self, g: GuildId, d: MemberDone) -> Task<Message> {
        match d {
            MemberDone::List(r) => {
                match self.answered(r) {
                    Some(list) => {
                        // Their roles decide what the user may do to them.
                        for m in &list {
                            self.chat.member_roles.insert((g, m.user), m.roles.clone());
                        }
                        self.admin.server.members.list = Fetch::Ready(list);
                    }
                    None => self.admin.server.members.list = Fetch::Idle,
                }
            }
            MemberDone::Counted { days, result } => {
                if let Some(count) = self.answered(result) {
                    if count == 0 {
                        self.toast = Some(tr("Nobody would be removed.").into());
                    } else {
                        self.ask(Confirm::Prune { days, count });
                    }
                }
            }
            MemberDone::Pruned(r) => {
                if self.answered(r).is_some() {
                    self.toast = Some(trf(
                        tr("Inactive members of {guild} are being removed."),
                        &[("guild", &self.chat.guild(g).map_or("", |x| x.name.as_str()))],
                    ));
                    return self.load_members(g);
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
    use crate::app::guild_admin::AdminUi;
    use crate::app::role_admin::RoleUi;
    use crate::mock::GUILD_GAMES;

    #[test]
    fn a_prune_is_counted_and_confirmed_before_it_is_sent() {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::OpenSettings(GUILD_GAMES))));
        let _ = a.update(Message::Ui(Ui::Roles(RoleUi::Page(SettingsPage::Members))));
        let _ = a.on_members_done(GUILD_GAMES, MemberDone::List(Ok(mock_members())));
        let _ = a.update_server(MemberUi::Filter("ali".into()).into());
        assert_eq!(a.admin.server.members.shown().len(), 1);
        let _ = a.update_server(MemberUi::CountPrune.into());
        assert!(a.admin.server.confirm.is_none());
        let _ = a.on_members_done(
            GUILD_GAMES,
            MemberDone::Counted {
                days: 7,
                result: Ok(3),
            },
        );
        assert_eq!(
            a.admin.server.confirm,
            Some(Confirm::Prune { days: 7, count: 3 })
        );
        assert!(!a.admin.server.busy, "nothing is removed yet");
    }
}
