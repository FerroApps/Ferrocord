//! Rich message content only some messages carry (polls…): the domain types
//! and how they come off the wire. Everything here is written by other
//! people, so counts and lengths are bounded.

use serde::{Deserialize, Serialize};

use super::model::{Emoji, UserId};
use super::types::{WireEmoji, parse_rfc3339_ms};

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
