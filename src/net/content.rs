//! Rich message content only some messages carry (polls, bot components…): the domain types
//! and how they come off the wire. Everything here is written by other
//! people, so counts and lengths are bounded.

use serde::{Deserialize, Serialize};

use super::model::{EmbedMedia, Emoji, UserId};
use super::types::{WireEmbedMedia, WireEmoji, parse_rfc3339_ms};

/// Discord allows 10; a little slack, never unbounded.
const MAX_ANSWERS: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PollAnswer {
    pub id: u32,
    pub text: String,
    pub emoji: Option<Emoji>,
    pub count: u32,
    /// We voted for it.
    pub me: bool,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Poll {
    pub question: String,
    pub answers: Vec<PollAnswer>,
    pub expiry_ms: Option<u64>,
    pub multiselect: bool,
    /// The server counted the final results.
    pub finalized: bool,
    /// The payload carried counts (an update without them keeps ours).
    pub has_results: bool,
}

impl std::fmt::Debug for Poll {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Poll({} answers)", self.answers.len())
    }
}

impl Poll {
    pub fn total(&self) -> u32 {
        self.answers
            .iter()
            .fold(0u32, |n, a| n.saturating_add(a.count))
    }

    /// Share of the votes of `answer`, 0..=100.
    pub fn percent(&self, answer: &PollAnswer) -> u32 {
        match self.total() {
            0 => 0,
            t => ((u64::from(answer.count) * 100 + u64::from(t) / 2) / u64::from(t)) as u32,
        }
    }

    pub fn closed(&self, now_ms: u64) -> bool {
        self.finalized || self.expiry_ms.is_some_and(|e| e <= now_ms)
    }

    /// MESSAGE_POLL_VOTE_ADD / _REMOVE. `me` is whether `user` is us.
    pub fn vote(&mut self, answer: u32, added: bool, me: bool) {
        let Some(a) = self.answers.iter_mut().find(|a| a.id == answer) else {
            return;
        };
        // Our own vote may already be counted.
        if me && a.me == added {
            return;
        }
        a.count = if added {
            a.count.saturating_add(1)
        } else {
            a.count.saturating_sub(1)
        };
        if me {
            a.me = added;
        }
    }
}

/// Gateway poll vote events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct PollVote {
    pub user_id: UserId,
    pub channel_id: super::model::ChannelId,
    pub message_id: super::model::MessageId,
    pub answer_id: u32,
    #[serde(skip)]
    pub added: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WirePollMedia {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub emoji: Option<WireEmoji>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WirePollAnswer {
    #[serde(default)]
    pub answer_id: u32,
    #[serde(default)]
    pub poll_media: WirePollMedia,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WirePollCount {
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub me_voted: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WirePollResults {
    #[serde(default)]
    pub is_finalized: bool,
    #[serde(default)]
    pub answer_counts: Vec<WirePollCount>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WirePoll {
    #[serde(default)]
    pub question: WirePollMedia,
    #[serde(default)]
    pub answers: Vec<WirePollAnswer>,
    #[serde(default)]
    pub expiry: Option<String>,
    #[serde(default)]
    pub allow_multiselect: bool,
    #[serde(default)]
    pub results: Option<WirePollResults>,
}

impl From<WirePoll> for Poll {
    fn from(w: WirePoll) -> Self {
        let has_results = w.results.is_some();
        let results = w.results.unwrap_or_default();
        let answers = w
            .answers
            .into_iter()
            .take(MAX_ANSWERS)
            .map(|a| {
                let tally = results.answer_counts.iter().find(|c| c.id == a.answer_id);
                PollAnswer {
                    id: a.answer_id,
                    text: a.poll_media.text.unwrap_or_default(),
                    emoji: a.poll_media.emoji.map(Into::into),
                    count: tally.map_or(0, |c| c.count),
                    me: tally.is_some_and(|c| c.me_voted),
                }
            })
            .collect();
        Poll {
            question: w.question.text.unwrap_or_default(),
            answers,
            expiry_ms: w.expiry.as_deref().and_then(parse_rfc3339_ms),
            multiselect: w.allow_multiselect,
            finalized: results.is_finalized,
            has_results,
        }
    }
}

/// The slash (or context menu) command a bot message answers.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Interaction {
    pub user: super::model::User,
    /// Command name; empty when the payload did not carry it.
    pub name: String,
}

impl std::fmt::Debug for Interaction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Interaction")
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WireInteraction {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub user: Option<super::types::WireUser>,
}

/// From `interaction` (carries the name) and `interaction_metadata` (the
/// current shape, which may not).
pub fn interaction(
    old: Option<WireInteraction>,
    metadata: Option<WireInteraction>,
) -> Option<Interaction> {
    let old = old.unwrap_or_default();
    let metadata = metadata.unwrap_or_default();
    Some(Interaction {
        user: metadata.user.or(old.user)?.into(),
        name: old.name.or(metadata.name).unwrap_or_default(),
    })
}

/// The thread started from a message.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ThreadInfo {
    pub id: super::model::ChannelId,
    pub name: String,
    pub message_count: u32,
}

impl std::fmt::Debug for ThreadInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ThreadInfo({})", self.id)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct WireThread {
    pub id: super::model::ChannelId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub message_count: u32,
}

impl From<WireThread> for ThreadInfo {
    fn from(w: WireThread) -> Self {
        Self {
            id: w.id,
            name: w.name,
            message_count: w.message_count,
        }
    }
}

/// A scheduled server event, for the card of a link to it.
#[derive(Clone, PartialEq, Eq)]
pub struct ScheduledEvent {
    pub name: String,
    pub start_ms: Option<u64>,
    /// "Interested" count.
    pub users: Option<u32>,
    /// Where it happens, for events outside Discord.
    pub location: Option<String>,
    pub channel_id: Option<super::model::ChannelId>,
}

impl std::fmt::Debug for ScheduledEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScheduledEvent")
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WireEventPlace {
    #[serde(default)]
    pub location: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WireScheduledEvent {
    pub name: String,
    #[serde(default)]
    pub scheduled_start_time: Option<String>,
    #[serde(default)]
    pub user_count: Option<u32>,
    #[serde(default)]
    pub entity_metadata: Option<WireEventPlace>,
    #[serde(default)]
    pub channel_id: Option<super::model::ChannelId>,
}

impl From<WireScheduledEvent> for ScheduledEvent {
    fn from(w: WireScheduledEvent) -> Self {
        Self {
            name: w.name,
            start_ms: w.scheduled_start_time.as_deref().and_then(parse_rfc3339_ms),
            users: w.user_count,
            location: w.entity_metadata.and_then(|m| m.location),
            channel_id: w.channel_id,
        }
    }
}

/// Bounds on a component tree (Discord allows 40 components in all).
const MAX_CHILDREN: usize = 40;
const MAX_DEPTH: u8 = 4;

/// A bot's message component. Interactions are not sent: only link buttons
/// do something.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub enum Component {
    Row(Vec<Component>),
    Button {
        /// 1 primary, 2 secondary, 3 success, 4 danger, 5 link, 6 premium.
        style: u8,
        label: String,
        emoji: Option<Emoji>,
        url: Option<String>,
        disabled: bool,
    },
    Select {
        placeholder: String,
    },
    Section {
        body: Vec<Component>,
        accessory: Option<Box<Component>>,
    },
    Text(String),
    Media(Vec<EmbedMedia>),
    File {
        url: String,
        name: String,
    },
    Separator {
        divider: bool,
    },
    Container {
        accent: Option<u32>,
        spoiler: bool,
        children: Vec<Component>,
    },
}

impl std::fmt::Debug for Component {
    /// Text and links are user content.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Component")
    }
}

impl Component {
    /// Calls `visit` on this component and everything inside it.
    pub fn walk<'a>(&'a self, visit: &mut impl FnMut(&'a Component)) {
        visit(self);
        match self {
            Component::Row(c) | Component::Container { children: c, .. } => {
                c.iter().for_each(|c| c.walk(visit));
            }
            Component::Section { body, accessory } => {
                body.iter().for_each(|c| c.walk(visit));
                if let Some(a) = accessory {
                    a.walk(visit);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WireMediaItem {
    #[serde(default)]
    pub media: Option<WireEmbedMedia>,
}

/// One flat shape for every component type.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WireComponent {
    #[serde(rename = "type", default)]
    pub kind: u8,
    #[serde(default)]
    pub components: Vec<serde_json::Value>,
    #[serde(default)]
    pub style: Option<u8>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub emoji: Option<WireEmoji>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub accessory: Option<serde_json::Value>,
    #[serde(default)]
    pub media: Option<WireEmbedMedia>,
    #[serde(default)]
    pub items: Vec<WireMediaItem>,
    #[serde(default)]
    pub file: Option<WireEmbedMedia>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub divider: Option<bool>,
    #[serde(default)]
    pub accent_color: Option<u32>,
    #[serde(default)]
    pub spoiler: bool,
}

/// The component tree of a payload; unknown or malformed parts are left out.
pub fn components(raw: Vec<serde_json::Value>) -> Vec<Component> {
    tree(raw, 0)
}

fn tree(raw: Vec<serde_json::Value>, depth: u8) -> Vec<Component> {
    raw.into_iter()
        .take(MAX_CHILDREN)
        .filter_map(|v| node(v, depth))
        .collect()
}

fn node(raw: serde_json::Value, depth: u8) -> Option<Component> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let w: WireComponent = serde_json::from_value(raw).ok()?;
    let children = |c| tree(c, depth + 1);
    Some(match w.kind {
        1 => Component::Row(children(w.components)),
        2 => Component::Button {
            style: w.style.unwrap_or(2),
            label: w.label.unwrap_or_default(),
            emoji: w.emoji.map(Into::into),
            url: w
                .url
                .filter(|u| u.starts_with("https://") || u.starts_with("http://")),
            disabled: w.disabled,
        },
        3 | 5..=8 => Component::Select {
            placeholder: w.placeholder.unwrap_or_default(),
        },
        9 => Component::Section {
            body: children(w.components),
            accessory: w.accessory.and_then(|a| node(a, depth + 1)).map(Box::new),
        },
        10 => Component::Text(w.content?),
        11 => Component::Media(vec![w.media?.into()]),
        12 => Component::Media(
            w.items
                .into_iter()
                .filter_map(|i| i.media)
                .take(10)
                .map(Into::into)
                .collect(),
        ),
        13 => {
            let url = w.file?.url;
            let name = w.name.unwrap_or_else(|| {
                url.split(['?', '#'])
                    .next()
                    .and_then(|p| p.rsplit('/').next())
                    .unwrap_or_default()
                    .to_owned()
            });
            Component::File { url, name }
        }
        14 => Component::Separator {
            divider: w.divider.unwrap_or(true),
        },
        17 => Component::Container {
            accent: w.accent_color,
            spoiler: w.spoiler,
            children: children(w.components),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll(json: serde_json::Value) -> Poll {
        serde_json::from_value::<WirePoll>(json).unwrap().into()
    }

    fn sample() -> Poll {
        poll(serde_json::json!({
            "question": {"text": "Lunch?"},
            "answers": [
                {"answer_id": 1, "poll_media": {"text": "Pizza", "emoji": {"name": "🍕"}}},
                {"answer_id": 2, "poll_media": {"text": "Soup"}}
            ],
            "expiry": "2030-01-01T00:00:00+00:00",
            "results": {"is_finalized": false, "answer_counts": [{"id": 1, "count": 2, "me_voted": true}]}
        }))
    }

    #[test]
    fn components_become_a_tree_and_unknown_parts_are_left_out() {
        let tree = components(vec![
            serde_json::json!({"type": 1, "components": [
                {"type": 2, "style": 5, "label": "Docs", "url": "https://example.com"},
                {"type": 2, "style": 1, "label": "Go", "disabled": true},
                {"type": 99}
            ]}),
            serde_json::json!({"type": 17, "accent_color": 255, "components": [
                {"type": 10, "content": "**hi**"},
                {"type": 14}
            ]}),
        ]);
        assert_eq!(tree.len(), 2);
        let Component::Row(row) = &tree[0] else {
            panic!("row");
        };
        assert_eq!(row.len(), 2);
        let mut texts = 0;
        tree[1].walk(&mut |c| texts += u32::from(matches!(c, Component::Text(_))));
        assert_eq!(texts, 1);
    }

    #[test]
    fn only_web_links_stay_on_buttons_and_depth_is_bounded() {
        let tree = components(vec![serde_json::json!(
            {"type": 2, "style": 5, "label": "x", "url": "file:///etc/passwd"}
        )]);
        assert!(matches!(&tree[0], Component::Button { url: None, .. }));
        let mut nested = serde_json::json!({"type": 10, "content": "deep"});
        for _ in 0..10 {
            nested = serde_json::json!({"type": 17, "components": [nested]});
        }
        let mut count = 0;
        components(vec![nested])[0].walk(&mut |_| count += 1);
        assert_eq!(count, u32::from(MAX_DEPTH));
    }

    #[test]
    fn a_command_answer_knows_who_used_what() {
        let wire = |v| serde_json::from_value::<WireInteraction>(v).ok();
        let i = interaction(
            wire(serde_json::json!({"name": "play", "user": {"id": "1", "username": "ana"}})),
            wire(serde_json::json!({"user": {"id": "1", "username": "ana"}})),
        )
        .unwrap();
        assert_eq!((i.name.as_str(), i.user.username.as_str()), ("play", "ana"));
        assert!(interaction(None, None).is_none());
    }

    #[test]
    fn events_and_threads_come_off_the_wire() {
        let e: ScheduledEvent = serde_json::from_value::<WireScheduledEvent>(serde_json::json!({
            "name": "Game night", "scheduled_start_time": "2030-01-01T20:00:00+00:00",
            "user_count": 4, "entity_metadata": {"location": "Park"}
        }))
        .unwrap()
        .into();
        assert_eq!((e.name.as_str(), e.users), ("Game night", Some(4)));
        assert_eq!(e.location.as_deref(), Some("Park"));
        assert!(e.start_ms.is_some());
        let t: ThreadInfo = serde_json::from_value::<WireThread>(
            serde_json::json!({"id": "9", "name": "plans", "message_count": 3}),
        )
        .unwrap()
        .into();
        assert_eq!((t.name.as_str(), t.message_count), ("plans", 3));
    }

    #[test]
    fn answers_get_their_counts() {
        let p = sample();
        assert_eq!(p.question, "Lunch?");
        assert_eq!(p.total(), 2);
        assert_eq!((p.answers[0].count, p.answers[0].me), (2, true));
        assert_eq!((p.answers[1].count, p.answers[1].me), (0, false));
        assert_eq!(p.percent(&p.answers[0]), 100);
        assert!(!p.closed(0));
        assert!(p.closed(u64::MAX));
    }

    #[test]
    fn votes_move_the_counts_once() {
        let mut p = sample();
        p.vote(2, true, false);
        assert_eq!(p.answers[1].count, 1);
        assert_eq!(p.percent(&p.answers[1]), 33);
        // Our vote is already counted: the echo changes nothing.
        p.vote(1, true, true);
        assert_eq!(p.answers[0].count, 2);
        p.vote(1, false, true);
        assert_eq!((p.answers[0].count, p.answers[0].me), (1, false));
        // Unknown answers are ignored.
        p.vote(9, true, false);
        assert_eq!(p.total(), 2);
    }

    #[test]
    fn an_empty_poll_has_no_shares() {
        let p = poll(serde_json::json!({"answers": [{"answer_id": 1}]}));
        assert_eq!(p.percent(&p.answers[0]), 0);
        assert!(!p.has_results);
    }
}
