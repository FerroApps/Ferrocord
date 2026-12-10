//! Calls behind the user menu: blocking, private notes, friend nicknames
//! and server nicknames. Every call is sent only from an explicit user
//! action (a menu item and, for the risky ones, a confirmation dialog).

use serde_json::json;

use super::{Method, RestClient};
use crate::error::Result;
use crate::net::model::*;

/// Relationship type of a block in `PUT /users/@me/relationships/{id}`.
const BLOCK_TYPE: u8 = 2;

impl RestClient {
    /// `PUT /users/@me/relationships/{id}` with `type: 2` — blocks `user`.
    /// Unblocking is [`RestClient::remove_relationship`].
    pub async fn block_user(&self, user: UserId) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/users/@me/relationships/{user}"),
            Some(json!({ "type": BLOCK_TYPE })),
        )
        .await
        .map(|_| ())
    }

    /// `GET /users/@me/notes/{id}` — the private note about `user` (Discord
    /// answers 404 when there is none).
    pub async fn user_note(&self, user: UserId) -> Result<String> {
        let v = self
            .request(Method::GET, &format!("/users/@me/notes/{user}"), None)
            .await?;
        Ok(v.get("note")
            .and_then(|n| n.as_str())
            .unwrap_or_default()
            .to_owned())
    }

    /// `PUT /users/@me/notes/{id}` — sets (or, empty, clears) the note.
    pub async fn set_user_note(&self, user: UserId, note: &str) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/users/@me/notes/{user}"),
            Some(json!({ "note": note })),
        )
        .await
        .map(|_| ())
    }

    /// `PATCH /users/@me/relationships/{id}` — the nickname only the user
    /// sees for a friend (`None` clears it).
    pub async fn set_friend_nickname(&self, user: UserId, nick: Option<&str>) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/users/@me/relationships/{user}"),
            Some(json!({ "nickname": nick })),
        )
        .await
        .map(|_| ())
    }

    /// `PATCH /guilds/{g}/members/{id}` with a voice change: `mute`, `deaf`
    /// or `channel_id: null` (disconnect).
    pub async fn set_member_voice(
        &self,
        guild: GuildId,
        user: UserId,
        body: serde_json::Value,
    ) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/guilds/{guild}/members/{user}"),
            Some(body),
        )
        .await
        .map(|_| ())
    }

    /// `PATCH /guilds/{g}/members/{@me|id}` — the server nickname of
    /// `user` (`None` clears it). `me` picks the `@me` route.
    pub async fn set_member_nick(
        &self,
        guild: GuildId,
        user: UserId,
        me: bool,
        nick: Option<&str>,
    ) -> Result<()> {
        let who = if me {
            "@me".to_owned()
        } else {
            user.to_string()
        };
        self.request(
            Method::PATCH,
            &format!("/guilds/{guild}/members/{who}"),
            Some(json!({ "nick": nick })),
        )
        .await
        .map(|_| ())
    }
}
