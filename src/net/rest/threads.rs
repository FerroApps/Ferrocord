//! Thread calls: join, leave, archive, lock, rename and the archived list.
//! Bodies and answers come from the pure helpers at the bottom (unit-tested).

use serde_json::{Value, json};

use super::{Method, RestClient};
use crate::error::Result;
use crate::net::model::*;
use crate::net::types::WireChannel;

/// Threads asked for in one page of the archived list.
pub const ARCHIVED_PAGE: u32 = 25;

impl RestClient {
    /// `PUT /channels/{t}/thread-members/@me` — joins a thread.
    pub async fn join_thread(&self, thread: ChannelId) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/channels/{thread}/thread-members/@me"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /channels/{t}/thread-members/@me` — leaves a thread.
    pub async fn leave_thread(&self, thread: ChannelId) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/channels/{thread}/thread-members/@me"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `PATCH /channels/{t}` with the touched thread fields only.
    pub async fn patch_thread(&self, thread: ChannelId, patch: ThreadPatch) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/channels/{thread}"),
            Some(patch.body()),
        )
        .await
        .map(|_| ())
    }

    /// `GET /channels/{c}/threads/archived/public` — archived public
    /// threads of a channel, newest first.
    pub async fn archived_threads(&self, channel: ChannelId) -> Result<Vec<Channel>> {
        let v = self
            .request(
                Method::GET,
                &format!("/channels/{channel}/threads/archived/public?limit={ARCHIVED_PAGE}"),
                None,
            )
            .await?;
        Ok(parse_archived(&v))
    }

    /// `POST /channels/{c}/threads` — a private thread (type 12).
    pub async fn create_private_thread(&self, channel: ChannelId, name: &str) -> Result<ChannelId> {
        let v = self
            .request(
                Method::POST,
                &format!("/channels/{channel}/threads"),
                Some(json!({ "name": name, "type": 12, "auto_archive_duration": 4320, "invitable": true })),
            )
            .await?;
        Ok(v.get("id")
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok())
            .map_or(channel, Snowflake))
    }
}

/// One edit of a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadPatch {
    Archived(bool),
    Locked(bool),
    Name(String),
}

impl ThreadPatch {
    pub fn body(&self) -> Value {
        match self {
            Self::Archived(a) => json!({ "archived": a }),
            Self::Locked(l) => json!({ "locked": l }),
            Self::Name(n) => json!({ "name": n }),
        }
    }
}

/// The `threads` array of an archived-threads answer, as channels. Their
/// guild comes in each payload.
pub fn parse_archived(v: &Value) -> Vec<Channel> {
    let Some(list) = v.get("threads").and_then(Value::as_array) else {
        return Vec::new();
    };
    let joined: Vec<Snowflake> = v
        .get("members")
        .and_then(Value::as_array)
        .map(|m| {
            m.iter()
                .filter_map(|m| m.get("id").and_then(Value::as_str)?.parse().ok())
                .map(Snowflake)
                .collect()
        })
        .unwrap_or_default();
    list.iter()
        .take(100)
        .filter_map(|t| serde_json::from_value::<WireChannel>(t.clone()).ok())
        .map(|w| {
            let mut c = w.into_domain(None).0;
            if let Some(i) = c.thread.as_mut() {
                i.joined |= joined.contains(&c.id);
            }
            c
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_bodies_touch_one_field() {
        assert_eq!(
            ThreadPatch::Archived(true).body(),
            json!({ "archived": true })
        );
        assert_eq!(
            ThreadPatch::Locked(false).body(),
            json!({ "locked": false })
        );
        assert_eq!(ThreadPatch::Name("x".into()).body(), json!({ "name": "x" }));
    }

    #[test]
    fn archived_answer_becomes_threads() {
        let v = json!({
            "threads": [{
                "id": "10", "type": 11, "guild_id": "1", "parent_id": "5",
                "name": "old", "owner_id": "7",
                "thread_metadata": { "archived": true, "locked": true, "auto_archive_duration": 60 }
            }],
            "members": [{ "id": "10" }],
            "has_more": false
        });
        let t = parse_archived(&v);
        assert_eq!(t.len(), 1);
        let i = t[0].thread.expect("thread info");
        assert!(i.archived && i.locked && i.joined && !i.private);
        assert_eq!(i.auto_archive_minutes, 60);
        assert_eq!(t[0].parent_id, Some(Snowflake(5)));
    }

    #[test]
    fn empty_answer_is_no_threads() {
        assert!(parse_archived(&json!({})).is_empty());
    }
}
