//! The `Message` enum: UI events, network events and task completions.

use iced::widget::scrollable::Viewport;

use std::path::PathBuf;

use super::emoji::{PickerTarget, Section};
use super::folders::Folders;
use super::panels::Popover;
use super::rail::RailItem;
use super::upload::UploadEvent;
use crate::net;
use crate::net::extras::{
    ChannelNotify, DiscoverCategory, DiscoverPage, InvitePreview, MuteDuration, NotifyLevel,
};
use crate::net::model::*;
use crate::net::remote_auth::RaEvent;
use crate::net::rest::UploadFile;

#[derive(Debug, Clone)]
pub enum Message {
    Ui(Ui),
    Net(net::Event),
    Done(Done),
    /// Events from the system tray service.
    Tray(crate::tray::Event),
    /// Events from the running voice connection.
    Voice(crate::net::voice::VoiceEvent),
    /// Plugins: page input, plugin-thread output, task results.
    Plugin(super::plugins::PluginMsg),
    /// In-app updater (`crate::update`).
    Update(crate::update::UpdateMsg),
    /// Native Wayland drag and drop (`app::dnd`).
    Dnd(super::dnd::DndMsg),
}

/// User input.
#[derive(Debug, Clone)]
pub enum Ui {
    TokenInput(String),
    SubmitToken,
    RetryQr,
    /// "Log in with Discord's page": open discord.com/login in the helper.
    OpenWebLogin,
    /// Close Discord's page (kills the helper).
    CancelWebLogin,
    SelectHome,
    SelectGuild(GuildId),
    SelectChannel(ChannelId),
    ToggleCategory(ChannelId),
    /// Alt+Left / Alt+Right: back and forward through the visited channels.
    NavBack,
    NavForward,
    /// Ferrocord's own title bar and window edges.
    Chrome(super::chrome::ChromeUi),
    /// A navigation or panel keyboard shortcut.
    Hotkey(super::hotkeys::Hotkey),
    /// Test/automation hook: replace the composer text.
    ComposerChanged(String),
    /// An editor action in the composer.
    ComposerAction(iced::widget::text_editor::Action),
    Send,
    Scrolled(Viewport),
    RevealSpoiler(MessageId),
    /// Authorized apps and devices (settings).
    Access(super::access::AccessUi),
    /// Avatar, banner, colours and per-server profile (settings).
    OwnProfile(super::own_profile::OwnProfileUi),
    /// Uncovers the sensitive media of a message.
    RevealSensitive(MessageId),
    OpenUrl(String),
    // -- video player
    /// Play a video attachment or embed (downloads it first).
    PlayVideo(Box<crate::media::clip::Clip>),
    /// Stop the video and close its full-screen view.
    CloseVideo,
    VideoToggle,
    /// The seek slider moved to this position (ms).
    VideoSeekDrag(u64),
    VideoSeekRelease,
    /// A click on the waveform: go there at once (ms).
    VideoSeek(u64),
    /// Dismisses the "new messages" bar and divider.
    DismissNew,
    /// Opens or closes the preview of a text attachment.
    TogglePreview(Box<crate::net::model::Attachment>),
    VideoVolume(u8),
    VideoMute,
    VideoFullscreen,
    /// A link whose visible text differs from its target: ask first.
    ConfirmLink(String),
    CancelLink,
    /// Shows an image or GIF full-window.
    OpenLightbox(Box<super::lightbox::Lightbox>),
    CloseLightbox,
    /// Zoom the viewer in (`true`) or out.
    LightboxZoom(bool),
    /// Show the previous (-1) or next (1) image.
    LightboxStep(i32),
    /// The "X" on a message's embeds: sets `SUPPRESS_EMBEDS` on the message.
    SuppressEmbeds(MessageId),
    Logout,
    WindowFocus(bool),
    WindowOpened,
    Tick,
    /// The toast set at this generation has been shown long enough.
    ToastExpired(u64),
    // -- replies, jumps
    StartReply(MessageId),
    CancelReply,
    ToggleReplyMention,
    JumpTo {
        channel: ChannelId,
        message: MessageId,
    },
    JumpToPresent,
    // -- edit and delete
    StartEdit(MessageId),
    EditChanged(String),
    /// An editor action in the inline edit box.
    EditAction(iced::widget::text_editor::Action),
    SubmitEdit,
    CancelEdit,
    /// Up arrow in an empty composer.
    EditLast,
    DeleteClicked(MessageId),
    ConfirmDelete,
    CancelDelete,
    /// Escape: closes the topmost popup / cancels edit or reply.
    Escape,
    // -- message menus
    ContextMenu(MessageId),
    CloseMenu,
    CopyText(MessageId),
    CopyLink(MessageId),
    // -- reactions and emoji
    ToggleReaction(MessageId, Emoji),
    /// The pointer entered a reaction pill (its tooltip fetches the
    /// reactors after a short delay).
    ReactionHover(super::reactions::ReactionKey),
    ReactionUnhover(super::reactions::ReactionKey),
    /// The "Reactions" dialog of a message, on an emoji's tab (or the first).
    OpenReactors(MessageId, Option<Emoji>),
    /// A tab of the reactions dialog: emoji + burst.
    ReactorsTab(Emoji, bool),
    /// Next page of the open tab.
    ReactorsMore,
    CloseReactors,
    OpenEmojiPicker(PickerTarget),
    EmojiQuery(String),
    EmojiSection(Section),
    PickEmoji(Emoji),
    CloseEmojiPicker,
    /// "Send as image" on the Nitro lock footer of the emoji or sticker
    /// picker: uploads a scaled copy of the locked item.
    SendLockedAsImage,
    /// Closes the Nitro lock footer of the open picker.
    DismissLocked,
    /// Composer GIF button.
    OpenGifPicker,
    GifQuery(String),
    /// Sends the GIF with this Tenor URL to the open channel.
    PickGif(String),
    CloseGifPicker,
    /// Opens a page of the GIF picker's home screen (or goes back to it).
    GifPage(super::gifs::GifPage),
    /// The picker grid scrolled to this offset (px from the top).
    GifScrolled(f32),
    /// The pointer entered a picker tile (its page URL).
    GifHoverEnter(String),
    /// The pointer left a picker tile.
    GifHoverLeave(String),
    /// Saves or unsaves this GIF (the star on a picker tile).
    ToggleGifFavorite(Box<crate::net::model::Gif>),
    /// Composer sticker button.
    OpenStickerPicker,
    StickerQuery(String),
    /// Sends this sticker to the open channel.
    PickSticker(Snowflake),
    CloseStickerPicker,
    // -- attachments
    PickFiles,
    FileDropped(PathBuf),
    Paste,
    RemoveAttachment(usize),
    CancelUpload(u64),
    // -- member list, status, search
    ToggleMembers,
    MembersScrolled(Viewport),
    /// The member list of this server got no SYNC in time: show what the
    /// app already knows.
    MembersTimeout(GuildId, ChannelId),
    ToggleStatusMenu,
    SetStatus(Presence),
    SearchChanged(String),
    SubmitSearch,
    SearchPage(bool),
    /// Search result tab (messages, media, links, files).
    SearchTab(super::search::SearchTab),
    /// Search order: `true` = oldest first.
    SearchSort(bool),
    CloseSearch,
    /// A notification was clicked.
    OpenChannel(ChannelId),
    // -- window and tray
    /// The window's close button (or Alt+F4).
    CloseRequested,
    ToggleWindow,
    ShowWindow,
    HideWindow,
    Quit,
    OpenSettings,
    /// The mic / headphones arrow of the user panel: Settings on Voice & Video.
    OpenVoiceSettings,
    /// The pointer entered (`true`) or left a channel row of the sidebar.
    HoverChannel(ChannelId, bool),
    CloseSettings,
    ToggleCloseToTray,
    ToggleStartMinimized,
    /// Tray "Mute notifications" / settings toggle.
    ToggleMuted,
    ToggleAutostart,
    ToggleLinkHandler,
    ToggleStartMenu,
    /// How the window looked when it was closed.
    RememberWindow(super::window::Geometry),
    /// A `discord://` link handed over by the system.
    OpenDeepLink(String),
    /// "Reduce motion": no avatar, emoji, decoration or effect animation.
    ToggleReduceMotion,
    /// "Play GIFs automatically" in messages.
    ToggleAutoplayGifs,
    // -- profile popout and animation
    OpenProfile {
        user: UserId,
        guild: Option<GuildId>,
    },
    CloseProfile,
    /// The pointer entered a row / message with an avatar to animate.
    HoverEnter(super::anim::Hover),
    HoverLeave(super::anim::Hover),
    // -- channel header popovers
    TogglePopover(Popover),
    ClosePopover,
    SetChannelLevel(ChannelId, NotifyLevel),
    MuteChannel(ChannelId, MuteDuration),
    /// Mutes a server for a while (E2); `MuteGuild(g, false)` unmutes.
    MuteGuildFor(GuildId, MuteDuration),
    UnmuteChannel(ChannelId),
    Unpin(ChannelId, MessageId),
    InboxMore,
    InboxGuildOnly(bool),
    /// Inbox tab (Mentions / Unread).
    InboxTab(super::panels::InboxTab),
    /// Hide or show one kind of mention in the inbox.
    InboxFilter(super::panels::InboxFilter),
    /// Server administration (dropdown, Server Settings).
    Admin(super::guild_admin::AdminUi),
    /// The other pages of Server Settings.
    Server(super::guild_settings::ServerUi),
    /// Image menu / viewer actions (copy, save, link).
    Media(super::media_menu::MediaUi),
    /// Message menu and hover toolbar actions.
    Msg(super::message_actions::MsgUi),
    /// Thread actions and the thread list.
    Thread(super::threads::ThreadUi),
    Compose(super::compose::ComposeUi),
    /// "Select Text" on a message.
    Select(super::text_select::SelectUi),
    /// Channel administration (create, edit, delete, move).
    Channel(super::channel_admin::ChannelUi),
    /// Roles page and member moderation.
    Roles(super::role_admin::RoleUi),
    // -- add a server
    OpenAddServer,
    CloseAddServer,
    AddServerBack,
    AddServerCreate,
    AddServerJoin,
    CreateNameChanged(String),
    PickServerIcon,
    ClearServerIcon,
    SubmitCreate,
    JoinInputChanged(String),
    SubmitJoin,
    ConfirmJoin,
    /// "Join" on an invite card: the join dialog, on that invite.
    JoinFromCard(String),
    // -- discover
    OpenDiscover,
    CloseDiscover,
    DiscoverInput(String),
    DiscoverSubmit,
    DiscoverCategory(Option<u32>),
    DiscoverMore,
    DiscoverJoin(GuildId),
    DiscoverDetails(Option<GuildId>),
    // -- server rail: folders and drag and drop
    RailPress(RailItem),
    RailRelease(RailItem),
    RailEnter(RailItem),
    RailExit,
    /// Any left-button release: a drag that did not end on a rail item.
    DragEnd,
    RailMenu(RailItem),
    CloseRailMenu,
    // -- context menus (users, channels, servers)
    ContextOpen(super::context::CtxTarget),
    ContextClose,
    /// Opens (or closes, with `None`) the submenu of a row of the open
    /// context or rail menu.
    MenuSub(Option<usize>),
    CopyToClipboard(String),
    MentionUser(UserId),
    MarkChannelRead(ChannelId),
    MarkGuildRead(GuildId),
    MuteGuild(GuildId, bool),
    /// Folds (`true`) or unfolds every category of a server.
    CollapseCategories(GuildId, bool),
    /// "Hide Muted Channels" (`true`) / "Show All Channels" of a server.
    HideMuted(GuildId, bool),
    /// Role @mentions do not count in this server.
    SuppressRoles(GuildId, bool),
    /// Marks every channel under a category as read.
    MarkCategoryRead(ChannelId),
    /// Marks every server of a rail folder as read.
    MarkFolderRead(u64),
    SuppressEveryone(GuildId, bool),
    ToggleFolder(u64),
    CreateFolder(GuildId),
    MoveToFolder(GuildId, u64),
    RemoveFromFolder(GuildId),
    UngroupFolder(u64),
    OpenFolderSettings(u64),
    FolderNameChanged(String),
    FolderColor(Option<u32>),
    SaveFolder,
    CloseFolderSettings,
    // -- voice channels and calls
    Voice(super::voice::VoiceUi),
    /// User Settings screen.
    Settings(super::settings::SettingsUi),
    /// Friends page, Message Requests, conversation switcher.
    Friends(super::friends::FriendsUi),
    /// Remove / block / notes / nicknames of other people.
    People(super::people::PeopleUi),
    /// Close / pin DMs, group DMs.
    Dms(super::dms::DmUi),
}

/// Completion of a `Task`.
#[derive(Debug, Clone)]
pub enum Done {
    /// The event behind a card (`None`: gone or not visible).
    EventCard(
        crate::net::model::Snowflake,
        Option<Box<crate::net::content::ScheduledEvent>>,
    ),
    /// The invite behind a card (`None`: invalid).
    InviteCard(String, Option<Box<crate::net::extras::InvitePreview>>),
    /// A text attachment arrived (`None`: it failed).
    Preview(crate::net::model::Snowflake, Option<Vec<u8>>),
    /// Quit: the bounded shutdown work finished (or ran out of time).
    QuitReady,
    /// Autostart entry written or removed: the resulting state.
    AutostartChanged(Result<bool, String>),
    /// Initial autostart state read from disk.
    AutostartLoaded(bool),
    /// `discord://` registration written or restored: the resulting state.
    LinkHandlerChanged(Result<bool, String>),
    /// Initial `discord://` registration read from the registry.
    LinkHandlerLoaded(bool),
    /// Start menu shortcut created or removed: the resulting state.
    StartMenuChanged(Result<bool, String>),
    /// Whether the Start menu shortcut exists.
    StartMenuLoaded(bool),
    FontsLoaded,
    /// Keyring read: `Ok(true)` if a token was found (it is moved into the
    /// app through `TokenReady`, never through a cloned message).
    TokenRestored(Result<Option<crate::auth::secrets::Secret>, String>),
    /// `GET /users/@me` result for a token being validated.
    TokenValidated {
        result: Result<User, String>,
        revoked: bool,
    },
    TokenSaved(Result<(), String>),
    Qr(RaEvent),
    WebLogin(crate::auth::web_login::WebLoginEvent),
    CachedHistory {
        channel: ChannelId,
        messages: Vec<crate::net::model::Message>,
    },
    History {
        channel: ChannelId,
        older: bool,
        result: Result<Vec<crate::net::model::Message>, String>,
    },
    Sent {
        channel: ChannelId,
        nonce: String,
        result: Result<Box<crate::net::model::Message>, String>,
    },
    Image {
        key: String,
        bytes: Option<Vec<u8>>,
    },
    /// Download progress or helper event of a video playback session.
    Video {
        session: u32,
        progress: super::video::Progress,
    },
    Edited {
        channel: ChannelId,
        message: MessageId,
        result: Result<Box<crate::net::model::Message>, String>,
    },
    ActionFailed(String),
    /// `SUPPRESS_EMBEDS` was refused: put the embeds back.
    SuppressFailed {
        channel: ChannelId,
        message: MessageId,
        embeds: Vec<Embed>,
        flags: u64,
        error: String,
    },
    ReactionFailed {
        channel: ChannelId,
        message: MessageId,
        emoji: Emoji,
        change: super::state::ReactionChange,
        error: String,
    },
    /// Files chosen in the dialog or dropped (already stat-ed).
    FilesReady(Vec<Result<(UploadFile, bool), String>>),
    /// Result of a Ctrl+V clipboard probe; `pasted` are file paths that may
    /// also have been pasted as text.
    Pasted {
        files: Vec<Result<(UploadFile, bool), String>>,
        pasted: Vec<PathBuf>,
    },
    ClearHighlight(MessageId),
    /// User Settings tasks.
    Settings(Box<super::settings::SettingsDone>),
    Access(Box<super::access::AccessDone>),
    OwnProfile(Box<super::own_profile::OwnProfileDone>),
    /// Friends / Message Requests calls.
    Friends(Box<super::friends::FriendsDone>),
    /// Block / note / nickname calls.
    People(Box<super::people::PeopleDone>),
    /// DM / group DM calls.
    Dms(Box<super::dms::DmDone>),
    Upload {
        id: u64,
        event: UploadEvent,
    },
    /// The scaled copy of a locked emoji or sticker ("Send as image"),
    /// written to a temporary file, or why it could not be made.
    ImageCopy {
        channel: ChannelId,
        reply: Option<crate::net::rest::ReplyTarget>,
        result: Result<UploadFile, String>,
    },
    /// A window around a message (jump), or `None` when loading failed.
    Around {
        channel: ChannelId,
        target: MessageId,
        result: Result<Vec<crate::net::model::Message>, String>,
    },
    /// Newer messages after a detached window.
    Newer {
        channel: ChannelId,
        result: Result<Vec<crate::net::model::Message>, String>,
    },
    Search {
        generation: u64,
        result: Result<SearchPage, String>,
    },
    /// The GIF search debounce timer of this generation fired.
    GifSearchDue(u64),
    /// The pointer rested on a reaction pill (generation of that hover).
    ReactionHoverDue(u64),
    /// `GET .../reactions/{emoji}` finished.
    Reactors {
        fetch: Box<super::reactions::Fetch>,
        result: Result<Vec<User>, String>,
    },
    Gifs {
        generation: u64,
        result: Result<Vec<crate::net::model::Gif>, String>,
    },
    /// A GIF picker tile's animation, decoded off the UI thread (`None`:
    /// every source failed).
    GifAnim {
        key: String,
        anim: Option<std::sync::Arc<super::anim::Anim>>,
    },
    /// The saved GIFs were prefetched into the disk cache (files fetched).
    GifPrefetched(usize),
    /// Time for the background warm-up of the saved GIFs after login.
    GifWarmup,
    /// A GIF picker still, decoded and downscaled (`None`: every source
    /// failed).
    GifThumb {
        key: String,
        image: Option<(u32, u32, Vec<u8>)>,
    },
    /// The saved GIFs after a load or a save; `rollback` restores the list
    /// from before an optimistic change that failed.
    GifFavorites {
        generation: u64,
        result: Result<Vec<crate::net::frecency::FavoriteGif>, String>,
        rollback: Option<Vec<crate::net::frecency::FavoriteGif>>,
    },
    /// Delay after a jump so the new rows are laid out before scrolling.
    ScrollToMessage(MessageId),
    StatusSaved(Result<(), String>),
    Pins {
        generation: u64,
        result: Result<Vec<crate::net::model::Message>, String>,
    },
    Mentions {
        generation: u64,
        result: Result<Vec<crate::net::model::Message>, String>,
    },
    /// Result of saving a channel's notification override; on failure the
    /// previous value is restored.
    NotifySaved {
        channel: ChannelId,
        previous: ChannelNotify,
        result: Result<(), String>,
    },
    Unpinned {
        channel: ChannelId,
        message: MessageId,
        result: Result<(), String>,
    },
    Invite {
        generation: u64,
        result: Result<InvitePreview, String>,
    },
    Joined {
        generation: u64,
        result: Result<(GuildId, String), String>,
    },
    Created(Result<(GuildId, String), String>),
    Admin(super::guild_admin::AdminDone),
    Server {
        guild: crate::net::model::GuildId,
        done: super::guild_settings::ServerDone,
    },
    Msg(super::message_actions::MsgDone),
    Thread(super::threads::ThreadDone),
    Compose(super::compose::ComposeDone),
    Media(super::media_menu::MediaDone),
    Channel(super::channel_admin::ChannelDone),
    Roles(super::role_admin::RoleDone),
    /// Server icon chosen: `(path, data URI)` or the reason it was refused;
    /// `None` when the dialog was cancelled.
    IconPicked(Option<Result<(PathBuf, String), String>>),
    DiscoverCategories(Result<Vec<DiscoverCategory>, String>),
    DiscoverPage {
        generation: u64,
        result: Result<DiscoverPage, String>,
    },
    DiscoverJoined {
        guild: GuildId,
        result: Result<(), String>,
    },
    FoldersSaved {
        previous: Folders,
        result: Result<(), String>,
    },
    Voice(super::voice::VoiceDone),
    Profile {
        key: super::profile::Key,
        result: Result<Box<crate::net::cosmetics::Profile>, String>,
    },
    ProfileEffects(Result<Vec<crate::net::cosmetics::ProfileEffect>, String>),
    /// A decoded animation (or `None` when it failed / is not animated).
    Anim {
        key: String,
        class: super::anim::Class,
        anim: Option<std::sync::Arc<super::anim::Anim>>,
    },
    Screenshot(iced::window::Screenshot),
    ScreenshotReady,
    Ignored,
}

impl From<Ui> for Message {
    fn from(u: Ui) -> Self {
        Message::Ui(u)
    }
}
