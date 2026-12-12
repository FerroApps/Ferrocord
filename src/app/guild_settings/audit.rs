//! Server Settings > Audit Log: who did what, newest first, filtered by
//! kind of action. Read only.

use iced::Task;

use super::{ServerDone, ServerUi};
use crate::app::role_admin::SettingsPage;
use crate::app::{App, Message};
use crate::net::model::*;
use crate::net::rest::server::{AUDIT_PAGE, AuditEntry, AuditPage};

/// Actions the log can be narrowed to, and every action it names.
pub const AUDIT_ACTIONS: [(u32, &str); 31] = [
    (1, "Server updated"),
    (10, "Channel created"),
    (11, "Channel updated"),
    (12, "Channel deleted"),
    (13, "Channel permissions added"),
    (14, "Channel permissions updated"),
    (15, "Channel permissions removed"),
    (20, "Member kicked"),
    (21, "Members pruned"),
    (22, "Member banned"),
    (23, "Member unbanned"),
    (24, "Member updated"),
    (25, "Member roles updated"),
    (30, "Role created"),
    (31, "Role updated"),
    (32, "Role deleted"),
    (40, "Invite created"),
    (42, "Invite deleted"),
    (50, "Webhook created"),
    (51, "Webhook updated"),
    (52, "Webhook deleted"),
    (60, "Emoji created"),
    (61, "Emoji updated"),
    (62, "Emoji deleted"),
    (72, "Messages deleted"),
    (73, "Messages bulk deleted"),
    (74, "Message pinned"),
    (80, "Integration added"),
    (90, "Sticker created"),
    (92, "Sticker deleted"),
    (140, "AutoMod rule created"),
];

#[derive(Debug, Clone, Default)]
pub struct AuditState {
    pub entries: Vec<AuditEntry>,
    /// `None` = every action.
    pub action: Option<u32>,
    pub loading: bool,
    /// Discord may have older entries.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AuditUi {
    Filter(Option<u32>),
    LoadMore,
}

#[derive(Debug, Clone)]
pub struct AuditDone {
    /// The filter and cursor the page was asked with.
    pub action: Option<u32>,
    pub before: Option<Snowflake>,
    pub result: Result<AuditPage, String>,
}

impl From<AuditUi> for ServerUi {
    fn from(u: AuditUi) -> Self {
        Self::Audit(u)
    }
}

fn mock_page() -> AuditPage {
    AuditPage {
        entries: vec![AuditEntry {
            id: Snowflake::from_timestamp_ms(crate::mock::now_ms(), 1),
            action: 22,
            by: "Alice".into(),
            target: Some("Spammer".into()),
            target_id: None,
            reason: Some("Posting ads".into()),
        }],
        full: false,
    }
}

impl App {
    pub(super) fn load_audit(&mut self, g: GuildId, before: Option<Snowflake>) -> Task<Message> {
        self.admin.server.audit.loading = true;
        let action = self.admin.server.audit.action;
        self.server_call(
            g,
            mock_page(),
            move |rest| async move { rest.audit_log(g, action, before).await },
            move |result| {
                ServerDone::Audit(AuditDone {
                    action,
                    before,
                    result,
                })
            },
        )
    }

    pub(super) fn update_audit(&mut self, u: AuditUi) -> Task<Message> {
        let Some(g) = self.on_page(SettingsPage::AuditLog) else {
            return Task::none();
        };
        match u {
            AuditUi::Filter(action) => {
                self.admin.server.error = None;
                self.admin.server.audit = AuditState {
                    action,
                    ..Default::default()
                };
                self.load_audit(g, None)
            }
            AuditUi::LoadMore => {
                let state = &self.admin.server.audit;
                if state.loading || !state.more {
                    return Task::none();
                }
                let oldest = state.entries.last().map(|e| e.id);
                self.load_audit(g, oldest)
            }
        }
    }

    pub(super) fn on_audit_done(&mut self, d: AuditDone) {
        let state = &mut self.admin.server.audit;
        // An answer for another filter, or one already shown.
        if d.action != state.action || d.before != state.entries.last().map(|e| e.id) {
            return;
        }
        state.loading = false;
        match d.result {
            Ok(page) => {
                state.more = page.full && page.entries.len() == AUDIT_PAGE;
                state.entries.extend(page.entries);
            }
            Err(e) => self.admin.server.error = Some(e),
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
    fn answers_for_an_old_filter_are_dropped() {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::OpenSettings(GUILD_GAMES))));
        let _ = a.update(Message::Ui(Ui::Roles(RoleUi::Page(SettingsPage::AuditLog))));
        let _ = a.update_server(AuditUi::Filter(Some(22)).into());
        a.on_audit_done(AuditDone {
            action: None,
            before: None,
            result: Ok(mock_page()),
        });
        assert!(a.admin.server.audit.entries.is_empty());
        a.on_audit_done(AuditDone {
            action: Some(22),
            before: None,
            result: Ok(mock_page()),
        });
        assert_eq!(a.admin.server.audit.entries.len(), 1);
        assert!(!a.admin.server.audit.more);
    }
}
