//! Server Settings > AutoMod: the server's rules, switching one on or off,
//! deleting it, and adding a rule that blocks messages with given words.
//! Other kinds of rule and their exceptions are edited in the official
//! client.

use iced::Task;

use super::{Confirm, ServerDone, ServerUi};
use crate::app::channel_settings::Fetch;
use crate::app::role_admin::SettingsPage;
use crate::app::{App, Message};
use crate::i18n::tr;
use crate::net::model::*;
use crate::net::rest::server::AutoModRule;

const NAME_MAX: usize = 100;
/// Longest blocked word Discord accepts, and most per rule.
const WORD_MAX: usize = 60;
const WORDS_MAX: usize = 1000;
/// Longest text of the words field.
const WORDS_TEXT_MAX: usize = 4000;

#[derive(Debug, Clone, Default)]
pub struct AutoModState {
    pub list: Fetch<AutoModRule>,
    pub name: String,
    /// Blocked words, separated by commas.
    pub words: String,
}

/// The words of a comma separated list.
pub fn words_of(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .map(|w| w.chars().take(WORD_MAX).collect())
        .take(WORDS_MAX)
        .collect()
}

impl AutoModState {
    pub fn can_create(&self) -> bool {
        !self.name.trim().is_empty() && !words_of(&self.words).is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AutoModUi {
    Name(String),
    Words(String),
    Create,
    Enable(Snowflake, bool),
    AskDelete(Snowflake),
}

#[derive(Debug, Clone)]
pub enum AutoModDone {
    List(Result<Vec<AutoModRule>, String>),
    Created(Result<AutoModRule, String>),
    Enabled {
        id: Snowflake,
        on: bool,
        result: Result<(), String>,
    },
    Deleted {
        id: Snowflake,
        result: Result<(), String>,
    },
}

impl From<AutoModUi> for ServerUi {
    fn from(u: AutoModUi) -> Self {
        Self::AutoMod(u)
    }
}

fn mock_rule(id: u64, name: &str, words: &[String]) -> AutoModRule {
    AutoModRule {
        id: Snowflake(id),
        name: name.to_owned(),
        enabled: true,
        trigger: 1,
        words: words.to_vec(),
    }
}

impl App {
    pub(super) fn load_automod(&mut self, g: GuildId) -> Task<Message> {
        self.admin.server.automod.list = Fetch::Loading;
        self.server_call(
            g,
            vec![mock_rule(8001, "No ads", &["free nitro".into()])],
            move |rest| async move { rest.automod_rules(g).await },
            |r| ServerDone::AutoMod(AutoModDone::List(r)),
        )
    }

    pub(super) fn update_automod(&mut self, u: AutoModUi) -> Task<Message> {
        let Some(g) = self.on_page(SettingsPage::AutoMod) else {
            return Task::none();
        };
        if self.admin.server.busy {
            return Task::none();
        }
        let state = &mut self.admin.server.automod;
        match u {
            AutoModUi::Name(s) => state.name = s.chars().take(NAME_MAX).collect(),
            AutoModUi::Words(s) => state.words = s.chars().take(WORDS_TEXT_MAX).collect(),
            AutoModUi::Create => {
                if !state.can_create() {
                    return Task::none();
                }
                let name = state.name.trim().to_owned();
                let words = words_of(&state.words);
                self.sending();
                let mock = mock_rule(crate::mock::now_ms(), &name, &words);
                return self.server_call(
                    g,
                    mock,
                    move |rest| async move { rest.create_keyword_rule(g, &name, &words).await },
                    |r| ServerDone::AutoMod(AutoModDone::Created(r)),
                );
            }
            AutoModUi::Enable(id, on) => {
                self.sending();
                return self.server_call(
                    g,
                    (),
                    move |rest| async move { rest.enable_automod_rule(g, id, on).await },
                    move |result| ServerDone::AutoMod(AutoModDone::Enabled { id, on, result }),
                );
            }
            AutoModUi::AskDelete(id) => self.ask(Confirm::DeleteRule(id)),
        }
        Task::none()
    }

    pub(super) fn delete_rule(&mut self, g: GuildId, id: Snowflake) -> Task<Message> {
        if self.on_page(SettingsPage::AutoMod) != Some(g) {
            return Task::none();
        }
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.delete_automod_rule(g, id).await },
            move |result| ServerDone::AutoMod(AutoModDone::Deleted { id, result }),
        )
    }

    pub(super) fn on_automod_done(&mut self, d: AutoModDone) {
        match d {
            AutoModDone::List(r) => {
                self.admin.server.automod.list = match self.answered(r) {
                    Some(list) => Fetch::Ready(list),
                    None => Fetch::Idle,
                };
            }
            AutoModDone::Created(r) => {
                if let Some(rule) = self.answered(r) {
                    let state = &mut self.admin.server.automod;
                    state.name.clear();
                    state.words.clear();
                    if let Fetch::Ready(list) = &mut state.list {
                        list.push(rule);
                    }
                    self.toast = Some(tr("AutoMod rule created.").into());
                }
            }
            AutoModDone::Enabled { id, on, result } => {
                if self.answered(result).is_some()
                    && let Fetch::Ready(list) = &mut self.admin.server.automod.list
                    && let Some(rule) = list.iter_mut().find(|r| r.id == id)
                {
                    rule.enabled = on;
                }
            }
            AutoModDone::Deleted { id, result } => {
                if self.answered(result).is_some()
                    && let Fetch::Ready(list) = &mut self.admin.server.automod.list
                {
                    list.retain(|r| r.id != id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_split_on_commas() {
        assert_eq!(words_of(" a, free nitro ,, "), vec!["a", "free nitro"]);
        assert!(words_of(" , ").is_empty());
    }
}
