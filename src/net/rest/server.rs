//! Calls behind the pages of Server Settings beyond Overview and Roles.
//! Answers are parsed by the pure helpers below (unit-tested). Names and
//! reasons are personal data: the types here hide them from `Debug`.

use serde_json::Value;

use super::{Method, RestClient};
use crate::error::Result;
use crate::net::model::*;

impl RestClient {
    /// `GET /guilds/{g}/bans` — up to the first [`BANS_MAX`].
    pub async fn guild_bans(&self, guild: GuildId) -> Result<Vec<Ban>> {
        let v = self
            .request(
                Method::GET,
                &format!("/guilds/{guild}/bans?limit={BANS_MAX}"),
                None,
            )
            .await?;
        Ok(parse_bans(&v))
    }

    /// `DELETE /guilds/{g}/bans/{u}`.
    pub async fn unban(&self, guild: GuildId, user: UserId) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/guilds/{guild}/bans/{user}"),
            None,
        )
        .await
        .map(|_| ())
    }
}

fn id_of(v: &Value) -> Option<Snowflake> {
    v.as_str().and_then(|s| s.parse().ok()).map(Snowflake)
}

/// Display name and username of a user object.
fn names_of(u: &Value) -> (String, String) {
    let username = u["username"].as_str().unwrap_or_default().to_owned();
    let name = u["global_name"].as_str().unwrap_or(&username).to_owned();
    (name, username)
}

/// Most bans asked for at once (Discord's page limit).
pub const BANS_MAX: usize = 1000;

#[derive(Clone, PartialEq, Eq)]
pub struct Ban {
    pub user: UserId,
    pub name: String,
    pub username: String,
    pub reason: Option<String>,
}

impl std::fmt::Debug for Ban {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ban({})", self.user)
    }
}

pub fn parse_bans(v: &Value) -> Vec<Ban> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let user = id_of(&b["user"]["id"])?;
            let (name, username) = names_of(&b["user"]);
            Some(Ban {
                user,
                name,
                username,
                reason: b["reason"]
                    .as_str()
                    .filter(|r| !r.is_empty())
                    .map(str::to_owned),
            })
        })
        .take(BANS_MAX)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bans_are_parsed_and_hidden_from_logs() {
        let v = json!([
            {"user": {"id": "5", "username": "ana", "global_name": "Ana"}, "reason": "spam"},
            {"user": {"id": "6", "username": "bo"}, "reason": null},
            {"reason": "no user"},
        ]);
        let list = parse_bans(&v);
        assert_eq!(list.len(), 2);
        assert_eq!(
            (list[0].name.as_str(), list[1].name.as_str()),
            ("Ana", "bo")
        );
        assert_eq!(list[0].reason.as_deref(), Some("spam"));
        assert!(!format!("{list:?}").contains("spam"));
    }
}
