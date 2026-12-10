//! Server Settings > Stickers: upload, rename and delete. The list is the
//! one the gateway keeps; GUILD_STICKERS_UPDATE confirms every change.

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
const NAME_MAX: usize = 30;
/// Longest "related emoji" text.
const TAGS_MAX: usize = 200;
/// Largest sticker file Discord accepts.
const FILE_MAX: usize = 512 * 1024;

#[derive(Debug, Clone, Default)]
pub struct StickersState {
    /// Name and related emoji of the sticker to upload.
    pub name: String,
    pub tags: String,
    /// The sticker being renamed and its new name.
    pub renaming: Option<(Snowflake, String)>,
}

impl StickersState {
    pub fn can_upload(&self) -> bool {
        self.name.trim().chars().count() >= NAME_MIN && !self.tags.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum StickerUi {
    NewName(String),
    NewTags(String),
    Upload,
    /// Starts renaming (`None` cancels).
    Edit(Option<Snowflake>),
    Rename(String),
    SaveName,
    AskDelete(Snowflake),
}

#[derive(Debug, Clone)]
pub enum StickerDone {
    Picked(Option<Result<PickedFile, String>>),
    Uploaded(Result<Sticker, String>),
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

impl From<StickerUi> for ServerUi {
    fn from(u: StickerUi) -> Self {
        Self::Stickers(u)
    }
}

impl App {
    pub(super) fn update_stickers(&mut self, u: StickerUi) -> Task<Message> {
        let Some(g) = self.on_page(SettingsPage::Stickers) else {
            return Task::none();
        };
        if self.admin.server.busy {
            return Task::none();
        }
        let state = &mut self.admin.server.stickers;
        match u {
            StickerUi::NewName(s) => state.name = s.chars().take(NAME_MAX).collect(),
            StickerUi::NewTags(s) => state.tags = s.chars().take(TAGS_MAX).collect(),
            StickerUi::Upload => {
                if state.can_upload() && !self.cfg.mock {
                    return Task::perform(
                        pick_file(tr("Choose a sticker image"), &["png", "gif"], FILE_MAX),
                        move |picked| {
                            Message::Done(Done::Server {
                                guild: g,
                                done: ServerDone::Stickers(StickerDone::Picked(picked)),
                            })
                        },
                    );
                }
            }
            StickerUi::Edit(id) => {
                let name = id.and_then(|id| {
                    let guild = self.chat.guild(g)?;
                    let s = guild.stickers.iter().find(|s| s.id == id)?;
                    Some((id, s.name.clone()))
                });
                self.admin.server.stickers.renaming = name;
            }
            StickerUi::Rename(s) => {
                if let Some((_, name)) = state.renaming.as_mut() {
                    *name = s.chars().take(NAME_MAX).collect();
                }
            }
            StickerUi::SaveName => {
                let Some((id, name)) = state.renaming.clone() else {
                    return Task::none();
                };
                let name = name.trim().to_owned();
                if name.chars().count() < NAME_MIN {
                    self.admin.server.error =
                        Some(tr("Sticker names need at least 2 characters.").into());
                    return Task::none();
                }
                self.sending();
                let sent = name.clone();
                return self.server_call(
                    g,
                    (),
                    move |rest| async move { rest.rename_sticker(g, id, &sent).await },
                    move |result| {
                        ServerDone::Stickers(StickerDone::Renamed {
                            id,
                            name: name.clone(),
                            result,
                        })
                    },
                );
            }
            StickerUi::AskDelete(id) => self.ask(Confirm::DeleteSticker(id)),
        }
        Task::none()
    }

    pub(super) fn delete_sticker(&mut self, g: GuildId, id: Snowflake) -> Task<Message> {
        if self.on_page(SettingsPage::Stickers) != Some(g) {
            return Task::none();
        }
        self.sending();
        self.server_call(
            g,
            (),
            move |rest| async move { rest.delete_sticker(g, id).await },
            move |result| ServerDone::Stickers(StickerDone::Deleted { id, result }),
        )
    }

    /// Applies `change` to the server's sticker list.
    fn edit_stickers(&mut self, g: GuildId, change: impl FnOnce(&mut Vec<Sticker>)) {
        let Some(mut stickers) = self.chat.guild(g).map(|x| x.stickers.clone()) else {
            return;
        };
        change(&mut stickers);
        let ctx = self.ctx();
        let _ = self.chat.apply_event(
            &Event::GuildStickers {
                guild_id: g,
                stickers,
            },
            &ctx,
        );
    }

    pub(super) fn on_stickers_done(&mut self, g: GuildId, d: StickerDone) -> Task<Message> {
        match d {
            StickerDone::Picked(picked) => match picked {
                Some(Ok(file)) => {
                    if self.on_page(SettingsPage::Stickers) != Some(g)
                        || self.admin.server.busy
                        || !self.admin.server.stickers.can_upload()
                    {
                        return Task::none();
                    }
                    let (kind, format) = if file.bytes.starts_with(b"GIF8") {
                        ("gif", StickerFormat::Gif)
                    } else if file.bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
                        ("png", StickerFormat::Png)
                    } else {
                        self.admin.server.error = Some(tr("Pick a PNG or GIF image.").into());
                        return Task::none();
                    };
                    let name = self.admin.server.stickers.name.trim().to_owned();
                    let tags = self.admin.server.stickers.tags.trim().to_owned();
                    self.sending();
                    let mock = Sticker {
                        id: Snowflake(crate::mock::now_ms()),
                        name: name.clone(),
                        format,
                        available: true,
                    };
                    return self.server_call(
                        g,
                        mock,
                        move |rest| async move {
                            rest.create_sticker(g, &name, &tags, kind, &file.bytes)
                                .await
                        },
                        |r| ServerDone::Stickers(StickerDone::Uploaded(r)),
                    );
                }
                Some(Err(e)) => self.admin.server.error = Some(e),
                None => {}
            },
            StickerDone::Uploaded(r) => {
                if let Some(new) = self.answered(r) {
                    self.admin.server.stickers = StickersState::default();
                    self.edit_stickers(g, |list| {
                        list.retain(|s| s.id != new.id);
                        list.push(new);
                    });
                }
            }
            StickerDone::Renamed { id, name, result } => {
                if self.answered(result).is_some() {
                    self.admin.server.stickers.renaming = None;
                    self.edit_stickers(g, |list| {
                        if let Some(s) = list.iter_mut().find(|s| s.id == id) {
                            s.name = name;
                        }
                    });
                }
            }
            StickerDone::Deleted { id, result } => {
                if self.answered(result).is_some() {
                    self.edit_stickers(g, |list| list.retain(|s| s.id != id));
                }
            }
        }
        Task::none()
    }
}
