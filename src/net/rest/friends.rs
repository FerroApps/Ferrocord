//! Friends and Message Requests: relationship changes, opening a DM and
//! accepting or rejecting message requests. The gateway echoes every change
//! (`RELATIONSHIP_*`, `CHANNEL_CREATE/UPDATE/DELETE`), which is what the UI
//! follows; these calls only say whether Discord took them.

use serde_json::json;

use super::{Method, RestClient};
use crate::error::{Error, Result};
use crate::net::model::*;
use crate::net::types::WireChannel;

impl RestClient {
    /// `POST /users/@me/relationships` — sends a friend request by
    /// username (the "Add Friend" tab). A captcha demand comes back as
    /// [`Error::CaptchaRequired`]; Ferrocord never solves it.
    pub async fn send_friend_request(&self, username: &str) -> Result<()> {
        self.request(
            Method::POST,
            "/users/@me/relationships",
            Some(json!({ "username": username, "discriminator": null })),
        )
        .await
        .map(|_| ())
    }

    /// `PUT /users/@me/relationships/{id}` with `{}` — accepts an incoming
    /// request, or sends one to a user we know by id (implicit tab).
    pub async fn add_friend(&self, user: UserId) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/users/@me/relationships/{user}"),
            Some(json!({})),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /users/@me/relationships/{id}` — removes a friend, ignores an
    /// incoming request or cancels an outgoing one.
    pub async fn remove_relationship(&self, user: UserId) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/users/@me/relationships/{user}"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `POST /users/@me/channels` — opens (or returns the existing) DM with
    /// `user`.
    pub async fn open_dm(&self, user: UserId) -> Result<(Channel, Vec<User>)> {
        let v = self
            .request(
                Method::POST,
                "/users/@me/channels",
                Some(json!({ "recipients": [user] })),
            )
            .await?;
        let c: WireChannel = serde_json::from_value(v)?;
        if c.kind != 1 && c.kind != 3 {
            return Err(Error::Protocol("not a DM channel".into()));
        }
        Ok(c.into_domain(None))
    }

    /// `PUT /channels/{id}/recipients/@me` with `consent_status: 2` —
    /// accepts a message request (it becomes a normal DM).
    pub async fn accept_message_request(&self, channel: ChannelId) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/channels/{channel}/recipients/@me"),
            Some(json!({ "consent_status": 2 })),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /channels/{id}/recipients/@me` — rejects (closes) a message
    /// request.
    pub async fn reject_message_request(&self, channel: ChannelId) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/channels/{channel}/recipients/@me"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `POST /users/@me/channels` with several recipients — creates a group
    /// DM. Only called from the "Create Group DM" dialog's own button.
    pub async fn create_group_dm(&self, users: &[UserId]) -> Result<(Channel, Vec<User>)> {
        let v = self
            .request(
                Method::POST,
                "/users/@me/channels",
                Some(json!({ "recipients": users })),
            )
            .await?;
        let c: WireChannel = serde_json::from_value(v)?;
        if c.kind != 3 {
            return Err(Error::Protocol("not a group DM channel".into()));
        }
        Ok(c.into_domain(None))
    }

    /// `PUT /channels/{id}/recipients/{user}` — adds a person to a group DM.
    pub async fn add_group_recipient(&self, channel: ChannelId, user: UserId) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/channels/{channel}/recipients/{user}"),
            Some(json!({})),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /channels/{id}/recipients/{user}` — removes a person from a
    /// group DM (the owner only; Discord checks).
    pub async fn remove_group_recipient(&self, channel: ChannelId, user: UserId) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/channels/{channel}/recipients/{user}"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `PATCH /channels/{id}` — renames a group DM (`None`: back to the
    /// member names).
    pub async fn rename_group(&self, channel: ChannelId, name: Option<&str>) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/channels/{channel}"),
            Some(json!({ "name": name })),
        )
        .await
        .map(|_| ())
    }

    /// `PATCH /channels/{id}` — sets the icon of a group DM from a `data:`
    /// URI.
    pub async fn set_group_icon(&self, channel: ChannelId, data_uri: &str) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/channels/{channel}"),
            Some(json!({ "icon": data_uri })),
        )
        .await
        .map(|_| ())
    }
}
