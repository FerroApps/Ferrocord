//! Actions on other people from the user menu: remove a friend, block,
//! the private note, the friend nickname and the server nickname.
//!
//! Nothing here runs on its own: every call starts from a menu item and the
//! risky ones (remove, block) wait for a confirmation. `--mock` and the
//! tests never reach Discord.

use std::collections::{HashMap, HashSet};

use iced::Task;

use super::{App, Done, Message, permissions};
use crate::error::Error;
use crate::i18n::{tr, trf};
use crate::net::Event;
use crate::net::model::*;

/// `meta` key of the ignored users (a JSON list of user ids).
pub const IGNORED_KEY: &str = "ignored_users";

/// Longest private note Discord accepts, in characters.
pub const NOTE_MAX: usize = 256;
/// Longest server or friend nickname, in characters.
pub const NICK_MAX: usize = 32;

/// What the open dialog is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeopleKind {
    Block(UserId),
    RemoveFriend(UserId),
    Note(UserId),
    FriendNick(UserId),
    Nick { guild: GuildId, user: UserId },
}

impl PeopleKind {
    pub fn user(&self) -> UserId {
        match self {
            Self::Block(u) | Self::RemoveFriend(u) | Self::Note(u) | Self::FriendNick(u) => *u,
            Self::Nick { user, .. } => *user,
        }
    }

    /// Whether the dialog has a text field (the others only confirm).
    pub fn has_input(&self) -> bool {
        matches!(
            self,
            Self::Note(_) | Self::FriendNick(_) | Self::Nick { .. }
        )
    }

    fn limit(&self) -> usize {
        match self {
            Self::Note(_) => NOTE_MAX,
            _ => NICK_MAX,
        }
    }
}

/// The open dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleDialog {
    pub kind: PeopleKind,
    pub text: String,
    /// The note is still being fetched.
    pub loading: bool,
    pub busy: bool,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub struct PeopleState {
    pub dialog: Option<PeopleDialog>,
    /// Private notes seen so far (fetched when the note dialog opens).
    pub notes: HashMap<UserId, String>,
    /// Users whose messages are collapsed (this client only).
    pub ignored: HashSet<UserId>,
}

/// A server-side voice change of another member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceChange {
    Mute(bool),
    Deafen(bool),
    Disconnect,
}

impl VoiceChange {
    pub fn label(self) -> &'static str {
        match self {
            Self::Mute(true) => tr("Server Mute"),
            Self::Mute(false) => tr("Server Unmute"),
            Self::Deafen(true) => tr("Server Deafen"),
            Self::Deafen(false) => tr("Server Undeafen"),
            Self::Disconnect => tr("Disconnect"),
        }
    }

    pub fn danger(self) -> bool {
        matches!(self, Self::Disconnect)
    }

    fn body(self) -> serde_json::Value {
        match self {
            Self::Mute(on) => serde_json::json!({ "mute": on }),
            Self::Deafen(on) => serde_json::json!({ "deaf": on }),
            Self::Disconnect => serde_json::json!({ "channel_id": null }),
        }
    }
}

#[derive(Debug, Clone)]
pub enum PeopleUi {
    /// Server mute / deafen / disconnect of someone in a server voice channel.
    VoiceMod {
        user: UserId,
        change: VoiceChange,
    },
    /// Opens the dialog of `kind` (from a menu).
    Ask(PeopleKind),
    Input(String),
    Confirm,
    Close,
    /// Lifts a block at once (it is not risky).
    Unblock(UserId),
    /// Collapses (or shows again) the messages of a user, on this client only.
    Ignore(UserId, bool),
}

#[derive(Debug, Clone)]
pub enum PeopleDone {
    Blocked {
        user: UserId,
        result: Result<(), String>,
    },
    NoteLoaded {
        user: UserId,
        result: Result<String, String>,
    },
    Saved {
        kind: PeopleKind,
        text: String,
        result: Result<(), String>,
    },
}

pub fn input_id() -> iced::widget::Id {
    iced::widget::Id::new("people-input")
}

fn msg(d: PeopleDone) -> Message {
    Message::Done(Done::People(Box::new(d)))
}

impl App {
    pub(super) fn update_people(&mut self, u: PeopleUi) -> Task<Message> {
        match u {
            PeopleUi::Ask(kind) => self.ask_people(kind),
            PeopleUi::Input(s) => {
                if let Some(d) = self.people.dialog.as_mut()
                    && d.kind.has_input()
                    && !d.loading
                {
                    let limit = d.kind.limit();
                    d.text = s.chars().take(limit).collect();
                    d.error = None;
                }
                Task::none()
            }
            PeopleUi::Confirm => self.confirm_people(),
            PeopleUi::Close => {
                self.people.dialog = None;
                Task::none()
            }
            PeopleUi::VoiceMod { user, change } => self.voice_change(user, change),
            PeopleUi::Ignore(user, on) => {
                self.ctx_menu = None;
                if on && self.chat.me_id() != Some(user) {
                    self.people.ignored.insert(user);
                } else {
                    self.people.ignored.remove(&user);
                }
                if !self.cfg.mock {
                    let mut ids: Vec<u64> = self.people.ignored.iter().map(|u| u.0).collect();
                    ids.sort_unstable();
                    let json = serde_json::to_string(&ids).unwrap_or_default();
                    if let Err(e) = self.store.set_meta(IGNORED_KEY, &json) {
                        tracing::warn!(error = %e, "could not save the ignored users");
                    }
                }
                Task::none()
            }
            PeopleUi::Unblock(user) => {
                self.ctx_menu = None;
                self.relationship_call(user, None)
            }
        }
    }

    /// What the current user may do to `user` in voice (server voice only,
    /// never to oneself; Discord re-checks the channel permissions).
    pub fn voice_changes_for(&self, user: UserId) -> Vec<VoiceChange> {
        let Some(vs) = self.voice.members.get(&user) else {
            return Vec::new();
        };
        let Some(g) = vs.guild_id else {
            return Vec::new();
        };
        if vs.channel_id.is_none() || self.chat.me_id() == Some(user) {
            return Vec::new();
        }
        let can = |bit| self.chat.can_in_guild(g, bit);
        let mut out = Vec::new();
        if can(permissions::MUTE_MEMBERS) {
            out.push(VoiceChange::Mute(!vs.mute));
        }
        if can(permissions::DEAFEN_MEMBERS) {
            out.push(VoiceChange::Deafen(!vs.deaf));
        }
        if can(permissions::MOVE_MEMBERS) {
            out.push(VoiceChange::Disconnect);
        }
        out
    }

    fn voice_change(&mut self, user: UserId, change: VoiceChange) -> Task<Message> {
        self.voice.user_menu = None;
        if !self.voice_changes_for(user).contains(&change) {
            return Task::none();
        }
        let Some(guild) = self.voice.members.get(&user).and_then(|v| v.guild_id) else {
            return Task::none();
        };
        if self.cfg.mock {
            // Mirror what the gateway echo would bring.
            if let Some(v) = self.voice.members.get_mut(&user) {
                match change {
                    VoiceChange::Mute(on) => v.mute = on,
                    VoiceChange::Deafen(on) => v.deaf = on,
                    VoiceChange::Disconnect => v.channel_id = None,
                }
            }
            return Task::none();
        }
        let rest = self.rest.clone();
        let body = change.body();
        Task::perform(
            async move { rest.set_member_voice(guild, user, body).await },
            |r| match r {
                Ok(()) => Message::Done(Done::Ignored),
                Err(e) => Message::Done(Done::ActionFailed(trf(
                    tr("Could not change the member's voice state: {error}"),
                    &[("error", &e.user_message())],
                ))),
            },
        )
    }

    fn ask_people(&mut self, kind: PeopleKind) -> Task<Message> {
        self.ctx_menu = None;
        let user = kind.user();
        if self.chat.me_id() == Some(user) && !matches!(kind, PeopleKind::Nick { .. }) {
            return Task::none();
        }
        let text = match &kind {
            PeopleKind::Note(u) => self.people.notes.get(u).cloned().unwrap_or_default(),
            PeopleKind::FriendNick(u) => self
                .chat
                .relationships
                .get(u)
                .and_then(|r| r.nickname.clone())
                .unwrap_or_default(),
            PeopleKind::Nick { guild, user } => self
                .chat
                .nick(Some(*guild), *user)
                .unwrap_or_default()
                .to_owned(),
            PeopleKind::Block(_) | PeopleKind::RemoveFriend(_) => String::new(),
        };
        let fetch = match &kind {
            PeopleKind::Note(u) if !self.people.notes.contains_key(u) && !self.cfg.mock => Some(*u),
            _ => None,
        };
        let input = kind.has_input();
        self.people.dialog = Some(PeopleDialog {
            kind,
            text,
            loading: fetch.is_some(),
            busy: false,
            error: None,
        });
        let mut tasks = Vec::new();
        if input {
            tasks.push(iced::widget::operation::focus(input_id()));
        }
        if let Some(u) = fetch {
            let rest = self.rest.clone();
            tasks.push(Task::perform(
                async move { rest.user_note(u).await },
                move |r| {
                    msg(PeopleDone::NoteLoaded {
                        user: u,
                        result: match r {
                            Ok(n) => Ok(n),
                            // No note yet: Discord answers 404.
                            Err(Error::Http { status: 404, .. }) => Ok(String::new()),
                            Err(e) => Err(e.user_message()),
                        },
                    })
                },
            ));
        }
        Task::batch(tasks)
    }

    fn confirm_people(&mut self) -> Task<Message> {
        let Some(d) = self.people.dialog.as_mut() else {
            return Task::none();
        };
        if d.busy || d.loading {
            return Task::none();
        }
        let kind = d.kind.clone();
        let text = d.text.trim().to_owned();
        match kind {
            PeopleKind::RemoveFriend(user) => {
                self.people.dialog = None;
                self.relationship_call(user, None)
            }
            PeopleKind::Block(user) => {
                self.people.dialog = None;
                self.block_call(user)
            }
            kind => {
                d.busy = true;
                d.error = None;
                if self.cfg.mock {
                    return Task::done(msg(PeopleDone::Saved {
                        kind,
                        text,
                        result: Ok(()),
                    }));
                }
                let me = self.chat.me_id() == Some(kind.user());
                let rest = self.rest.clone();
                let (k, t) = (kind.clone(), text.clone());
                Task::perform(
                    async move {
                        let value = if t.is_empty() { None } else { Some(t.as_str()) };
                        match &k {
                            PeopleKind::Note(u) => rest.set_user_note(*u, &t).await,
                            PeopleKind::FriendNick(u) => rest.set_friend_nickname(*u, value).await,
                            PeopleKind::Nick { guild, user } => {
                                rest.set_member_nick(*guild, *user, me, value).await
                            }
                            PeopleKind::Block(_) | PeopleKind::RemoveFriend(_) => Ok(()),
                        }
                    },
                    move |r| {
                        msg(PeopleDone::Saved {
                            kind: kind.clone(),
                            text: text.clone(),
                            result: r.map_err(|e| e.user_message()),
                        })
                    },
                )
            }
        }
    }

    /// Blocks `user`. Only called after the confirmation dialog.
    fn block_call(&mut self, user: UserId) -> Task<Message> {
        if self.cfg.mock {
            return Task::done(msg(PeopleDone::Blocked {
                user,
                result: Ok(()),
            }));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.block_user(user).await }, move |r| {
            msg(PeopleDone::Blocked {
                user,
                result: r.map_err(|e| e.user_message()),
            })
        })
    }

    pub(super) fn on_people_done(&mut self, d: PeopleDone) -> Task<Message> {
        match d {
            PeopleDone::Blocked { user, result } => {
                match result {
                    Ok(()) => {
                        let ev = Event::RelationshipUpsert(
                            Box::new(Relationship {
                                user_id: user,
                                kind: RelationshipKind::Blocked,
                                nickname: None,
                            }),
                            None,
                        );
                        let ctx = self.ctx();
                        let _ = self.chat.apply_event(&ev, &ctx);
                    }
                    Err(e) => {
                        self.toast = Some(trf(tr("Could not block the user: {e}"), &[("e", &e)]));
                    }
                }
                Task::none()
            }
            PeopleDone::NoteLoaded { user, result } => {
                if let Ok(n) = &result {
                    self.people.notes.insert(user, n.clone());
                }
                if let Some(d) = self.people.dialog.as_mut()
                    && d.kind == PeopleKind::Note(user)
                    && d.loading
                {
                    d.loading = false;
                    match result {
                        Ok(n) => d.text = n,
                        Err(e) => d.error = Some(e),
                    }
                }
                Task::none()
            }
            PeopleDone::Saved { kind, text, result } => {
                match result {
                    Ok(()) => {
                        self.apply_saved(&kind, &text);
                        if self.people.dialog.as_ref().is_some_and(|d| d.kind == kind) {
                            self.people.dialog = None;
                        }
                    }
                    Err(e) => {
                        if let Some(d) = self.people.dialog.as_mut()
                            && d.kind == kind
                        {
                            d.busy = false;
                            d.error = Some(e);
                        }
                    }
                }
                Task::none()
            }
        }
    }

    /// Mirrors a saved note / nickname locally (the gateway echo of a
    /// server nickname brings the same value).
    fn apply_saved(&mut self, kind: &PeopleKind, text: &str) {
        match kind {
            PeopleKind::Note(u) => {
                if text.is_empty() {
                    self.people.notes.remove(u);
                } else {
                    self.people.notes.insert(*u, text.to_owned());
                }
            }
            PeopleKind::FriendNick(u) => {
                if let Some(r) = self.chat.relationships.get_mut(u) {
                    r.nickname = if text.is_empty() {
                        None
                    } else {
                        Some(text.to_owned())
                    };
                }
            }
            PeopleKind::Nick { guild, user } => {
                if text.is_empty() {
                    self.chat.member_nicks.remove(&(*guild, *user));
                } else {
                    self.chat
                        .member_nicks
                        .insert((*guild, *user), text.to_owned());
                }
            }
            PeopleKind::Block(_) | PeopleKind::RemoveFriend(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Ui;
    use crate::mock::{GUILD_RUST, ME};

    const ALICE: UserId = Snowflake(2);
    const RUBY: UserId = Snowflake(7);

    fn app() -> App {
        App::boot(crate::config::Config::for_tests()).0
    }

    fn people(a: &mut App, u: PeopleUi) {
        let _ = a.update(Message::Ui(Ui::People(u)));
    }

    #[test]
    fn blocking_asks_first_and_then_blocks() {
        let mut a = app();
        people(&mut a, PeopleUi::Ask(PeopleKind::Block(ALICE)));
        assert!(a.people.dialog.is_some());
        // The relationship is untouched until the confirmation.
        assert_eq!(a.chat.relationship(ALICE), Some(RelationshipKind::Friend));
        people(&mut a, PeopleUi::Confirm);
        assert!(a.people.dialog.is_none());
        let _ = a.on_people_done(PeopleDone::Blocked {
            user: ALICE,
            result: Ok(()),
        });
        assert_eq!(a.chat.relationship(ALICE), Some(RelationshipKind::Blocked));
        // Unblocking removes the relationship.
        let _ = a.on_friends_done(super::super::friends::FriendsDone::Relationship {
            user: ALICE,
            after: None,
            result: Ok(()),
        });
        assert_eq!(a.chat.relationship(ALICE), None);
    }

    #[test]
    fn failed_block_keeps_the_relationship() {
        let mut a = app();
        let _ = a.on_people_done(PeopleDone::Blocked {
            user: ALICE,
            result: Err("no".into()),
        });
        assert_eq!(a.chat.relationship(ALICE), Some(RelationshipKind::Friend));
        assert!(a.toast.is_some());
    }

    #[test]
    fn removing_a_friend_needs_the_dialog() {
        let mut a = app();
        people(&mut a, PeopleUi::Ask(PeopleKind::RemoveFriend(ALICE)));
        assert!(a.people.dialog.is_some());
        people(&mut a, PeopleUi::Close);
        assert!(a.people.dialog.is_none());
        assert_eq!(a.chat.relationship(ALICE), Some(RelationshipKind::Friend));
    }

    #[test]
    fn notes_and_nicknames_save_and_show() {
        let mut a = app();
        people(&mut a, PeopleUi::Ask(PeopleKind::Note(ALICE)));
        people(&mut a, PeopleUi::Input("met at the meetup".into()));
        people(&mut a, PeopleUi::Confirm);
        assert!(a.people.dialog.as_ref().is_some_and(|d| d.busy));
        let _ = a.on_people_done(PeopleDone::Saved {
            kind: PeopleKind::Note(ALICE),
            text: "met at the meetup".into(),
            result: Ok(()),
        });
        assert!(a.people.dialog.is_none());
        assert_eq!(
            a.people.notes.get(&ALICE).map(String::as_str),
            Some("met at the meetup")
        );
        // The saved note comes back when the dialog reopens.
        people(&mut a, PeopleUi::Ask(PeopleKind::Note(ALICE)));
        assert_eq!(
            a.people.dialog.as_ref().map(|d| d.text.as_str()),
            Some("met at the meetup")
        );
        people(&mut a, PeopleUi::Close);

        let nick = PeopleKind::FriendNick(ALICE);
        let _ = a.on_people_done(PeopleDone::Saved {
            kind: nick,
            text: "Ali".into(),
            result: Ok(()),
        });
        assert_eq!(
            a.chat
                .relationships
                .get(&ALICE)
                .and_then(|r| r.nickname.as_deref()),
            Some("Ali")
        );

        let server = PeopleKind::Nick {
            guild: GUILD_RUST,
            user: ME,
        };
        let _ = a.on_people_done(PeopleDone::Saved {
            kind: server.clone(),
            text: "Me".into(),
            result: Ok(()),
        });
        assert_eq!(a.chat.nick(Some(GUILD_RUST), ME), Some("Me"));
        let _ = a.on_people_done(PeopleDone::Saved {
            kind: server,
            text: String::new(),
            result: Ok(()),
        });
        assert_eq!(a.chat.nick(Some(GUILD_RUST), ME), None);
    }

    #[test]
    fn a_failed_save_keeps_the_dialog_with_the_error() {
        let mut a = app();
        people(&mut a, PeopleUi::Ask(PeopleKind::Note(ALICE)));
        people(&mut a, PeopleUi::Input("x".into()));
        people(&mut a, PeopleUi::Confirm);
        let _ = a.on_people_done(PeopleDone::Saved {
            kind: PeopleKind::Note(ALICE),
            text: "x".into(),
            result: Err("boom".into()),
        });
        let d = a.people.dialog.as_ref();
        assert_eq!(d.map(|d| d.busy), Some(false));
        assert_eq!(d.and_then(|d| d.error.as_deref()), Some("boom"));
        assert!(!a.people.notes.contains_key(&ALICE));
    }

    #[test]
    fn input_is_capped() {
        let mut a = app();
        people(&mut a, PeopleUi::Ask(PeopleKind::FriendNick(ALICE)));
        people(&mut a, PeopleUi::Input("a".repeat(100)));
        assert_eq!(
            a.people.dialog.as_ref().map(|d| d.text.chars().count()),
            Some(NICK_MAX)
        );
    }

    #[test]
    fn the_menu_never_blocks_oneself() {
        let mut a = app();
        people(&mut a, PeopleUi::Ask(PeopleKind::Block(ME)));
        assert!(a.people.dialog.is_none());
        // Incoming requests are not friends yet.
        assert_eq!(a.chat.relationship(RUBY), Some(RelationshipKind::Incoming));
    }

    #[test]
    fn voice_moderation_follows_permissions_and_mirrors_in_mock() {
        use crate::mock::{GUILD_GAMES, GUILD_RUST, VC_LOUNGE};
        let mut a = app();
        let state = |guild: GuildId| VoiceState {
            guild_id: Some(guild),
            channel_id: Some(VC_LOUNGE),
            user_id: ALICE,
            session_id: String::new(),
            self_mute: false,
            self_deaf: false,
            mute: false,
            deaf: false,
            self_video: false,
            self_stream: false,
            suppress: false,
            user: None,
        };
        // Owner of the server: every change is offered.
        a.voice.members.insert(ALICE, state(GUILD_GAMES));
        assert_eq!(
            a.voice_changes_for(ALICE),
            vec![
                VoiceChange::Mute(true),
                VoiceChange::Deafen(true),
                VoiceChange::Disconnect
            ]
        );
        // Plain member of another server: nothing.
        a.voice.members.insert(ALICE, state(GUILD_RUST));
        assert!(a.voice_changes_for(ALICE).is_empty());
        // Never on oneself.
        a.voice.members.insert(ME, state(GUILD_GAMES));
        assert!(a.voice_changes_for(ME).is_empty());

        a.voice.members.insert(ALICE, state(GUILD_GAMES));
        people(
            &mut a,
            PeopleUi::VoiceMod {
                user: ALICE,
                change: VoiceChange::Mute(true),
            },
        );
        assert_eq!(a.voice.members.get(&ALICE).map(|v| v.mute), Some(true));
        // The menu now offers the opposite.
        assert!(
            a.voice_changes_for(ALICE)
                .contains(&VoiceChange::Mute(false))
        );
        people(
            &mut a,
            PeopleUi::VoiceMod {
                user: ALICE,
                change: VoiceChange::Disconnect,
            },
        );
        assert_eq!(a.voice.members.get(&ALICE).and_then(|v| v.channel_id), None);
        assert!(a.voice_changes_for(ALICE).is_empty());
    }

    #[test]
    fn ignoring_toggles_and_never_targets_oneself() {
        let mut a = app();
        people(&mut a, PeopleUi::Ignore(ALICE, true));
        assert!(a.people.ignored.contains(&ALICE));
        people(&mut a, PeopleUi::Ignore(ALICE, false));
        assert!(a.people.ignored.is_empty());
        people(&mut a, PeopleUi::Ignore(ME, true));
        assert!(a.people.ignored.is_empty());
    }
}
