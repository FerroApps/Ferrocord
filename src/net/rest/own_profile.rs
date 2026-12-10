//! Changing your own pictures, profile colours and per-server profile.

use serde_json::{Value, json};

use super::{Method, RestClient};
use crate::error::Result;
use crate::net::model::{GuildId, UserId};

/// A picture of your own account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileImage {
    Avatar,
    /// Needs Nitro.
    Banner,
}

impl ProfileImage {
    fn field(self) -> &'static str {
        match self {
            Self::Avatar => "avatar",
            Self::Banner => "banner",
        }
    }

    /// `PATCH /users/@me` body: `None` removes the picture.
    pub fn body(self, data_uri: Option<&str>) -> Value {
        let mut m = serde_json::Map::new();
        m.insert(self.field().into(), json!(data_uri));
        Value::Object(m)
    }
}

/// Your profile in one server. `Debug` hides the text.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ServerProfile {
    pub nick: String,
    pub pronouns: String,
    pub bio: String,
}

impl std::fmt::Debug for ServerProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ServerProfile")
    }
}

impl ServerProfile {
    /// Reads `guild_member` and `guild_member_profile` of a profile
    /// response (the server's own values, not layered over the global ones).
    pub fn parse(v: &Value) -> Self {
        let s = |v: &Value| v.as_str().unwrap_or("").to_owned();
        Self {
            nick: s(&v["guild_member"]["nick"]),
            pronouns: s(&v["guild_member_profile"]["pronouns"]),
            bio: s(&v["guild_member_profile"]["bio"]),
        }
    }

    /// `PATCH /guilds/{id}/members/@me` body: what changed of the nickname
    /// and the bio.
    pub fn member_body(&self, old: &Self) -> Option<Value> {
        let mut m = serde_json::Map::new();
        if self.nick != old.nick {
            m.insert("nick".into(), json!(self.nick.trim()));
        }
        if self.bio != old.bio {
            m.insert("bio".into(), json!(self.bio.trim_end()));
        }
        (!m.is_empty()).then_some(Value::Object(m))
    }

    /// `PATCH /guilds/{id}/profile/@me` body.
    pub fn profile_body(&self, old: &Self) -> Option<Value> {
        (self.pronouns != old.pronouns).then(|| json!({ "pronouns": self.pronouns.trim() }))
    }
}

impl RestClient {
    /// Sets or removes your avatar or banner; returns the new image hash.
    /// The response also holds the account token, which is dropped here.
    pub async fn set_profile_image(
        &self,
        which: ProfileImage,
        data_uri: Option<&str>,
    ) -> Result<Option<String>> {
        let v = self
            .request(Method::PATCH, "/users/@me", Some(which.body(data_uri)))
            .await?;
        Ok(v[which.field()].as_str().map(str::to_owned))
    }

    /// The banner colour; `None` goes back to the default.
    pub async fn set_accent_color(&self, color: Option<u32>) -> Result<()> {
        let body = json!({ "accent_color": color });
        self.request(Method::PATCH, "/users/@me/profile", Some(body))
            .await?;
        Ok(())
    }

    /// The two profile theme colours (needs Nitro); `None` removes them.
    pub async fn set_theme_colors(&self, colors: Option<(u32, u32)>) -> Result<()> {
        let body = json!({ "theme_colors": colors.map(|(a, b)| [a, b]) });
        self.request(Method::PATCH, "/users/@me/profile", Some(body))
            .await?;
        Ok(())
    }

    pub async fn server_profile(&self, me: UserId, guild: GuildId) -> Result<ServerProfile> {
        let path = format!("/users/{me}/profile?guild_id={guild}");
        let v = self.request(Method::GET, &path, None).await?;
        Ok(ServerProfile::parse(&v))
    }

    pub async fn save_server_profile(
        &self,
        guild: GuildId,
        new: &ServerProfile,
        old: &ServerProfile,
    ) -> Result<()> {
        if let Some(body) = new.member_body(old) {
            let path = format!("/guilds/{guild}/members/@me");
            self.request(Method::PATCH, &path, Some(body)).await?;
        }
        if let Some(body) = new.profile_body(old) {
            let path = format!("/guilds/{guild}/profile/@me");
            self.request(Method::PATCH, &path, Some(body)).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bodies_hold_only_what_changed() {
        assert_eq!(ProfileImage::Avatar.body(None), json!({ "avatar": null }));
        let old = ServerProfile::parse(&json!({
            "guild_member": { "nick": null },
            "guild_member_profile": { "pronouns": "they", "bio": "hi" }
        }));
        assert_eq!(old.nick, "");
        let mut new = old.clone();
        new.nick = " Ferris ".into();
        assert_eq!(new.member_body(&old), Some(json!({ "nick": "Ferris" })));
        assert_eq!(new.profile_body(&old), None);
        assert_eq!(old.member_body(&old), None);
    }
}
