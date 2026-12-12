//! Actions of the message context menu and hover toolbar beyond reply, edit
//! and delete (`app::actions`): pinning, "Mark Unread", forwarding and the like.

use iced::Task;

use super::embeds::web_url;
use super::friends::{SwitchTarget, switcher_hits};
use super::markdown::{Block, Inline};
use super::permissions::{CREATE_PUBLIC_THREADS, SEND_MESSAGES, VIEW_CHANNEL};
use super::speech;
use super::state::ChatState;
use super::{App, Done, Message, Ui, now_ms};
use crate::i18n::{tr, trf};
use crate::net::model::*;

#[derive(Debug, Clone)]
pub enum MsgUi {
    Pin(MessageId),
    /// "Publish" a message of an announcement channel to its followers.
    Publish(MessageId),
    MarkUnread(MessageId),
    /// A quick reaction picked in the message menu.
    React(MessageId, Emoji),
    /// "Copy Link" on a link of a message.
    CopyUrl(String),
    /// "Open Link": a masked one asks first, like a click on it.
    OpenLink {
        url: String,
        masked: bool,
    },
    /// Saves or unsaves a GIF of a message as a favourite.
    FavoriteGif(Box<Gif>),
    /// Shift was pressed or released: only redraws the hover toolbar.
    ShiftChanged,
    /// "Speak Message": reads it aloud.
    Speak(MessageId),
    StopSpeaking,
    /// Moderation: removes every reaction of a message.
    ClearReactions(MessageId),
    /// Moderation: removes everyone's reaction with one emoji.
    ClearEmoji(MessageId, Emoji),
    /// Moderation: removes one person's reaction.
    RemoveReactor(MessageId, Emoji, UserId),
    /// Opens "Forward To" for a message of the open channel.
    OpenForward(MessageId),
    ForwardQuery(String),
    ForwardNote(String),
    ForwardTo(ChannelId),
    /// Opens "Create Thread" for a message of the open channel.
    OpenThread(MessageId),
    ThreadName(String),
    CreateThread,
    CloseDialog,
    /// "Wave to say hi!" on a member join: replies to it with a wave, only
    /// because the user pressed it.
    Wave(MessageId),
}

#[derive(Debug, Clone)]
pub enum MsgDone {
    Pinned(Result<(), String>),
    Published(Result<(), String>),
    Spoken(bool),
    Forwarded(ChannelId, Result<(), String>),
    ThreadCreated(GuildId, Result<ChannelId, String>),
}

/// Links listed in a message menu.
const MENU_LINKS: usize = 3;

/// A web link written in a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageLink {
    pub url: String,
    /// The visible text is not the address.
    pub masked: bool,
}

impl MessageLink {
    /// The host, to tell several links apart.
    pub fn host(&self) -> &str {
        let rest = self.url.split_once("://").map_or("", |(_, r)| r);
        rest.split(['/', '?', '#']).next().unwrap_or_default()
    }
}

/// The distinct web links of a parsed message, in order, at most
/// [`MENU_LINKS`].
pub fn links(blocks: &[Block]) -> Vec<MessageLink> {
    fn inline(v: &[Inline], out: &mut Vec<MessageLink>) {
        for i in v {
            match i {
                Inline::Link { url, label } => {
                    if web_url(url).is_some() && !out.iter().any(|l| l.url == *url) {
                        let masked = !matches!(label.as_slice(), [Inline::Text(t)] if t == url);
                        out.push(MessageLink {
                            url: url.clone(),
                            masked,
                        });
                    }
                }
                Inline::Bold(c)
                | Inline::Italic(c)
                | Inline::Underline(c)
                | Inline::Strike(c)
                | Inline::Spoiler(c) => inline(c, out),
                _ => {}
            }
        }
    }
    fn block(blocks: &[Block], out: &mut Vec<MessageLink>) {
        for b in blocks {
            match b {
                Block::Paragraph(v) | Block::Heading(_, v) | Block::Subtext(v) => inline(v, out),
                Block::Quote(inner) => block(inner, out),
                Block::List(items) => items.iter().for_each(|v| inline(v, out)),
                Block::CodeBlock { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    block(blocks, &mut out);
    out.truncate(MENU_LINKS);
    out
}

/// The first GIF of a message (a `gifv` embed), as the picker saves them.
pub fn message_gif(m: &crate::net::model::Message) -> Option<Gif> {
    m.parts().flat_map(|p| p.embeds.iter()).find_map(|e| {
        if e.kind.as_deref() != Some("gifv") {
            return None;
        }
        let url = e.url.clone()?;
        let still = e.thumbnail.as_ref().or(e.image.as_ref());
        let preview = still
            .map(|s| s.download_url().to_owned())
            .unwrap_or_default();
        let src = e
            .video
            .as_ref()
            .map(|v| v.download_url().to_owned())
            .unwrap_or_default();
        if src.is_empty() && preview.is_empty() {
            return None;
        }
        let size = e
            .video
            .as_ref()
            .and_then(|v| v.width.zip(v.height))
            .or_else(|| still.and_then(|s| s.width.zip(s.height)))
            .unwrap_or_default();
        Some(Gif {
            url,
            gif_src: preview.clone(),
            preview,
            src,
            width: size.0,
            height: size.1,
        })
    })
}

/// Which reactions a moderator removes.
enum Clear {
    All,
    Emoji(Emoji),
    User(Emoji, UserId),
}

/// The open "Forward To" dialog.
#[derive(Debug, Clone)]
pub struct Forward {
    pub channel: ChannelId,
    pub message: MessageId,
    pub query: String,
    /// The optional message sent after the forward.
    pub note: String,
    pub sent: Vec<ChannelId>,
}

/// The open "Create Thread" dialog.
#[derive(Debug, Clone)]
pub struct ThreadDraft {
    pub channel: ChannelId,
    pub message: MessageId,
    pub name: String,
}

/// Longest thread name Discord accepts, in characters.
const THREAD_NAME_MAX: usize = 100;
/// `flags` bit of a message already published to the followers.
const CROSSPOSTED: u64 = 1;
/// Suggested names are the start of the message.
const THREAD_NAME_SUGGESTED: usize = 40;

/// The first line of `content`, shortened.
pub fn suggested_thread_name(content: &str) -> String {
    let line = content.trim().lines().next().unwrap_or_default();
    line.chars().take(THREAD_NAME_SUGGESTED).collect()
}

pub fn thread_name_id() -> iced::widget::Id {
    iced::widget::Id::new("thread-name")
}

/// State of the message actions.
#[derive(Debug, Clone, Default)]
pub struct MsgState {
    pub forward: Option<Forward>,
    pub thread: Option<ThreadDraft>,
    /// The message being read aloud and the task doing it.
    pub speaking: Option<(MessageId, iced::task::Handle)>,
    /// Welcome messages the user already answered with a wave (this run).
    pub waved: std::collections::HashSet<MessageId>,
}

impl MsgState {
    /// Closes the open dialog; `false` when there was none.
    pub fn close_dialog(&mut self) -> bool {
        let forward = self.forward.take().is_some();
        self.thread.take().is_some() || forward
    }
}

/// Destinations listed in "Forward To".
const FORWARD_LIMIT: usize = 30;

pub fn forward_search_id() -> iced::widget::Id {
    iced::widget::Id::new("forward-search")
}

/// A destination of "Forward To".
pub struct ForwardTarget {
    pub channel: ChannelId,
    pub label: String,
    pub detail: Option<String>,
}

/// The conversations and channels matching `query` that the user can write
/// in (recent DMs for an empty query).
pub fn forward_targets(chat: &ChatState, query: &str) -> Vec<ForwardTarget> {
    const NEEDED: u64 = VIEW_CHANNEL | SEND_MESSAGES;
    switcher_hits(chat, query, usize::MAX)
        .into_iter()
        .filter_map(|h| match h.target {
            SwitchTarget::Channel(c) if chat.channel_permissions(c) & NEEDED == NEEDED => {
                Some(ForwardTarget {
                    channel: c,
                    label: h.label,
                    detail: h.detail,
                })
            }
            _ => None,
        })
        .take(FORWARD_LIMIT)
        .collect()
}

impl From<MsgUi> for Ui {
    fn from(m: MsgUi) -> Self {
        Ui::Msg(m)
    }
}

/// A message the server has, of a kind people write or a command answers
/// with (not a service line).
pub fn is_regular(m: &crate::net::model::Message) -> bool {
    !m.pending && !m.failed && matches!(m.kind, 0 | 19 | 20 | 23)
}

/// Written messages and replies can be forwarded (not polls, command
/// answers or service lines).
pub fn can_forward(m: &crate::net::model::Message) -> bool {
    is_regular(m) && matches!(m.kind, 0 | 19) && m.extra.as_ref().is_none_or(|e| e.poll.is_none())
}

impl App {
    pub(super) fn update_msg(&mut self, u: MsgUi) -> Task<Message> {
        match u {
            MsgUi::Pin(m) => self.pin(m),
            MsgUi::Wave(m) => self.wave(m),
            MsgUi::Publish(m) => self.publish(m),
            MsgUi::MarkUnread(m) => self.mark_unread(m),
            MsgUi::React(m, emoji) => {
                self.menu = None;
                match self.open_chan() {
                    Some(c) => self.react(c, m, emoji),
                    None => Task::none(),
                }
            }
            MsgUi::CopyUrl(url) => {
                self.menu = None;
                iced::clipboard::write(url)
            }
            MsgUi::OpenLink { url, masked } => {
                self.menu = None;
                self.update_ui(if masked {
                    Ui::ConfirmLink(url)
                } else {
                    Ui::OpenUrl(url)
                })
            }
            MsgUi::FavoriteGif(gif) => {
                self.menu = None;
                self.update_ui(Ui::ToggleGifFavorite(gif))
            }
            MsgUi::ShiftChanged => Task::none(),
            MsgUi::Speak(m) => self.speak(m),
            MsgUi::StopSpeaking => {
                self.menu = None;
                self.stop_speaking()
            }
            MsgUi::ClearReactions(m) => self.moderate_reactions(m, Clear::All),
            MsgUi::ClearEmoji(m, e) => self.moderate_reactions(m, Clear::Emoji(e)),
            MsgUi::RemoveReactor(m, e, u) => self.moderate_reactions(m, Clear::User(e, u)),
            MsgUi::OpenForward(m) => self.open_forward(m),
            MsgUi::ForwardQuery(q) => {
                if let Some(f) = self.msg.forward.as_mut() {
                    f.query = q;
                }
                Task::none()
            }
            MsgUi::ForwardNote(n) => {
                if let Some(f) = self.msg.forward.as_mut() {
                    f.note = n;
                }
                Task::none()
            }
            MsgUi::ForwardTo(target) => self.forward_to(target),
            MsgUi::OpenThread(m) => self.open_thread_draft(m),
            MsgUi::ThreadName(n) => {
                if let Some(t) = self.msg.thread.as_mut() {
                    t.name = n.chars().take(THREAD_NAME_MAX).collect();
                }
                Task::none()
            }
            MsgUi::CreateThread => self.create_thread(),
            MsgUi::CloseDialog => {
                self.msg.close_dialog();
                Task::none()
            }
        }
    }

    pub(super) fn on_msg_done(&mut self, d: MsgDone) -> Task<Message> {
        match d {
            MsgDone::Pinned(Ok(())) => self.toast = Some(tr("Message pinned.").into()),
            MsgDone::Pinned(Err(e)) => {
                self.toast = Some(trf(tr("Could not pin the message: {e}"), &[("e", &e)]));
            }
            MsgDone::Published(Ok(())) => self.toast = Some(tr("Message published.").into()),
            MsgDone::Published(Err(e)) => {
                self.toast = Some(trf(tr("Could not publish the message: {e}"), &[("e", &e)]));
            }
            MsgDone::Spoken(ok) => {
                self.msg.speaking = None;
                if !ok {
                    self.toast = Some(tr("Could not read the message aloud.").into());
                }
            }
            MsgDone::Forwarded(_, Ok(())) => {}
            MsgDone::Forwarded(target, Err(e)) => {
                if let Some(f) = self.msg.forward.as_mut() {
                    f.sent.retain(|c| *c != target);
                }
                self.toast = Some(trf(tr("Could not forward the message: {e}"), &[("e", &e)]));
            }
            // The new thread opens in the app; if the gateway has not
            // announced it yet, it opens when it does.
            MsgDone::ThreadCreated(_, Ok(thread)) => {
                if self.chat.channels.contains_key(&thread) {
                    return self.update_ui(Ui::SelectChannel(thread));
                }
                self.threads.pending_open = Some(thread);
            }
            MsgDone::ThreadCreated(_, Err(e)) => {
                self.toast = Some(trf(tr("Could not create the thread: {e}"), &[("e", &e)]));
            }
        }
        Task::none()
    }

    /// Whether a thread can be started from `m` in `c`.
    pub fn can_start_thread(&self, c: ChannelId, m: &crate::net::model::Message) -> bool {
        let kind = self.chat.channels.get(&c).map(|c| c.kind);
        is_regular(m)
            && matches!(m.kind, 0 | 19)
            && matches!(kind, Some(ChannelKind::Text | ChannelKind::Announcement))
            && m.extra.as_ref().is_none_or(|e| e.thread.is_none())
            && self.chat.channel_permissions(c) & CREATE_PUBLIC_THREADS != 0
    }

    /// The open channel and its message `m`, when it can be acted on.
    fn acting_on(&self, m: MessageId) -> Option<(ChannelId, &crate::net::model::Message)> {
        let c = self.open_chan()?;
        let msg = self.chat.message(c, m).filter(|m| is_regular(m))?;
        Some((c, msg))
    }

    /// Whether `msg` of announcement channel `c` can be published: the
    /// author, or a moderator, and only once.
    pub fn can_publish(&self, c: ChannelId, msg: &crate::net::model::Message) -> bool {
        let announcement = self
            .chat
            .channels
            .get(&c)
            .is_some_and(|ch| ch.kind == ChannelKind::Announcement);
        announcement
            && !msg.pending
            && !msg.failed
            && msg.flags & CROSSPOSTED == 0
            && (Some(msg.author.id) == self.chat.me_id() || self.chat.can_manage_messages(c))
    }

    fn publish(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some((c, _)) = self.acting_on(m) else {
            return Task::none();
        };
        let allowed = self
            .chat
            .message(c, m)
            .is_some_and(|msg| self.can_publish(c, msg));
        if !allowed {
            return Task::none();
        }
        if self.cfg.mock {
            return self.on_msg_done(MsgDone::Published(Ok(())));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.crosspost(c, m).await }, |r| {
            Message::Done(Done::Msg(MsgDone::Published(
                r.map_err(|e| e.user_message()),
            )))
        })
    }

    /// Replies to a member join with a wave. It only happens from the user's
    /// own click on the button, once per join. The official client sends the
    /// "Wave" welcome sticker; that sticker's id and the way to send it as a
    /// user are not settled here, so a 👋 goes instead.
    fn wave(&mut self, m: MessageId) -> Task<Message> {
        let Some(c) = self.open_chan() else {
            return Task::none();
        };
        let me = self.chat.me_id();
        let Some(author) = self
            .chat
            .message(c, m)
            .filter(|x| x.kind == 7 && !x.pending && !x.failed && Some(x.author.id) != me)
            .map(|x| x.author.clone())
        else {
            return Task::none();
        };
        if !self.msg.waved.insert(m) {
            return Task::none();
        }
        // The wave is its own reply: a reply being written stays as it was.
        let draft = super::actions::ReplyDraft {
            channel: c,
            message: m,
            author,
            mention: false,
        };
        let previous = self.reply.replace(draft);
        let sent = self.send_text(c, "👋".to_owned());
        self.reply = previous;
        sent
    }

    fn pin(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some((c, _)) = self.acting_on(m) else {
            return Task::none();
        };
        if !self.chat.can_pin(c) {
            return Task::none();
        }
        if self.cfg.mock {
            return self.on_msg_done(MsgDone::Pinned(Ok(())));
        }
        let rest = self.rest.clone();
        Task::perform(async move { rest.pin(c, m).await }, |r| {
            Message::Done(Done::Msg(MsgDone::Pinned(r.map_err(|e| e.user_message()))))
        })
    }

    fn mark_unread(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some(c) = self.open_chan() else {
            return Task::none();
        };
        let Some((last_read, mentions)) = self.chat.mark_unread(c, m) else {
            return Task::none();
        };
        let rs = ReadState {
            last_read: Some(last_read),
            mention_count: mentions,
        };
        let store = self.store.clone();
        let persist = Task::perform(
            async move { store.blocking(move |s| s.set_read_state(c, rs)).await },
            |_| Message::Done(Done::Ignored),
        );
        if self.cfg.mock {
            return persist;
        }
        let rest = self.rest.clone();
        Task::batch([
            persist,
            Task::perform(
                async move { rest.ack_manual(c, last_read, mentions).await },
                |r| match r {
                    Ok(()) => Message::Done(Done::Ignored),
                    Err(e) => Message::Done(Done::ActionFailed(trf(
                        tr("Could not mark the message as unread: {error}"),
                        &[("error", &e.user_message())],
                    ))),
                },
            ),
        ])
    }

    fn open_forward(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some((c, msg)) = self.acting_on(m) else {
            return Task::none();
        };
        if !can_forward(msg) {
            return Task::none();
        }
        self.msg.forward = Some(Forward {
            channel: c,
            message: m,
            query: String::new(),
            note: String::new(),
            sent: Vec::new(),
        });
        iced::widget::operation::focus(forward_search_id())
    }

    fn forward_to(&mut self, target: ChannelId) -> Task<Message> {
        let Some(f) = self.msg.forward.as_mut() else {
            return Task::none();
        };
        if f.sent.contains(&target) {
            return Task::none();
        }
        f.sent.push(target);
        let (source, message, note) = (f.channel, f.message, f.note.trim().to_owned());
        if self.cfg.mock {
            return Task::none();
        }
        let guild = self.chat.channels.get(&source).and_then(|c| c.guild_id);
        let nonce = || Snowflake::from_timestamp_ms(now_ms(), fastrand::u64(0..4096)).to_string();
        let (first, second) = (nonce(), nonce());
        let rest = self.rest.clone();
        Task::perform(
            async move {
                rest.forward_message(target, source, guild, message, &first)
                    .await?;
                if !note.is_empty() {
                    rest.send_message(target, &note, &second, None).await?;
                }
                Ok::<(), crate::error::Error>(())
            },
            move |r| {
                Message::Done(Done::Msg(MsgDone::Forwarded(
                    target,
                    r.map_err(|e| e.user_message()),
                )))
            },
        )
    }

    fn open_thread_draft(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some((c, msg)) = self.acting_on(m) else {
            return Task::none();
        };
        if !self.can_start_thread(c, msg) {
            return Task::none();
        }
        let name = suggested_thread_name(&msg.content);
        self.msg.thread = Some(ThreadDraft {
            channel: c,
            message: m,
            name,
        });
        iced::widget::operation::focus(thread_name_id())
    }

    fn create_thread(&mut self) -> Task<Message> {
        let Some(t) = self.msg.thread.clone() else {
            return Task::none();
        };
        let name = t.name.trim().to_owned();
        let guild = self.chat.channels.get(&t.channel).and_then(|c| c.guild_id);
        let (false, Some(guild)) = (name.is_empty(), guild) else {
            return Task::none();
        };
        self.msg.thread = None;
        if self.cfg.mock {
            return Task::none();
        }
        let rest = self.rest.clone();
        let minutes = self.thread_archive_minutes(t.channel);
        Task::perform(
            async move {
                rest.create_thread(t.channel, t.message, &name, minutes)
                    .await
            },
            move |r| {
                Message::Done(Done::Msg(MsgDone::ThreadCreated(
                    guild,
                    r.map_err(|e| e.user_message()),
                )))
            },
        )
    }

    fn moderate_reactions(&mut self, m: MessageId, what: Clear) -> Task<Message> {
        self.menu = None;
        let Some(c) = self.open_chan() else {
            return Task::none();
        };
        if !self.chat.can_moderate_reactions(c) {
            return Task::none();
        }
        // The emoji's tab disappears with its reactions.
        if !matches!(what, Clear::User(..)) {
            self.reactions.dialog = None;
        }
        if self.cfg.mock {
            // No gateway echo: apply what it would have said.
            let event = match what {
                Clear::All => ReactionEvent::RemoveAll {
                    channel_id: c,
                    message_id: m,
                },
                Clear::Emoji(emoji) => ReactionEvent::RemoveEmoji {
                    channel_id: c,
                    message_id: m,
                    emoji,
                },
                Clear::User(emoji, user_id) => ReactionEvent::Remove {
                    channel_id: c,
                    message_id: m,
                    user_id,
                    emoji,
                    burst: false,
                },
            };
            return self.update(Message::Net(crate::net::Event::Reaction(event)));
        }
        let rest = self.rest.clone();
        Task::perform(
            async move {
                match what {
                    Clear::All => rest.remove_all_reactions(c, m).await,
                    Clear::Emoji(e) => rest.remove_emoji_reactions(c, m, &e).await,
                    Clear::User(e, u) => rest.remove_user_reaction(c, m, &e, u).await,
                }
            },
            |r| match r {
                Ok(()) => Message::Done(Done::Ignored),
                Err(e) => Message::Done(Done::ActionFailed(trf(
                    tr("Could not remove the reaction: {error}"),
                    &[("error", &e.user_message())],
                ))),
            },
        )
    }

    fn stop_speaking(&mut self) -> Task<Message> {
        let Some((_, handle)) = self.msg.speaking.take() else {
            return Task::none();
        };
        handle.abort();
        Task::perform(speech::cancel(), |()| Message::Done(Done::Ignored))
    }

    fn speak(&mut self, m: MessageId) -> Task<Message> {
        self.menu = None;
        let Some((c, msg)) = self.acting_on(m) else {
            return Task::none();
        };
        let guild = msg
            .guild_id
            .or_else(|| self.chat.channels.get(&c).and_then(|c| c.guild_id));
        let blocks = self.parsed_markdown(m, &msg.content);
        let said = speech::plain(&blocks, &|i| self.chat.resolve_mention(guild, i));
        if said.is_empty() {
            return Task::none();
        }
        let name = self.chat.author_name(guild, msg);
        let said = trf(
            tr("{name} said: {text}"),
            &[("name", &name), ("text", &said)],
        );
        let stop = self.stop_speaking();
        if self.cfg.mock {
            return stop;
        }
        let rate = self.settings.local.tts_rate;
        let (task, handle) = Task::perform(speech::speak(said, rate), |r| {
            Message::Done(Done::Msg(MsgDone::Spoken(r.is_ok())))
        })
        .abortable();
        self.msg.speaking = Some((m, handle));
        // In order: the cancellation must not silence the new text.
        stop.chain(task)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::Config;
    use crate::mock;

    /// A mock app with the DM with Alice open (every permission) and the id
    /// of its newest message.
    pub fn dm() -> (App, MessageId) {
        let mut a = App::boot(Config::for_tests()).0;
        let _ = a.update(Message::Ui(Ui::SelectHome));
        let _ = a.update(Message::Ui(Ui::SelectChannel(mock::DM_ALICE)));
        let id = a.chat.messages[&mock::DM_ALICE]
            .messages
            .iter()
            .rev()
            .find(|m| is_regular(m))
            .expect("a message")
            .id;
        (a, id)
    }

    pub fn send(a: &mut App, u: MsgUi) {
        let _ = a.update(Message::Ui(u.into()));
    }

    #[test]
    fn pinning_closes_the_menu_and_says_so() {
        let (mut a, m) = dm();
        let _ = a.update(Message::Ui(Ui::ContextMenu(m)));
        let _ = crate::ui::view(&a);
        send(&mut a, MsgUi::Pin(m));
        assert!(a.menu.is_none());
        assert_eq!(a.toast.as_deref(), Some(tr("Message pinned.")));
    }

    #[test]
    fn mark_unread_holds_until_the_channel_is_read_again() {
        let (mut a, m) = dm();
        send(&mut a, MsgUi::MarkUnread(m));
        assert!(a.chat.is_unread(mock::DM_ALICE));
        assert_eq!(a.chat.held_unread, Some(mock::DM_ALICE));
        assert_eq!(a.chat.new_marker.map(|n| n.channel), Some(mock::DM_ALICE));
        // Getting the focus back does not read it behind the user's back.
        let _ = a.update(Message::Ui(Ui::WindowFocus(true)));
        assert!(a.chat.is_unread(mock::DM_ALICE));
        // "Mark as read" on the bar does.
        let _ = a.update(Message::Ui(Ui::DismissNew));
        assert!(!a.chat.is_unread(mock::DM_ALICE));
        assert_eq!(a.chat.held_unread, None);
    }

    #[test]
    fn forwarding_marks_each_destination_once_and_escape_closes() {
        let (mut a, m) = dm();
        send(&mut a, MsgUi::OpenForward(m));
        let _ = crate::ui::view(&a);
        let target = forward_targets(&a.chat, "")
            .first()
            .map(|t| t.channel)
            .expect("a recent conversation");
        send(&mut a, MsgUi::ForwardTo(target));
        send(&mut a, MsgUi::ForwardTo(target));
        assert_eq!(
            a.msg.forward.as_ref().map(|f| f.sent.clone()),
            Some(vec![target])
        );
        let _ = a.update(Message::Ui(Ui::Escape));
        assert!(a.msg.forward.is_none());
    }

    #[test]
    fn a_quick_reaction_from_the_menu_reacts_and_closes_it() {
        let (mut a, m) = dm();
        let _ = a.update(Message::Ui(Ui::ContextMenu(m)));
        let thumbs = Emoji::unicode("👍");
        send(&mut a, MsgUi::React(m, thumbs.clone()));
        assert!(a.menu.is_none());
        let msg = a.chat.message(mock::DM_ALICE, m).expect("message");
        assert!(msg.reactions.iter().any(|r| r.emoji == thumbs));
        // It is now offered as a quick reaction.
        let _ = a.update(Message::Ui(Ui::ContextMenu(m)));
        let _ = crate::ui::view(&a);
    }

    #[test]
    fn reactions_of_others_stay_without_moderation_rights() {
        // In a DM nobody moderates.
        let (mut a, m) = dm();
        let thumbs = Emoji::unicode("👍");
        send(&mut a, MsgUi::React(m, thumbs.clone()));
        send(&mut a, MsgUi::ClearReactions(m));
        let msg = a.chat.message(mock::DM_ALICE, m).expect("message");
        assert!(msg.reactions.iter().any(|r| r.emoji == thumbs));
    }

    #[test]
    fn links_of_a_message_are_listed_once_with_their_host() {
        let blocks = crate::app::markdown::parse(
            "see https://a.example/x and again https://a.example/x
> [here](https://b.example/y?z=1)",
        );
        let found = links(&blocks);
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].host(), found[0].masked), ("a.example", false));
        assert_eq!((found[1].host(), found[1].masked), ("b.example", true));
    }

    #[test]
    fn a_gif_embed_can_be_saved() {
        let mut m = mock::text_message(Snowflake(1), Snowflake(2), mock::user(2), "x");
        assert!(message_gif(&m).is_none());
        m.embeds.push(Embed {
            kind: Some("gifv".into()),
            url: Some("https://tenor.com/view/a".into()),
            video: Some(EmbedVideo {
                url: "https://media.tenor.com/a.mp4".into(),
                proxy_url: None,
                width: Some(220),
                height: Some(120),
            }),
            ..Default::default()
        });
        let g = message_gif(&m).expect("gif");
        assert_eq!(
            (g.url.as_str(), g.width, g.height),
            ("https://tenor.com/view/a", 220, 120)
        );
        assert_eq!(g.src, "https://media.tenor.com/a.mp4");
    }

    #[test]
    fn thread_names_come_from_the_first_line() {
        assert_eq!(suggested_thread_name("  hello\nworld"), "hello");
        assert_eq!(suggested_thread_name(&"é".repeat(60)).chars().count(), 40);
        assert_eq!(suggested_thread_name(""), "");
    }

    #[test]
    fn no_threads_in_direct_messages() {
        let (mut a, m) = dm();
        send(&mut a, MsgUi::OpenThread(m));
        assert!(a.msg.thread.is_none());
    }
}
