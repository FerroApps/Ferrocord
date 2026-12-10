//! Calls behind the pages of Server Settings beyond Overview and Roles.
//! Answers are parsed by the pure helpers below (unit-tested). Names and
//! reasons are personal data: the types here hide them from `Debug`.

use serde_json::{Value, json};

use super::channel_settings::{Invite, Webhook, parse_invites, parse_webhook};
use super::guild::iso_utc;
use super::{Method, RestClient};
use crate::error::{Error, Result};
use crate::net::model::*;

impl RestClient {
    /// `GET /guilds/{g}` — the settings the gateway does not keep here.
    pub async fn guild_info(&self, guild: GuildId) -> Result<GuildInfo> {
        let v = self
            .request(Method::GET, &format!("/guilds/{guild}"), None)
            .await?;
        Ok(parse_guild_info(&v))
    }

    /// `POST /guilds/{g}/emojis` with a `data:` URI.
    pub async fn create_emoji(
        &self,
        guild: GuildId,
        name: &str,
        image: &str,
    ) -> Result<CustomEmoji> {
        let v = self
            .request(
                Method::POST,
                &format!("/guilds/{guild}/emojis"),
                Some(json!({ "name": name, "image": image, "roles": [] })),
            )
            .await?;
        serde_json::from_value(v)
            .map_err(|_| Error::Protocol("emoji answer without an emoji".into()))
    }

    /// `PATCH /guilds/{g}/emojis/{e}`.
    pub async fn rename_emoji(&self, guild: GuildId, id: Snowflake, name: &str) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/guilds/{guild}/emojis/{id}"),
            Some(json!({ "name": name })),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /guilds/{g}/emojis/{e}`.
    pub async fn delete_emoji(&self, guild: GuildId, id: Snowflake) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/guilds/{guild}/emojis/{id}"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `POST /guilds/{g}/stickers` (multipart). `kind` is `png` or `gif`.
    pub async fn create_sticker(
        &self,
        guild: GuildId,
        name: &str,
        tags: &str,
        kind: &str,
        file: &[u8],
    ) -> Result<Sticker> {
        let boundary = super::multipart_boundary();
        let body = sticker_form(&boundary, name, tags, kind, file);
        let path = format!("/guilds/{guild}/stickers");
        let v = self
            .send_with(Method::POST, &path, |req| {
                req.header(
                    reqwest::header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(body.clone())
            })
            .await?;
        serde_json::from_value::<crate::net::types::WireSticker>(v)
            .map(Into::into)
            .map_err(|_| Error::Protocol("sticker answer without a sticker".into()))
    }

    /// `PATCH /guilds/{g}/stickers/{s}`.
    pub async fn rename_sticker(&self, guild: GuildId, id: Snowflake, name: &str) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/guilds/{guild}/stickers/{id}"),
            Some(json!({ "name": name })),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /guilds/{g}/stickers/{s}`.
    pub async fn delete_sticker(&self, guild: GuildId, id: Snowflake) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/guilds/{guild}/stickers/{id}"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `GET /guilds/{g}/invites` — every invite of the server.
    pub async fn guild_invites(&self, guild: GuildId) -> Result<Vec<ServerInvite>> {
        let v = self
            .request(Method::GET, &format!("/guilds/{guild}/invites"), None)
            .await?;
        Ok(parse_server_invites(&v))
    }

    /// `POST /guilds/{g}/members-search` — the newest members, the call
    /// behind the official Members page.
    pub async fn search_members(&self, guild: GuildId) -> Result<Vec<MemberEntry>> {
        let v = self
            .request(
                Method::POST,
                &format!("/guilds/{guild}/members-search"),
                Some(json!({ "limit": MEMBERS_MAX, "sort": 1 })),
            )
            .await?;
        // The search index may still be building.
        if v["members"].as_array().is_none() {
            return Err(Error::Protocol("member list not ready".into()));
        }
        Ok(parse_members(&v))
    }

    /// `GET /guilds/{g}/prune` — how many a prune would remove (members
    /// without roles, offline for `days`).
    pub async fn prune_count(&self, guild: GuildId, days: u32) -> Result<u32> {
        let v = self
            .request(
                Method::GET,
                &format!("/guilds/{guild}/prune?days={days}"),
                None,
            )
            .await?;
        v["pruned"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| Error::Protocol("prune answer without a count".into()))
    }

    /// `POST /guilds/{g}/prune`.
    pub async fn prune(&self, guild: GuildId, days: u32) -> Result<()> {
        self.request(
            Method::POST,
            &format!("/guilds/{guild}/prune"),
            Some(json!({ "days": days, "compute_prune_count": false })),
        )
        .await
        .map(|_| ())
    }

    /// `GET /guilds/{g}/audit-logs`, a page older than `before`.
    pub async fn audit_log(
        &self,
        guild: GuildId,
        action: Option<u32>,
        before: Option<Snowflake>,
    ) -> Result<AuditPage> {
        let v = self
            .request(Method::GET, &audit_path(guild, action, before), None)
            .await?;
        Ok(parse_audit(&v))
    }

    /// `GET /guilds/{g}/auto-moderation/rules`.
    pub async fn automod_rules(&self, guild: GuildId) -> Result<Vec<AutoModRule>> {
        let v = self
            .request(
                Method::GET,
                &format!("/guilds/{guild}/auto-moderation/rules"),
                None,
            )
            .await?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(parse_automod_rule)
            .take(50)
            .collect())
    }

    /// `POST /guilds/{g}/auto-moderation/rules`: block messages that have
    /// one of `words`.
    pub async fn create_keyword_rule(
        &self,
        guild: GuildId,
        name: &str,
        words: &[String],
    ) -> Result<AutoModRule> {
        let v = self
            .request(
                Method::POST,
                &format!("/guilds/{guild}/auto-moderation/rules"),
                Some(keyword_rule_body(name, words)),
            )
            .await?;
        parse_automod_rule(&v).ok_or_else(|| Error::Protocol("rule answer without a rule".into()))
    }

    /// `PATCH /guilds/{g}/auto-moderation/rules/{r}` — on or off.
    pub async fn enable_automod_rule(
        &self,
        guild: GuildId,
        rule: Snowflake,
        on: bool,
    ) -> Result<()> {
        self.request(
            Method::PATCH,
            &format!("/guilds/{guild}/auto-moderation/rules/{rule}"),
            Some(json!({ "enabled": on })),
        )
        .await
        .map(|_| ())
    }

    /// `DELETE /guilds/{g}/auto-moderation/rules/{r}`.
    pub async fn delete_automod_rule(&self, guild: GuildId, rule: Snowflake) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/guilds/{guild}/auto-moderation/rules/{rule}"),
            None,
        )
        .await
        .map(|_| ())
    }

    /// `PUT /guilds/{g}/incident-actions` — pauses invites and direct
    /// messages between members until the given times (`None` resumes).
    pub async fn set_incident_actions(
        &self,
        guild: GuildId,
        invites_until_ms: Option<u64>,
        dms_until_ms: Option<u64>,
    ) -> Result<()> {
        self.request(
            Method::PUT,
            &format!("/guilds/{guild}/incident-actions"),
            Some(json!({
                "invites_disabled_until": invites_until_ms.map(iso_utc),
                "dms_disabled_until": dms_until_ms.map(iso_utc),
            })),
        )
        .await
        .map(|_| ())
    }

    /// `GET /guilds/{g}/webhooks` — the webhooks of every channel.
    pub async fn guild_webhooks(&self, guild: GuildId) -> Result<Vec<ServerHook>> {
        let v = self
            .request(Method::GET, &format!("/guilds/{guild}/webhooks"), None)
            .await?;
        Ok(parse_server_hooks(&v))
    }

    /// `GET /guilds/{g}/integrations` — apps and connected services.
    pub async fn guild_integrations(&self, guild: GuildId) -> Result<Vec<Integration>> {
        let v = self
            .request(Method::GET, &format!("/guilds/{guild}/integrations"), None)
            .await?;
        Ok(parse_integrations(&v))
    }

    /// `DELETE /guilds/{g}/integrations/{i}`.
    pub async fn delete_integration(&self, guild: GuildId, id: Snowflake) -> Result<()> {
        self.request(
            Method::DELETE,
            &format!("/guilds/{guild}/integrations/{id}"),
            None,
        )
        .await
        .map(|_| ())
    }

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

/// The multipart body of a new sticker.
fn sticker_form(boundary: &str, name: &str, tags: &str, kind: &str, file: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for (field, value) in [("name", name), ("description", ""), ("tags", tags)] {
        // A line break would let a value start another part.
        let value = value.replace(['\r', '\n'], " ");
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sticker.{kind}\"\r\nContent-Type: image/{kind}\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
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

/// The server settings read when Server Settings opens.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct GuildInfo {
    pub description: String,
    pub afk_channel: Option<ChannelId>,
    /// Seconds.
    pub afk_timeout: u32,
    pub system_channel: Option<ChannelId>,
    /// 0 = every message, 1 = only @mentions.
    pub notifications: u8,
    pub banner: bool,
    pub splash: bool,
    /// 0 (none) to 4 (verified phone).
    pub verification: u8,
    /// 0 = off, 1 = members without roles, 2 = everyone.
    pub content_filter: u8,
    /// Until when invites / direct messages are paused (Unix ms).
    pub invites_paused_ms: Option<u64>,
    pub dms_paused_ms: Option<u64>,
}

impl std::fmt::Debug for GuildInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GuildInfo")
            .field("afk_channel", &self.afk_channel)
            .field("system_channel", &self.system_channel)
            .finish_non_exhaustive()
    }
}

fn small(v: &Value) -> u32 {
    v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

fn level(v: &Value) -> u8 {
    v.as_u64().and_then(|n| u8::try_from(n).ok()).unwrap_or(0)
}

pub fn parse_guild_info(v: &Value) -> GuildInfo {
    GuildInfo {
        description: v["description"].as_str().unwrap_or_default().to_owned(),
        afk_channel: id_of(&v["afk_channel_id"]),
        afk_timeout: small(&v["afk_timeout"]),
        system_channel: id_of(&v["system_channel_id"]),
        notifications: level(&v["default_message_notifications"]),
        banner: v["banner"].is_string(),
        splash: v["splash"].is_string(),
        verification: level(&v["verification_level"]),
        content_filter: level(&v["explicit_content_filter"]),
        invites_paused_ms: millis(&v["incidents_data"]["invites_disabled_until"]),
        dms_paused_ms: millis(&v["incidents_data"]["dms_disabled_until"]),
    }
}

/// An invite with the name of the channel it leads to.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerInvite {
    pub invite: Invite,
    pub channel: String,
}

impl std::fmt::Debug for ServerInvite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.invite, f)
    }
}

pub fn parse_server_invites(v: &Value) -> Vec<ServerInvite> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            let invite = parse_invites(&Value::Array(vec![i.clone()])).pop()?;
            let channel = i["channel"]["name"].as_str().unwrap_or_default().to_owned();
            Some(ServerInvite { invite, channel })
        })
        .take(500)
        .collect()
}

/// Most members asked for.
pub const MEMBERS_MAX: usize = 250;

#[derive(Clone, PartialEq, Eq)]
pub struct MemberEntry {
    pub user: UserId,
    pub name: String,
    pub username: String,
    pub roles: Vec<RoleId>,
    pub joined_ms: Option<u64>,
}

impl std::fmt::Debug for MemberEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MemberEntry({})", self.user)
    }
}

/// An RFC 3339 time as Unix milliseconds.
fn millis(v: &Value) -> Option<u64> {
    v.as_str()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .and_then(|d| u64::try_from(d.timestamp_millis()).ok())
}

/// The members of a `members-search` answer.
pub fn parse_members(v: &Value) -> Vec<MemberEntry> {
    v["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let m = &entry["member"];
            let user = id_of(&m["user"]["id"])?;
            let (name, username) = names_of(&m["user"]);
            Some(MemberEntry {
                user,
                name: m["nick"].as_str().map_or(name, str::to_owned),
                username,
                roles: m["roles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(id_of)
                    .collect(),
                joined_ms: millis(&m["joined_at"]),
            })
        })
        .take(MEMBERS_MAX)
        .collect()
}

/// Audit log entries per page.
pub const AUDIT_PAGE: usize = 50;

#[derive(Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub id: Snowflake,
    pub action: u32,
    /// Who did it.
    pub by: String,
    /// The affected user, when the answer names them.
    pub target: Option<String>,
    pub target_id: Option<Snowflake>,
    pub reason: Option<String>,
}

impl std::fmt::Debug for AuditEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AuditEntry({}, {})", self.id, self.action)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditPage {
    pub entries: Vec<AuditEntry>,
    /// The page came back full: there may be older entries.
    pub full: bool,
}

pub fn audit_path(guild: GuildId, action: Option<u32>, before: Option<Snowflake>) -> String {
    let mut path = format!("/guilds/{guild}/audit-logs?limit={AUDIT_PAGE}");
    if let Some(a) = action {
        path.push_str(&format!("&action_type={a}"));
    }
    if let Some(b) = before {
        path.push_str(&format!("&before={b}"));
    }
    path
}

pub fn parse_audit(v: &Value) -> AuditPage {
    let users: std::collections::HashMap<Snowflake, String> = v["users"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| Some((id_of(&u["id"])?, names_of(u).0)))
        .collect();
    let raw = v["audit_log_entries"].as_array();
    let full = raw.is_some_and(|l| l.len() >= AUDIT_PAGE);
    let entries = raw
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let target_id = id_of(&e["target_id"]);
            Some(AuditEntry {
                id: id_of(&e["id"])?,
                action: small(&e["action_type"]),
                by: id_of(&e["user_id"])
                    .and_then(|u| users.get(&u).cloned())
                    .unwrap_or_default(),
                target: target_id.and_then(|t| users.get(&t).cloned()),
                target_id,
                reason: e["reason"].as_str().map(str::to_owned),
            })
        })
        .take(AUDIT_PAGE)
        .collect();
    AuditPage { entries, full }
}

/// One AutoMod rule.
#[derive(Clone, PartialEq, Eq)]
pub struct AutoModRule {
    pub id: Snowflake,
    pub name: String,
    pub enabled: bool,
    /// Discord's trigger type (1 = words, 3 = spam, 4 = preset lists,
    /// 5 = mention spam).
    pub trigger: u32,
    pub words: Vec<String>,
}

impl std::fmt::Debug for AutoModRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AutoModRule({}, {})", self.id, self.trigger)
    }
}

pub fn parse_automod_rule(v: &Value) -> Option<AutoModRule> {
    Some(AutoModRule {
        id: id_of(&v["id"])?,
        name: v["name"].as_str().unwrap_or_default().to_owned(),
        enabled: v["enabled"].as_bool().unwrap_or(false),
        trigger: small(&v["trigger_type"]),
        words: v["trigger_metadata"]["keyword_filter"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str().map(str::to_owned))
            .collect(),
    })
}

/// A rule on sent messages that blocks them.
pub fn keyword_rule_body(name: &str, words: &[String]) -> Value {
    json!({
        "name": name,
        "event_type": 1,
        "trigger_type": 1,
        "trigger_metadata": { "keyword_filter": words },
        "actions": [{ "type": 1 }],
        "enabled": true,
    })
}

/// A webhook and the channel it posts in.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerHook {
    pub hook: Webhook,
    pub channel: Option<ChannelId>,
}

pub fn parse_server_hooks(v: &Value) -> Vec<ServerHook> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|h| {
            Some(ServerHook {
                hook: parse_webhook(h)?,
                channel: id_of(&h["channel_id"]),
            })
        })
        .take(500)
        .collect()
}

/// An app, bot or service added to the server.
#[derive(Clone, PartialEq, Eq)]
pub struct Integration {
    pub id: Snowflake,
    pub name: String,
    /// Discord's `type`: `discord` for apps, else the service.
    pub kind: String,
}

impl std::fmt::Debug for Integration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Integration({})", self.id)
    }
}

pub fn parse_integrations(v: &Value) -> Vec<Integration> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|i| {
            Some(Integration {
                id: id_of(&i["id"])?,
                name: i["name"].as_str().unwrap_or_default().to_owned(),
                kind: i["type"].as_str().unwrap_or_default().to_owned(),
            })
        })
        .take(200)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticker_form_keeps_values_in_their_parts() {
        let body = sticker_form("B", "cat\r\n--B", "smile", "png", b"PNG");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"name\"\r\n\r\ncat  --B\r\n"));
        assert!(text.contains("filename=\"sticker.png\""));
        assert!(text.ends_with("PNG\r\n--B--\r\n"));
    }

    #[test]
    fn members_are_parsed() {
        let list = parse_members(&json!({"members": [
            {"member": {"user": {"id": "5", "username": "ana"}, "nick": "A",
                        "roles": ["7"], "joined_at": "2026-01-02T00:00:00+00:00"}},
            {"member": {}},
        ]}));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "A");
        assert_eq!(list[0].roles, vec![Snowflake(7)]);
        assert_eq!(list[0].joined_ms, Some(1_767_312_000_000));
    }

    #[test]
    fn audit_log_pages() {
        assert_eq!(
            audit_path(Snowflake(1), Some(22), Some(Snowflake(9))),
            "/guilds/1/audit-logs?limit=50&action_type=22&before=9"
        );
        let page = parse_audit(&json!({
            "users": [{"id": "2", "username": "ana"}, {"id": "3", "username": "bo"}],
            "audit_log_entries": [
                {"id": "10", "action_type": 22, "user_id": "2", "target_id": "3", "reason": "x"},
            ],
        }));
        assert!(!page.full);
        assert_eq!(page.entries[0].by, "ana");
        assert_eq!(page.entries[0].target.as_deref(), Some("bo"));
    }

    #[test]
    fn guild_info_is_parsed() {
        let i = parse_guild_info(&json!({
            "description": null, "afk_channel_id": "9", "afk_timeout": 900,
            "system_channel_id": null, "default_message_notifications": 1, "banner": "abc",
        }));
        assert_eq!(i.afk_channel, Some(Snowflake(9)));
        assert_eq!((i.afk_timeout, i.notifications), (900, 1));
        assert!(i.description.is_empty() && i.system_channel.is_none());
        assert!(i.banner && !i.splash);
    }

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
