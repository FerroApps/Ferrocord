//! Server Settings > Emoji: upload, rename and delete the server's custom
//! emoji. The list is the one the gateway keeps; changes are applied right
//! away and GUILD_EMOJIS_UPDATE confirms them.

use iced::Task;

use super::files::{PickedFile, pick_file};
use super::{Confirm, ServerDone, ServerUi};
use crate::app::role_admin::SettingsPage;
use crate::app::{App, Done, Message};
use crate::i18n::tr;
use crate::net::Event;
use crate::net::model::*;

/// Name lengths Discord accepts.
const NAME_MIN: usize = 2;
const NAME_MAX: usize = 32;
/// Largest emoji file Discord accepts.
const FILE_MAX: usize = 256 * 1024;

#[derive(Debug, Clone, Default)]
pub struct EmojisState {
    /// The emoji being renamed and its new name.
    pub renaming: Option<(Snowflake, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EmojiUi {
    Upload,
    /// Starts renaming (`None` cancels).
    Edit(Option<Snowflake>),
    Rename(String),
    SaveName,
    AskDelete(Snowflake),
}

#[derive(Debug, Clone)]
pub enum EmojiDone {
    Picked(Option<Result<PickedFile, String>>),
    Uploaded(Result<CustomEmoji, String>),
    Renamed {
        id: Snowflake,
        name: String,
        result: Result<(), String>,
    },
    Deleted {
        id: Snowflake,
        result: Result<(), String>,
    },
}

impl From<EmojiUi> for ServerUi {
    fn from(u: EmojiUi) -> Self {
        Self::Emojis(u)
    }
}

/// Emoji names are letters, digits and underscores.
fn clean_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(NAME_MAX)
        .collect()
}

/// The name an uploaded file gets.
fn name_for(stem: &str) -> String {
    let n = clean_name(stem);
    if n.len() < NAME_MIN {
        "emoji".into()
    } else {
        n
    }
}

impl App {
    pub(super) fn update_emojis(&mut self, u: EmojiUi) -> Task<Message> {
        let Some(g) = self.on_page(SettingsPage::Emojis) else {
            return Task::none();
        };
        if self.admin.server.busy {
            return Task::none();
        }
        match u {
            EmojiUi::Upload => {
                if !self.cfg.mock {
                    return Task::perform(
                        pick_file(
                            tr("Choose an emoji image"),
                            &["png", "jpg", "jpeg", "gif", "webp"],
                            FILE_MAX,
                        ),
                        move |picked| {
                            Message::Done(Done::Server {
                                guild: g,
                                done: ServerDone::Emojis(EmojiDone::Picked(picked)),
                            })
                        },
                    );
                }
            }
            EmojiUi::Edit(id) => {
                let name = id.and_then(|id| {
                    let guild = self.chat.guild(g)?;
                    let e = guild.emojis.iter().find(|e| e.id == id)?;
                    Some((id, e.name.clone()))
                });
                self.admin.server.emojis.renaming = name;
            }
            EmojiUi::Rename(s) => {
                if let Some((_, name)) = self.admin.server.emojis.renaming.as_mut() {
                    *name = clean_name(&s);
                }
            }
            EmojiUi::SaveName => {
                let Some((id, name)) = self.admin.server.emojis.renaming.clone() else {
                    return Task::none();
                };
                if name.len() < NAME_MIN {
                    self.admin.server.error =
                        Some(tr("Emoji names need at least 2 letters or numbers.").into());
                    return Task::none();
                }
                self.sending();
                let sent = name.clone();
                return self.server_call(
                    g,
                    (),
                    move |rest| async move { rest.rename_emoji(g, id, &sent).await },
                    move |result| {
                        ServerDone::Emojis(EmojiDone::Renamed {
                            id,
                            name: name.clone(),
                            result,
                        })
                    },
                );
            }
            EmojiUi::AskDelete(id) => self.ask(Confirm::DeleteEmoji(id)),
        }
        Task::none()
    }

    pub(super) fn delete_emoji(&mut self, g: GuildId, id: Snowflake) -> Task<Message> {
        if self.on_page(SettingsPage::Emojis) != Some(g) {
            return Task::none();
        }
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.delete_emoji(g, id).await },
            move |result| ServerDone::Emojis(EmojiDone::Deleted { id, result }),
        )
    }

    /// Applies `change` to the server's emoji list.
    fn edit_emojis(&mut self, g: GuildId, change: impl FnOnce(&mut Vec<CustomEmoji>)) {
        let Some(mut emojis) = self.chat.guild(g).map(|x| x.emojis.clone()) else {
            return;
        };
        change(&mut emojis);
        let ctx = self.ctx();
        let _ = self.chat.apply_event(
            &Event::GuildEmojis {
                guild_id: g,
                emojis,
            },
            &ctx,
        );
    }

    pub(super) fn on_emojis_done(&mut self, g: GuildId, d: EmojiDone) -> Task<Message> {
        match d {
            EmojiDone::Picked(picked) => match picked {
                Some(Ok(file)) => {
                    if self.on_page(SettingsPage::Emojis) != Some(g) || self.admin.server.busy {
                        return Task::none();
                    }
                    let Ok(image) = crate::net::extras::icon_data_uri(&file.bytes) else {
                        self.admin.server.error =
                            Some(tr("Pick a PNG, JPEG, GIF or WebP image.").into());
                        return Task::none();
                    };
                    let name = name_for(&file.stem);
                    self.sending();
                    let mock = CustomEmoji {
                        id: Snowflake(crate::mock::now_ms()),
                        name: name.clone(),
                        animated: false,
                        available: true,
                        roles: vec![],
                    };
                    return self.server_call(
                        g,
                        mock,
                        move |rest| async move { rest.create_emoji(g, &name, &image).await },
                        |r| ServerDone::Emojis(EmojiDone::Uploaded(r)),
                    );
                }
                Some(Err(e)) => self.admin.server.error = Some(e),
                None => {}
            },
            EmojiDone::Uploaded(r) => {
                if let Some(new) = self.answered(r) {
                    self.edit_emojis(g, |list| {
                        list.retain(|e| e.id != new.id);
                        list.push(new);
                    });
                }
            }
            EmojiDone::Renamed { id, name, result } => {
                if self.answered(result).is_some() {
                    self.admin.server.emojis.renaming = None;
                    self.edit_emojis(g, |list| {
                        if let Some(e) = list.iter_mut().find(|e| e.id == id) {
                            e.name = name;
                        }
                    });
                }
            }
            EmojiDone::Deleted { id, result } => {
                if self.answered(result).is_some() {
                    self.edit_emojis(g, |list| list.retain(|e| e.id != id));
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
    fn names_come_from_the_file() {
        assert_eq!(name_for("my cat!"), "mycat");
        assert_eq!(name_for("ñ"), "emoji");
    }

    #[test]
    fn deleting_asks_first() {
        let mut a = App::boot(crate::config::Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::Admin(AdminUi::OpenSettings(GUILD_GAMES))));
        let _ = a.update(Message::Ui(Ui::Roles(RoleUi::Page(SettingsPage::Emojis))));
        let id = Snowflake(77);
        a.edit_emojis(GUILD_GAMES, |list| {
            list.push(CustomEmoji {
                id,
                name: "cat".into(),
                animated: false,
                available: true,
                roles: vec![],
            });
        });
        let _ = a.update_server(EmojiUi::AskDelete(id).into());
        assert_eq!(a.admin.server.confirm, Some(Confirm::DeleteEmoji(id)));
        assert!(!a.admin.server.busy);
        let _ = a.update_server(ServerUi::Confirm);
        let _ = a.on_emojis_done(GUILD_GAMES, EmojiDone::Deleted { id, result: Ok(()) });
        assert!(
            a.chat
                .guild(GUILD_GAMES)
                .is_some_and(|g| g.emojis.iter().all(|e| e.id != id))
        );
    }
}
