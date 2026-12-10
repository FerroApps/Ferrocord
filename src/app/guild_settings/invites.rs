//! Server Settings > Invites (every invite of the server, copy and revoke),
//! and the options of the "Invite People" dialog: expiry, uses, temporary
//! membership and sending the link to a friend.

use iced::Task;

use super::{Confirm, ServerDone, ServerUi};
use crate::app::channel_settings::Fetch;
use crate::app::guild_admin::{AdminDialog, AdminDone, admin_error_text};
use crate::app::role_admin::SettingsPage;
use crate::app::{App, Done, Message};
use crate::i18n::tr;
use crate::net::model::*;
use crate::net::rest::channel_settings::{Invite, InviteCode};
use crate::net::rest::guild::invite_url;
use crate::net::rest::server::ServerInvite;

/// Expiry choices of a new invite, in seconds (0 = never).
pub const INVITE_AGES: [(u32, &str); 7] = [
    (30 * 60, "30 minutes"),
    (60 * 60, "1 hour"),
    (6 * 60 * 60, "6 hours"),
    (12 * 60 * 60, "12 hours"),
    (24 * 60 * 60, "1 day"),
    (7 * 24 * 60 * 60, "7 days"),
    (0, "Never"),
];

/// Use limits of a new invite (0 = no limit).
pub const INVITE_USES: [u32; 7] = [0, 1, 5, 10, 25, 50, 100];

#[derive(Debug, Clone, Default)]
pub struct InvitesState {
    pub list: Fetch<ServerInvite>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServerInviteUi {
    Copy(InviteCode),
    AskRevoke(InviteCode),
}

#[derive(Debug, Clone)]
pub enum ServerInviteDone {
    List(Result<Vec<ServerInvite>, String>),
    Revoked {
        code: InviteCode,
        result: Result<(), String>,
    },
}

/// UI events of the options in the "Invite People" dialog.
#[derive(Debug, Clone, PartialEq)]
pub enum InviteOpt {
    MaxAge(u32),
    MaxUses(u32),
    Temporary(bool),
    /// Makes a new link with the chosen options.
    Generate,
    Search(String),
    /// Sends the link to a friend in a direct message.
    Send(UserId),
}

impl From<ServerInviteUi> for ServerUi {
    fn from(u: ServerInviteUi) -> Self {
        Self::Invites(u)
    }
}

fn mock_invites() -> Vec<ServerInvite> {
    vec![ServerInvite {
        invite: Invite {
            code: InviteCode("mockSrv".into()),
            inviter: Some("Alice".into()),
            uses: 4,
            max_uses: 0,
            expires_ms: None,
            temporary: false,
        },
        channel: "general".into(),
    }]
}

impl App {
    /// Friends the invite can be sent to, filtered by name.
    pub fn invite_friends(&self, search: &str) -> Vec<(UserId, String)> {
        let q = search.trim().to_lowercase();
        let mut out: Vec<(UserId, String)> = self
            .chat
            .relationships
            .values()
            .filter(|r| r.kind == RelationshipKind::Friend)
            .filter_map(|r| {
                let name = self.chat.name_in(None, r.user_id)?;
                (q.is_empty() || name.to_lowercase().contains(&q))
                    .then(|| (r.user_id, name.to_owned()))
            })
            .collect();
        out.sort_by_cached_key(|(id, name)| (name.to_lowercase(), *id));
        out
    }

    pub(in crate::app) fn update_invite_options(&mut self, u: InviteOpt) -> Task<Message> {
        let mock = self.cfg.mock;
        let rest = self.rest.clone();
        let Some(AdminDialog::Invite(i)) = self.admin.dialog.as_mut() else {
            return Task::none();
        };
        let guild = i.guild;
        match u {
            InviteOpt::MaxAge(s) => i.options.max_age = s,
            InviteOpt::MaxUses(n) => i.options.max_uses = n,
            InviteOpt::Temporary(on) => i.options.temporary = on,
            InviteOpt::Search(s) => i.search = s.chars().take(100).collect(),
            InviteOpt::Generate => {
                // Still waiting for the previous one.
                if i.code.is_none() && i.error.is_none() {
                    return Task::none();
                }
                i.code = None;
                i.error = None;
                i.copied = false;
                i.sent.clear();
                i.made = i.options;
                let (channel, options) = (i.channel, i.options);
                let done =
                    move |result| Message::Done(Done::Admin(AdminDone::Invite { guild, result }));
                if mock {
                    return Task::done(done(Ok("ferro-mock-new".into())));
                }
                return Task::perform(
                    async move { rest.create_invite_with(channel, options).await },
                    move |r| done(r.map_err(|e| admin_error_text(&e))),
                );
            }
            InviteOpt::Send(user) => {
                let Some(code) = i.code.clone() else {
                    return Task::none();
                };
                if i.sent.contains(&user) {
                    return Task::none();
                }
                i.sent.push(user);
                i.error = None;
                let done = move |result| {
                    Message::Done(Done::Admin(AdminDone::InviteSent {
                        guild,
                        user,
                        result,
                    }))
                };
                if mock {
                    return Task::done(done(Ok(())));
                }
                let nonce =
                    Snowflake::from_timestamp_ms(crate::mock::now_ms(), fastrand::u64(0..4096))
                        .to_string();
                return Task::perform(
                    async move {
                        let (dm, _) = rest.open_dm(user).await?;
                        rest.send_message(dm.id, &invite_url(&code), &nonce, None)
                            .await?;
                        Ok::<(), crate::error::Error>(())
                    },
                    move |r| done(r.map_err(|e| admin_error_text(&e))),
                );
            }
        }
        Task::none()
    }

    pub(super) fn load_server_invites(&mut self, g: GuildId) -> Task<Message> {
        self.admin.server.invites.list = Fetch::Loading;
        self.server_call(
            g,
            mock_invites(),
            move |rest| async move { rest.guild_invites(g).await },
            |r| ServerDone::Invites(ServerInviteDone::List(r)),
        )
    }

    pub(super) fn update_server_invites(&mut self, u: ServerInviteUi) -> Task<Message> {
        if self.on_page(SettingsPage::Invites).is_none() {
            return Task::none();
        }
        match u {
            ServerInviteUi::Copy(code) => {
                self.toast = Some(tr("Invite link copied").to_owned());
                return iced::clipboard::write(invite_url(&code.0));
            }
            ServerInviteUi::AskRevoke(code) => self.ask(Confirm::RevokeInvite(code)),
        }
        Task::none()
    }

    pub(super) fn revoke_server_invite(&mut self, g: GuildId, code: InviteCode) -> Task<Message> {
        if self.on_page(SettingsPage::Invites) != Some(g) {
            return Task::none();
        }
        self.sending();
        let sent = code.clone();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.revoke_invite(&sent).await },
            move |result| {
                ServerDone::Invites(ServerInviteDone::Revoked {
                    code: code.clone(),
                    result,
                })
            },
        )
    }

    pub(super) fn on_server_invites_done(&mut self, d: ServerInviteDone) {
        match d {
            ServerInviteDone::List(r) => {
                self.admin.server.invites.list = match self.answered(r) {
                    Some(list) => Fetch::Ready(list),
                    None => Fetch::Idle,
                };
            }
            ServerInviteDone::Revoked { code, result } => {
                if self.answered(result).is_some()
                    && let Fetch::Ready(list) = &mut self.admin.server.invites.list
                {
                    list.retain(|i| i.invite.code != code);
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
    use crate::mock::GUILD_GAMES;

    #[test]
    fn a_new_link_uses_the_chosen_options() {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::OpenInvite(GUILD_GAMES))));
        let _ = a.on_admin_done(AdminDone::Invite {
            guild: GUILD_GAMES,
            result: Ok("abc".into()),
        });
        let _ = a.update_invite_options(InviteOpt::MaxUses(5));
        let _ = a.update_invite_options(InviteOpt::Temporary(true));
        let _ = a.update_invite_options(InviteOpt::Generate);
        let Some(AdminDialog::Invite(i)) = &a.admin.dialog else {
            panic!("no invite dialog");
        };
        assert!(i.code.is_none());
        assert_eq!((i.made.max_uses, i.made.temporary), (5, true));
    }
}
