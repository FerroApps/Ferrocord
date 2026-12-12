//! Direct messages and group DMs: close a DM, pin DMs to the top of the
//! list, create a group, add or remove people, rename it, change its icon,
//! leave it and make an invite link.
//!
//! Nothing here runs on its own: every call starts from one explicit click
//! (a menu item or a dialog button), the ones that act on other people
//! (create a group, add people, invite link) from a dialog button. `--mock`
//! and the tests never reach Discord.

use iced::Task;

use super::friends::{FriendsTab, rows};
use super::state::ChatState;
use super::{App, Done, Message, Ui, View};
use crate::i18n::{tr, trf};
use crate::net::Event;
use crate::net::model::*;

/// `meta` key of the pinned DMs (a JSON list of channel ids; this client only).
pub const PINNED_KEY: &str = "pinned_dms";
/// Most people a group DM holds besides the current user (Discord: 10 in all).
pub const GROUP_OTHERS_MAX: usize = 9;
/// Longest group name Discord accepts, in characters.
pub const NAME_MAX: usize = 100;

/// What the open dialog is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmDialogKind {
    /// Pick friends and create a group DM.
    NewGroup,
    /// Pick friends to add to this group DM; also offers an invite link.
    AddPeople(ChannelId),
    Rename(ChannelId),
    /// Leaving a group asks once.
    Leave(ChannelId),
}

/// The open dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmDialog {
    pub kind: DmDialogKind,
    /// The new group name (rename dialog).
    pub text: String,
    /// The friend filter of the picker.
    pub query: String,
    pub picked: Vec<UserId>,
    pub busy: bool,
    pub error: Option<String>,
    /// Invite link of the group, once asked for.
    pub invite: Option<String>,
}

impl DmDialog {
    fn new(kind: DmDialogKind, text: String) -> Self {
        Self {
            kind,
            text,
            query: String::new(),
            picked: Vec::new(),
            busy: false,
            error: None,
            invite: None,
        }
    }

    /// Whether the dialog has a friend picker.
    pub fn has_picker(&self) -> bool {
        matches!(
            self.kind,
            DmDialogKind::NewGroup | DmDialogKind::AddPeople(_)
        )
    }
}

#[derive(Debug, Default)]
pub struct DmState {
    pub dialog: Option<DmDialog>,
    /// Pinned DMs, in the order they were pinned.
    pub pinned: Vec<ChannelId>,
}

#[derive(Debug, Clone)]
pub enum DmUi {
    /// "Close DM": takes a 1:1 conversation out of the list.
    Close(ChannelId),
    /// Pins (`true`) or unpins a conversation.
    Pin(ChannelId, bool),
    Ask(DmDialogKind),
    Input(String),
    Query(String),
    TogglePick(UserId),
    Confirm,
    Cancel,
    /// Opens the file dialog for the group icon.
    PickIcon(ChannelId),
    /// "Add Friends to DM" in a 1:1 conversation: the new-group picker with
    /// the other person already picked.
    NewGroupWith(UserId),
    /// Asks Discord for an invite link of the group.
    CreateInvite(ChannelId),
    /// Takes one person out of the group.
    RemoveMember(ChannelId, UserId),
}

#[derive(Debug, Clone)]
pub enum DmDone {
    /// A DM was closed or a group left.
    Closed {
        channel: ChannelId,
        result: Result<(), String>,
    },
    GroupCreated {
        result: Result<(Box<Channel>, Vec<User>), String>,
    },
    Added {
        channel: ChannelId,
        added: Vec<UserId>,
        error: Option<String>,
    },
    Removed {
        channel: ChannelId,
        user: UserId,
        result: Result<(), String>,
    },
    Renamed {
        channel: ChannelId,
        name: Option<String>,
        result: Result<(), String>,
    },
    IconPicked {
        channel: ChannelId,
        picked: Option<Result<(std::path::PathBuf, String), String>>,
    },
    IconSet {
        result: Result<(), String>,
    },
    Invite {
        channel: ChannelId,
        result: Result<String, String>,
    },
}

pub fn input_id() -> iced::widget::Id {
    iced::widget::Id::new("dm-dialog-input")
}

fn msg(d: DmDone) -> Message {
    Message::Done(Done::Dms(Box::new(d)))
}

/// DMs for the sidebar: the pinned ones first (in pin order), then the rest
/// by recent activity.
pub fn ordered<'a>(chat: &'a ChatState, pinned: &[ChannelId]) -> Vec<&'a Channel> {
    let all = chat.dm_list();
    let mut v: Vec<&'a Channel> = pinned
        .iter()
        .filter_map(|id| all.iter().copied().find(|c| c.id == *id))
        .collect();
    v.extend(all.into_iter().filter(|c| !pinned.contains(&c.id)));
    v
}

/// Friends the picker offers: not already in the group, filtered by the
/// dialog's query, by name.
pub fn candidates(chat: &ChatState, d: &DmDialog) -> Vec<(UserId, String)> {
    let present: Vec<UserId> = match d.kind {
        DmDialogKind::AddPeople(c) => chat
            .channels
            .get(&c)
            .map(|c| c.recipients.clone())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    rows(chat, FriendsTab::All, &d.query)
        .into_iter()
        .filter(|r| !present.contains(&r.user))
        .map(|r| (r.user, r.name))
        .collect()
}

/// How many more people the dialog's group can take.
pub fn room_left(chat: &ChatState, d: &DmDialog) -> usize {
    let have = match d.kind {
        DmDialogKind::AddPeople(c) => chat.channels.get(&c).map_or(0, |c| c.recipients.len()),
        _ => 0,
    };
    GROUP_OTHERS_MAX.saturating_sub(have)
}

/// Whether the dialog's primary button may be pressed.
pub fn can_confirm(chat: &ChatState, d: &DmDialog) -> bool {
    if d.busy {
        return false;
    }
    match d.kind {
        DmDialogKind::NewGroup => (2..=room_left(chat, d)).contains(&d.picked.len()),
        DmDialogKind::AddPeople(_) => !d.picked.is_empty() && d.picked.len() <= room_left(chat, d),
        DmDialogKind::Rename(_) => d.text.chars().count() <= NAME_MAX,
        DmDialogKind::Leave(_) => true,
    }
}

fn pins_json(pinned: &[ChannelId]) -> String {
    let ids: Vec<u64> = pinned.iter().map(|c| c.0).collect();
    serde_json::to_string(&ids).unwrap_or_default()
}

/// Reads the pinned list stored by [`pins_json`].
pub fn pins_from_json(json: &str) -> Vec<ChannelId> {
    serde_json::from_str::<Vec<u64>>(json)
        .unwrap_or_default()
        .into_iter()
        .map(Snowflake)
        .collect()
}

impl App {
    /// Whether `c` is a group DM.
    fn is_group(&self, c: ChannelId) -> bool {
        self.chat
            .channels
            .get(&c)
            .is_some_and(|c| c.kind == ChannelKind::GroupDm)
    }

    fn save_pins(&self) {
        if let Err(e) = self
            .store
            .set_meta(PINNED_KEY, &pins_json(&self.dms.pinned))
        {
            tracing::warn!(error = %e, "could not save the pinned DMs");
        }
    }

    pub(super) fn update_dms(&mut self, u: DmUi) -> Task<Message> {
        match u {
            DmUi::Close(c) => self.close_dm(c),
            DmUi::Pin(c, on) => {
                self.ctx_menu = None;
                self.dms.pinned.retain(|p| *p != c);
                if on {
                    self.dms.pinned.push(c);
                }
                self.save_pins();
                Task::none()
            }
            DmUi::Ask(kind) => {
                self.ctx_menu = None;
                let text = match kind {
                    DmDialogKind::Rename(c) => self
                        .chat
                        .channels
                        .get(&c)
                        .and_then(|c| c.name.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                if let DmDialogKind::AddPeople(c) | DmDialogKind::Rename(c) | DmDialogKind::Leave(c) =
                    kind
                    && !self.is_group(c)
                {
                    return Task::none();
                }
                self.dms.dialog = Some(DmDialog::new(kind, text));
                match kind {
                    DmDialogKind::Leave(_) => Task::none(),
                    _ => iced::widget::operation::focus(input_id()),
                }
            }
            DmUi::NewGroupWith(user) => {
                self.ctx_menu = None;
                let mut d = DmDialog::new(DmDialogKind::NewGroup, String::new());
                d.picked.push(user);
                self.dms.dialog = Some(d);
                iced::widget::operation::focus(input_id())
            }
            DmUi::Input(s) => {
                if let Some(d) = self.dms.dialog.as_mut() {
                    if d.has_picker() {
                        d.query = s.chars().take(100).collect();
                    } else {
                        d.text = s.chars().take(NAME_MAX).collect();
                    }
                    d.error = None;
                }
                Task::none()
            }
            DmUi::Query(s) => {
                if let Some(d) = self.dms.dialog.as_mut() {
                    d.query = s.chars().take(100).collect();
                }
                Task::none()
            }
            DmUi::TogglePick(user) => {
                let room = self
                    .dms
                    .dialog
                    .as_ref()
                    .map_or(0, |d| room_left(&self.chat, d));
                if let Some(d) = self.dms.dialog.as_mut()
                    && !d.busy
                {
                    if let Some(i) = d.picked.iter().position(|p| *p == user) {
                        d.picked.remove(i);
                    } else if d.picked.len() < room {
                        d.picked.push(user);
                    }
                    d.error = None;
                }
                Task::none()
            }
            DmUi::Confirm => self.confirm_dm_dialog(),
            DmUi::Cancel => {
                self.dms.dialog = None;
                Task::none()
            }
            DmUi::PickIcon(c) => {
                self.ctx_menu = None;
                if self.cfg.mock || !self.is_group(c) {
                    return Task::none();
                }
                Task::perform(super::features::pick_icon_file(), move |picked| {
                    msg(DmDone::IconPicked { channel: c, picked })
                })
            }
            DmUi::CreateInvite(c) => self.group_invite(c),
            DmUi::RemoveMember(c, user) => {
                self.ctx_menu = None;
                if !self.is_group(c) {
                    return Task::none();
                }
                if self.cfg.mock {
                    return Task::done(msg(DmDone::Removed {
                        channel: c,
                        user,
                        result: Ok(()),
                    }));
                }
                let rest = self.rest.clone();
                Task::perform(
                    async move { rest.remove_group_recipient(c, user).await },
                    move |r| {
                        msg(DmDone::Removed {
                            channel: c,
                            user,
                            result: r.map_err(|e| e.user_message()),
                        })
                    },
                )
            }
        }
    }

    /// `DELETE /channels/{id}` closes a 1:1 DM (and leaves a group).
    fn close_channel_call(&mut self, c: ChannelId) -> Task<Message> {
        if self.cfg.mock {
            return Task::done(msg(DmDone::Closed {
                channel: c,
                result: Ok(()),
            }));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.delete_channel(c).await }, move |r| {
            msg(DmDone::Closed {
                channel: c,
                result: r.map_err(|e| e.user_message()),
            })
        })
    }

    fn close_dm(&mut self, c: ChannelId) -> Task<Message> {
        self.ctx_menu = None;
        let is_dm = self
            .chat
            .channels
            .get(&c)
            .is_some_and(|c| c.kind == ChannelKind::Dm);
        if !is_dm {
            return Task::none();
        }
        self.close_channel_call(c)
    }

    fn group_invite(&mut self, c: ChannelId) -> Task<Message> {
        if !self.is_group(c) {
            return Task::none();
        }
        if self.cfg.mock {
            return Task::done(msg(DmDone::Invite {
                channel: c,
                result: Ok("ferro-mock".into()),
            }));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.create_invite(c).await }, move |r| {
            msg(DmDone::Invite {
                channel: c,
                result: r.map_err(|e| e.user_message()),
            })
        })
    }

    fn confirm_dm_dialog(&mut self) -> Task<Message> {
        let Some(d) = self.dms.dialog.as_ref() else {
            return Task::none();
        };
        if !can_confirm(&self.chat, d) {
            return Task::none();
        }
        let kind = d.kind;
        let picked = d.picked.clone();
        let text = d.text.trim().to_owned();
        match kind {
            DmDialogKind::Leave(c) => {
                if let Some(d) = self.dms.dialog.as_mut() {
                    d.busy = true;
                }
                self.close_channel_call(c)
            }
            DmDialogKind::NewGroup => {
                if let Some(d) = self.dms.dialog.as_mut() {
                    d.busy = true;
                }
                if self.cfg.mock {
                    let c = Channel {
                        id: Snowflake(9_500_000 + picked.first().map_or(0, |u| u.0)),
                        kind: ChannelKind::GroupDm,
                        guild_id: None,
                        name: None,
                        topic: None,
                        position: 0,
                        parent_id: None,
                        last_message_id: None,
                        recipients: picked,
                        nsfw: false,
                        overwrites: vec![],
                        message_request: false,
                        spam: false,
                        slowmode: 0,
                        voice: Default::default(),
                        default_auto_archive: 0,
                        thread: None,
                    };
                    return Task::done(msg(DmDone::GroupCreated {
                        result: Ok((Box::new(c), vec![])),
                    }));
                }
                let rest = self.rest.clone();
                Task::perform(async move { rest.create_group_dm(&picked).await }, |r| {
                    msg(DmDone::GroupCreated {
                        result: r
                            .map(|(c, us)| (Box::new(c), us))
                            .map_err(|e| e.user_message()),
                    })
                })
            }
            DmDialogKind::AddPeople(c) => {
                if let Some(d) = self.dms.dialog.as_mut() {
                    d.busy = true;
                }
                if self.cfg.mock {
                    return Task::done(msg(DmDone::Added {
                        channel: c,
                        added: picked,
                        error: None,
                    }));
                }
                let rest = self.rest.clone();
                Task::perform(
                    async move {
                        let mut added = Vec::new();
                        let mut error = None;
                        for u in picked {
                            match rest.add_group_recipient(c, u).await {
                                Ok(()) => added.push(u),
                                Err(e) => {
                                    error = Some(e.user_message());
                                    break;
                                }
                            }
                        }
                        (added, error)
                    },
                    move |(added, error)| {
                        msg(DmDone::Added {
                            channel: c,
                            added,
                            error,
                        })
                    },
                )
            }
            DmDialogKind::Rename(c) => {
                if let Some(d) = self.dms.dialog.as_mut() {
                    d.busy = true;
                }
                let name = (!text.is_empty()).then_some(text);
                if self.cfg.mock {
                    return Task::done(msg(DmDone::Renamed {
                        channel: c,
                        name,
                        result: Ok(()),
                    }));
                }
                let rest = self.rest.clone();
                Task::perform(
                    {
                        let name = name.clone();
                        async move { rest.rename_group(c, name.as_deref()).await }
                    },
                    move |r| {
                        msg(DmDone::Renamed {
                            channel: c,
                            name: name.clone(),
                            result: r.map_err(|e| e.user_message()),
                        })
                    },
                )
            }
        }
    }

    fn dm_dialog_error(&mut self, e: String) {
        if let Some(d) = self.dms.dialog.as_mut() {
            d.busy = false;
            d.error = Some(e);
        }
    }

    pub(super) fn on_dms_done(&mut self, d: DmDone) -> Task<Message> {
        match d {
            DmDone::Closed { channel, result } => match result {
                Ok(()) => {
                    self.dms.dialog = None;
                    // CHANNEL_DELETE follows; drop it now so nothing
                    // reopens it.
                    let ctx = self.ctx();
                    let _ = self.chat.apply_event(&Event::ChannelDelete(channel), &ctx);
                    if self.dms.pinned.contains(&channel) {
                        self.dms.pinned.retain(|p| *p != channel);
                        self.save_pins();
                    }
                    if self.view == View::Home(Some(channel)) {
                        return self.switch_view(View::Home(None));
                    }
                    Task::none()
                }
                Err(e) => {
                    if self.dms.dialog.is_some() {
                        self.dm_dialog_error(e);
                    } else {
                        self.toast = Some(trf(
                            tr("Could not close the conversation: {e}"),
                            &[("e", &e)],
                        ));
                    }
                    Task::none()
                }
            },
            DmDone::GroupCreated { result } => match result {
                Ok((c, users)) => {
                    self.dms.dialog = None;
                    let id = c.id;
                    let ctx = self.ctx();
                    let _ = self.chat.apply_event(&Event::ChannelUpsert(c, users), &ctx);
                    self.update_ui(Ui::SelectChannel(id))
                }
                Err(e) => {
                    self.dm_dialog_error(e);
                    Task::none()
                }
            },
            DmDone::Added {
                channel,
                added,
                error,
            } => {
                for u in &added {
                    if let Some(c) = self.chat.channels.get_mut(&channel)
                        && !c.recipients.contains(u)
                    {
                        c.recipients.push(*u);
                    }
                }
                match error {
                    None => {
                        if let Some(d) = self.dms.dialog.as_mut() {
                            d.busy = false;
                            d.picked.clear();
                        }
                        self.dms.dialog = None;
                    }
                    Some(e) => {
                        if let Some(d) = self.dms.dialog.as_mut() {
                            d.picked.retain(|p| !added.contains(p));
                        }
                        self.dm_dialog_error(e);
                    }
                }
                Task::none()
            }
            DmDone::Removed {
                channel,
                user,
                result,
            } => {
                match result {
                    Ok(()) => {
                        if let Some(c) = self.chat.channels.get_mut(&channel) {
                            c.recipients.retain(|u| *u != user);
                        }
                    }
                    Err(e) => {
                        self.toast = Some(trf(
                            tr("Could not remove the person from the group: {e}"),
                            &[("e", &e)],
                        ));
                    }
                }
                Task::none()
            }
            DmDone::Renamed {
                channel,
                name,
                result,
            } => {
                match result {
                    Ok(()) => {
                        self.dms.dialog = None;
                        if let Some(c) = self.chat.channels.get_mut(&channel) {
                            c.name = name;
                        }
                    }
                    Err(e) => self.dm_dialog_error(e),
                }
                Task::none()
            }
            DmDone::IconPicked { channel, picked } => match picked {
                None => Task::none(),
                Some(Err(e)) => {
                    self.toast = Some(e);
                    Task::none()
                }
                Some(Ok((_, uri))) => {
                    let rest = self.rest.clone();
                    Task::perform(
                        async move { rest.set_group_icon(channel, &uri).await },
                        |r| {
                            msg(DmDone::IconSet {
                                result: r.map_err(|e| e.user_message()),
                            })
                        },
                    )
                }
            },
            DmDone::IconSet { result } => {
                self.toast = Some(match result {
                    Ok(()) => tr("Group icon updated.").to_owned(),
                    Err(e) => trf(tr("Could not change the group icon: {e}"), &[("e", &e)]),
                });
                Task::none()
            }
            DmDone::Invite { result, .. } => {
                match result {
                    Ok(code) => {
                        if let Some(d) = self.dms.dialog.as_mut() {
                            d.invite = Some(format!("https://discord.gg/{code}"));
                            d.error = None;
                        }
                    }
                    Err(e) => self.dm_dialog_error(e),
                }
                Task::none()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dm(id: u64, kind: ChannelKind, last: u64, recipients: Vec<u64>) -> Channel {
        Channel {
            id: Snowflake(id),
            kind,
            guild_id: None,
            name: None,
            topic: None,
            position: 0,
            parent_id: None,
            last_message_id: Some(Snowflake(last)),
            recipients: recipients.into_iter().map(Snowflake).collect(),
            nsfw: false,
            overwrites: vec![],
            message_request: false,
            spam: false,
            slowmode: 0,
            voice: Default::default(),
            default_auto_archive: 0,
            thread: None,
        }
    }

    fn chat() -> ChatState {
        let mut c = ChatState::default();
        for ch in [
            dm(1, ChannelKind::Dm, 300, vec![11]),
            dm(2, ChannelKind::Dm, 200, vec![12]),
            dm(3, ChannelKind::GroupDm, 100, vec![13, 14]),
        ] {
            c.channels.insert(ch.id, ch);
        }
        for (id, name) in [
            (11u64, "ann"),
            (12, "ben"),
            (13, "cy"),
            (14, "di"),
            (15, "ed"),
        ] {
            c.users.insert(
                Snowflake(id),
                User {
                    id: Snowflake(id),
                    username: name.into(),
                    ..Default::default()
                },
            );
            c.relationships.insert(
                Snowflake(id),
                Relationship {
                    user_id: Snowflake(id),
                    kind: RelationshipKind::Friend,
                    nickname: None,
                },
            );
        }
        c
    }

    fn ids(v: Vec<&Channel>) -> Vec<u64> {
        v.into_iter().map(|c| c.id.0).collect()
    }

    #[test]
    fn pinned_dms_come_first_in_pin_order() {
        let c = chat();
        assert_eq!(ids(ordered(&c, &[])), [1, 2, 3]);
        assert_eq!(ids(ordered(&c, &[Snowflake(3)])), [3, 1, 2]);
        assert_eq!(ids(ordered(&c, &[Snowflake(3), Snowflake(2)])), [3, 2, 1]);
        // A pinned channel that is gone is skipped.
        assert_eq!(ids(ordered(&c, &[Snowflake(99), Snowflake(2)])), [2, 1, 3]);
    }

    #[test]
    fn pins_round_trip_through_json() {
        let pins = vec![Snowflake(5), Snowflake(2)];
        assert_eq!(pins_from_json(&pins_json(&pins)), pins);
        assert!(pins_from_json("not json").is_empty());
    }

    #[test]
    fn the_picker_offers_friends_not_yet_in_the_group() {
        let c = chat();
        let d = DmDialog::new(DmDialogKind::AddPeople(Snowflake(3)), String::new());
        let names: Vec<String> = candidates(&c, &d).into_iter().map(|(_, n)| n).collect();
        assert_eq!(names, ["ann", "ben", "ed"]);
        let mut d = DmDialog::new(DmDialogKind::NewGroup, String::new());
        d.query = "AN".into();
        let names: Vec<String> = candidates(&c, &d).into_iter().map(|(_, n)| n).collect();
        assert_eq!(names, ["ann"]);
    }

    #[test]
    fn a_new_group_needs_two_people_and_a_group_has_a_cap() {
        let c = chat();
        let mut d = DmDialog::new(DmDialogKind::NewGroup, String::new());
        assert!(!can_confirm(&c, &d));
        d.picked = vec![Snowflake(11)];
        assert!(!can_confirm(&c, &d));
        d.picked.push(Snowflake(12));
        assert!(can_confirm(&c, &d));
        d.busy = true;
        assert!(!can_confirm(&c, &d));
        // The group of two recipients has room for seven more.
        let d = DmDialog::new(DmDialogKind::AddPeople(Snowflake(3)), String::new());
        assert_eq!(room_left(&c, &d), GROUP_OTHERS_MAX - 2);
    }

    #[test]
    fn group_name_limit_blocks_rename() {
        let c = chat();
        let mut d = DmDialog::new(DmDialogKind::Rename(Snowflake(3)), "ok".into());
        assert!(can_confirm(&c, &d));
        d.text = "x".repeat(NAME_MAX + 1);
        assert!(!can_confirm(&c, &d));
    }

    fn app() -> App {
        App::boot(crate::config::Config::for_tests()).0
    }

    #[test]
    fn adding_friends_to_a_one_to_one_dm_opens_the_group_picker_with_them_picked() {
        let mut a = app();
        let _ = a.update_dms(DmUi::NewGroupWith(Snowflake(42)));
        let d = a.dms.dialog.as_ref().expect("dialog");
        assert_eq!(d.kind, DmDialogKind::NewGroup);
        assert_eq!(d.picked, vec![Snowflake(42)]);
    }

    #[test]
    fn closing_a_dm_drops_it_and_its_pin() {
        let mut a = app();
        let ch = dm(7_000, ChannelKind::Dm, 5, vec![42]);
        a.chat.channels.insert(ch.id, ch);
        a.dms.pinned.push(Snowflake(7_000));
        let _ = a.on_dms_done(DmDone::Closed {
            channel: Snowflake(7_000),
            result: Ok(()),
        });
        assert!(!a.chat.channels.contains_key(&Snowflake(7_000)));
        assert!(a.dms.pinned.is_empty());
    }

    #[test]
    fn a_failed_close_keeps_the_dm() {
        let mut a = app();
        let ch = dm(7_001, ChannelKind::Dm, 5, vec![42]);
        a.chat.channels.insert(ch.id, ch);
        let _ = a.on_dms_done(DmDone::Closed {
            channel: Snowflake(7_001),
            result: Err("nope".into()),
        });
        assert!(a.chat.channels.contains_key(&Snowflake(7_001)));
        assert!(a.toast.is_some());
    }

    #[test]
    fn adding_and_removing_people_updates_the_group() {
        let mut a = app();
        let ch = dm(7_002, ChannelKind::GroupDm, 5, vec![1, 2]);
        a.chat.channels.insert(ch.id, ch);
        let _ = a.on_dms_done(DmDone::Added {
            channel: Snowflake(7_002),
            added: vec![Snowflake(3)],
            error: None,
        });
        assert_eq!(a.chat.channels[&Snowflake(7_002)].recipients.len(), 3);
        let _ = a.on_dms_done(DmDone::Removed {
            channel: Snowflake(7_002),
            user: Snowflake(1),
            result: Ok(()),
        });
        let r = &a.chat.channels[&Snowflake(7_002)].recipients;
        assert_eq!(r, &[Snowflake(2), Snowflake(3)]);
    }

    #[test]
    fn renaming_sets_and_clears_the_group_name() {
        let mut a = app();
        let ch = dm(7_003, ChannelKind::GroupDm, 5, vec![1, 2]);
        a.chat.channels.insert(ch.id, ch);
        let _ = a.on_dms_done(DmDone::Renamed {
            channel: Snowflake(7_003),
            name: Some("Crew".into()),
            result: Ok(()),
        });
        assert_eq!(
            a.chat.channels[&Snowflake(7_003)].name.as_deref(),
            Some("Crew")
        );
        let _ = a.on_dms_done(DmDone::Renamed {
            channel: Snowflake(7_003),
            name: None,
            result: Ok(()),
        });
        assert_eq!(a.chat.channels[&Snowflake(7_003)].name, None);
    }
}
