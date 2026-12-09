//! What has access to the account: authorized applications
//! (`GET /oauth2/tokens`) and login sessions (`GET /auth/sessions`).

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Method, RestClient};
use crate::error::Result;
use crate::net::model::Snowflake;
use crate::net::types::parse_rfc3339_ms;

/// An application the account authorized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedApp {
    /// The authorization (not the application): what revoking deletes.
    pub id: Snowflake,
    pub name: String,
    pub description: String,
    pub scopes: Vec<String>,
}

/// A device logged in to the account. `Debug` hides where it is.
#[derive(Clone, PartialEq, Eq)]
pub struct DeviceSession {
    pub id_hash: String,
    pub os: String,
    pub platform: String,
    pub location: String,
    pub last_used_ms: Option<u64>,
}

impl std::fmt::Debug for DeviceSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DeviceSession")
    }
}

#[derive(Deserialize)]
struct WireToken {
    id: Snowflake,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    application: WireApplication,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WireApplication {
    name: String,
    description: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WireSessions {
    user_sessions: Vec<WireSession>,
}

#[derive(Deserialize)]
struct WireSession {
    id_hash: String,
    #[serde(default)]
    approx_last_used_time: Option<String>,
    #[serde(default)]
    client_info: WireClient,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WireClient {
    os: Option<String>,
    platform: Option<String>,
    location: Option<String>,
}

pub fn parse_apps(v: Value) -> Result<Vec<AuthorizedApp>> {
    let list: Vec<WireToken> = serde_json::from_value(v)?;
    Ok(list
        .into_iter()
        .map(|t| AuthorizedApp {
            id: t.id,
            name: t.application.name,
            description: t.application.description.unwrap_or_default(),
            scopes: t.scopes,
        })
        .collect())
}

/// Sessions, the most recently used first.
pub fn parse_sessions(v: Value) -> Result<Vec<DeviceSession>> {
    let wire: WireSessions = serde_json::from_value(v)?;
    let mut out: Vec<DeviceSession> = wire
        .user_sessions
        .into_iter()
        .map(|s| DeviceSession {
            id_hash: s.id_hash,
            os: s.client_info.os.unwrap_or_default(),
            platform: s.client_info.platform.unwrap_or_default(),
            location: s.client_info.location.unwrap_or_default(),
            last_used_ms: s
                .approx_last_used_time
                .as_deref()
                .and_then(parse_rfc3339_ms),
        })
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.last_used_ms));
    Ok(out)
}

impl RestClient {
    pub async fn authorized_apps(&self) -> Result<Vec<AuthorizedApp>> {
        parse_apps(self.request(Method::GET, "/oauth2/tokens", None).await?)
    }

    pub async fn revoke_app(&self, authorization: Snowflake) -> Result<()> {
        let path = format!("/oauth2/tokens/{authorization}");
        self.request(Method::DELETE, &path, None).await?;
        Ok(())
    }

    pub async fn device_sessions(&self) -> Result<Vec<DeviceSession>> {
        parse_sessions(self.request(Method::GET, "/auth/sessions", None).await?)
    }

    /// Logs devices out. Discord may ask for a password or a security code
    /// first; Ferrocord never sends either, so that request just fails.
    pub async fn log_out_sessions(&self, id_hashes: &[String]) -> Result<()> {
        let body = json!({ "session_id_hashes": id_hashes });
        self.request(Method::POST, "/auth/sessions/logout", Some(body))
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_and_sessions_parse() {
        let apps = parse_apps(json!([
            {"id": "7", "scopes": ["identify"], "application": {"name": "Bot"}}
        ]))
        .unwrap();
        assert_eq!(apps[0].id, Snowflake(7));
        assert_eq!(apps[0].name, "Bot");
        let sessions = parse_sessions(json!({"user_sessions": [
            {"id_hash": "old", "approx_last_used_time": "2024-01-01T00:00:00+00:00"},
            {"id_hash": "new", "approx_last_used_time": "2025-01-01T00:00:00+00:00",
             "client_info": {"os": "Linux", "platform": null}}
        ]}))
        .unwrap();
        assert_eq!(sessions[0].id_hash, "new");
        assert_eq!(sessions[0].os, "Linux");
        assert_eq!(sessions[1].platform, "");
    }
}
