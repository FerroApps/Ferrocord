//! Calls behind the tabs of Edit Channel: permission overwrites and invites.
//! Bodies are built and answers parsed by the pure helpers at the bottom
//! (unit-tested).

use serde_json::{Value, json};

use super::{Method, RestClient};
use crate::error::Result;
use crate::net::model::*;

impl RestClient {
    /// `PUT /channels/{c}/permissions/{id}` — creates or replaces one
    /// overwrite.
    pub async fn put_overwrite(&self, channel: ChannelId, o: &PermissionOverwrite) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/channels/{channel}/permissions/{}", o.id),
            Some(overwrite_body(o)),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /channels/{c}/permissions/{id}`.
    pub async fn delete_overwrite(&self, channel: ChannelId, id: Snowflake) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/channels/{channel}/permissions/{id}"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `GET /channels/{c}/invites`.
    pub async fn channel_invites(&self, channel: ChannelId) -> Result<Vec<Invite>> {
        let v = self
            .request(Method::GET, &format!("/channels/{channel}/invites"), None)
            .await?;
        Ok(parse_invites(&v))
    }

    /// `DELETE /invites/{code}` — revokes an invite.
    pub async fn revoke_invite(&self, code: &InviteCode) -> Result<()> {
        self.request(Method::DELETE, &format!("/invites/{}", code.0), None)
            .await
            .map(|_| ())
    }

    /// `PATCH /channels/{c}` — replaces every overwrite at once ("sync with
    /// category").
    pub async fn set_overwrites(
        &self,
        channel: ChannelId,
        list: &[PermissionOverwrite],
    ) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/channels/{channel}"),
            Some(overwrites_body(list)),
        )
        .await
        .map(|_| ())
    }
}

/// An invite code. Anybody holding it can join, so `Debug` hides it.
#[derive(Clone, PartialEq, Eq)]
pub struct InviteCode(pub String);

impl std::fmt::Debug for InviteCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InviteCode(..)")
    }
}

/// One invite of a channel.
#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    pub code: InviteCode,
    pub inviter: Option<String>,
    pub uses: u32,
    /// 0 = no limit.
    pub max_uses: u32,
    /// Unix time in milliseconds; `None` = never.
    pub expires_ms: Option<u64>,
    pub temporary: bool,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("uses", &self.uses)
            .field("max_uses", &self.max_uses)
            .finish_non_exhaustive()
    }
}

/// Most invites kept from one answer.
const INVITES_MAX: usize = 500;

/// The invites of `GET /channels/{c}/invites`. Codes that are not plain
/// letters, digits and dashes are dropped: they go back into a path.
pub fn parse_invites(v: &Value) -> Vec<Invite> {
    let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            let code = i["code"].as_str().filter(|c| {
                !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })?;
            let inviter = i["inviter"]["global_name"]
                .as_str()
                .or_else(|| i["inviter"]["username"].as_str())
                .map(str::to_owned);
            let expires_ms = i["expires_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .and_then(|d| u64::try_from(d.timestamp_millis()).ok());
            Some(Invite {
                code: InviteCode(code.to_owned()),
                inviter,
                uses: number(&i["uses"]),
                max_uses: number(&i["max_uses"]),
                expires_ms,
                temporary: i["temporary"].as_bool().unwrap_or(false),
            })
        })
        .take(INVITES_MAX)
        .collect()
}

/// One overwrite as sent: `type` 0 = role, 1 = member, bits as strings.
pub fn overwrite_body(o: &PermissionOverwrite) -> Value {
    json!({
        "id": o.id.to_string(),
        "type": u8::from(o.member),
        "allow": o.allow.to_string(),
        "deny": o.deny.to_string(),
    })
}

pub fn overwrites_body(list: &[PermissionOverwrite]) -> Value {
    json!({ "permission_overwrites": list.iter().map(overwrite_body).collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invites_are_parsed_and_hidden_from_logs() {
        let v = json!([
            {"code": "abc-1", "uses": 2, "max_uses": 5, "temporary": true,
             "inviter": {"username": "ana"}, "expires_at": "2026-01-02T00:00:00+00:00"},
            {"code": "../users/@me"},
            {"code": "zz", "expires_at": null},
        ]);
        let list = parse_invites(&v);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].code.0, "abc-1");
        assert_eq!(list[0].inviter.as_deref(), Some("ana"));
        assert_eq!((list[0].uses, list[0].max_uses), (2, 5));
        assert_eq!(list[0].expires_ms, Some(1_767_312_000_000));
        assert!(list[0].temporary);
        assert_eq!(list[1].expires_ms, None);
        assert!(!format!("{list:?}").contains("abc-1"));
        assert!(!format!("{:?}", list[0].code).contains("abc"));
        assert!(parse_invites(&json!({})).is_empty());
    }

    #[test]
    fn overwrite_bodies() {
        let o = PermissionOverwrite {
            id: Snowflake(5),
            member: true,
            allow: 1 << 10,
            deny: 1 << 40,
        };
        let one = json!({"id": "5", "type": 1, "allow": "1024", "deny": "1099511627776"});
        assert_eq!(overwrite_body(&o), one);
        assert_eq!(
            overwrites_body(&[o]),
            json!({ "permission_overwrites": [one] })
        );
        assert_eq!(overwrites_body(&[]), json!({ "permission_overwrites": [] }));
    }
}
