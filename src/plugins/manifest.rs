//! `plugin.toml`: identity, permissions, subscriptions, settings schema,
//! commands and context-menu actions. Everything a plugin can do is
//! declared here, so the host can show it before running any plugin code.

use crate::i18n::tr;
use std::collections::BTreeMap;

use ferrocord_plugin_sdk::abi::{ABI_VERSION, EVENT_NAMES, SettingValue};
use serde::{Deserialize, Serialize};

/// Largest `plugin.toml` we parse.
pub const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_SETTINGS: usize = 32;
const MAX_COMMANDS: usize = 16;
const MAX_ACTIONS: usize = 4;
const MAX_HOSTS: usize = 16;
/// Hosts the user may add to a plugin with `user_network_hosts`.
pub const MAX_USER_HOSTS: usize = 8;
const MAX_CHOICES: usize = 16;
/// Upper bound of a string setting.
const MAX_STRING_SETTING: usize = 4000;

/// A capability a plugin asks for. Calls that need one fail with
/// `err::DENIED` unless the user granted it when enabling the plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    ReadMessages,
    ReadPresence,
    TransformOutgoing,
    SendMessages,
    Reactions,
    Clipboard,
    Composer,
    Storage,
    Network,
    Decorations,
}

impl Permission {
    /// What the permission prompt says.
    pub fn describe(self) -> &'static str {
        match self {
            Self::ReadMessages => tr("Read messages in the channels you open"),
            Self::ReadPresence => tr("See when people come online or go idle"),
            Self::TransformOutgoing => tr("Change the text of messages before you send them"),
            Self::SendMessages => {
                tr("Send messages as you, only when you run its command or menu item")
            }
            Self::Reactions => tr("Add reactions as you, only when you pick its menu item"),
            Self::Clipboard => tr("Copy text to the clipboard when you pick its menu item"),
            Self::Composer => tr("Insert text into your message box when you ask it to"),
            Self::Storage => tr("Keep a small private store on this computer"),
            Self::Network => tr("Connect to the internet hosts listed below"),
            Self::Decorations => tr("Add badges and notes under messages"),
        }
    }

    /// Permissions that act on the account or leave the machine.
    pub fn sensitive(self) -> bool {
        matches!(
            self,
            Self::SendMessages | Self::Reactions | Self::Network | Self::ReadMessages
        )
    }
}

/// Type and constraints of one setting.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingKind {
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Str {
        max_len: usize,
    },
    Choice {
        choices: Vec<String>,
    },
    /// A string kept in the system keyring (API keys), masked in the UI,
    /// never written to `state.json` or logged.
    Secret {
        max_len: usize,
    },
}

impl SettingKind {
    pub fn is_secret(&self) -> bool {
        matches!(self, Self::Secret { .. })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingSpec {
    pub key: String,
    pub label: String,
    pub description: String,
    pub kind: SettingKind,
    pub default: SettingValue,
}

impl SettingSpec {
    /// `v` if it fits this setting, else why not.
    pub fn check(&self, v: &SettingValue) -> Result<(), String> {
        match (&self.kind, v) {
            (SettingKind::Bool, SettingValue::Bool(_)) => Ok(()),
            (SettingKind::Int { min, max }, SettingValue::Int(i)) if (*min..=*max).contains(i) => {
                Ok(())
            }
            (SettingKind::Int { min, max }, SettingValue::Int(_)) => {
                Err(format!("must be between {min} and {max}"))
            }
            (
                SettingKind::Str { max_len } | SettingKind::Secret { max_len },
                SettingValue::Str(s),
            ) if s.chars().count() <= *max_len => Ok(()),
            (
                SettingKind::Str { max_len } | SettingKind::Secret { max_len },
                SettingValue::Str(_),
            ) => Err(format!("at most {max_len} characters")),
            (SettingKind::Choice { choices }, SettingValue::Str(s)) if choices.contains(s) => {
                Ok(())
            }
            _ => Err("wrong type".into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandSpec {
    pub name: String,
    pub description: String,
}

/// A condition on the message for a context-menu action to be shown
/// (`when = [...]` in `[[actions]]`; all must hold).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Sent by the logged-in user.
    Mine,
    /// Sent by someone else.
    Others,
    /// The text holds an `http(s)://` link.
    HasLinks,
    HasAttachments,
    HasEmbeds,
    /// The text is not empty.
    HasContent,
    /// In a server channel.
    InGuild,
    /// In a DM or group DM.
    InDm,
}

impl When {
    pub const NAMES: [(&'static str, When); 8] = [
        ("mine", When::Mine),
        ("others", When::Others),
        ("has_links", When::HasLinks),
        ("has_attachments", When::HasAttachments),
        ("has_embeds", When::HasEmbeds),
        ("has_content", When::HasContent),
        ("in_guild", When::InGuild),
        ("in_dm", When::InDm),
    ];

    fn parse(s: &str) -> Option<Self> {
        Self::NAMES.iter().find(|(n, _)| *n == s).map(|(_, w)| *w)
    }
}

/// What [`When`] conditions are checked against.
#[derive(Debug, Clone, Copy, Default)]
pub struct MessageFacts {
    pub mine: bool,
    pub has_links: bool,
    pub has_attachments: bool,
    pub has_embeds: bool,
    pub has_content: bool,
    pub in_guild: bool,
}

impl MessageFacts {
    pub fn holds(&self, w: When) -> bool {
        match w {
            When::Mine => self.mine,
            When::Others => !self.mine,
            When::HasLinks => self.has_links,
            When::HasAttachments => self.has_attachments,
            When::HasEmbeds => self.has_embeds,
            When::HasContent => self.has_content,
            When::InGuild => self.in_guild,
            When::InDm => !self.in_guild,
        }
    }
}

/// Whether `text` holds an `http://` or `https://` link.
pub fn has_link(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("https://") || lower.contains("http://")
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionSpec {
    pub id: String,
    pub label: String,
    /// Shown only on messages where every condition holds (empty: always).
    pub when: Vec<When>,
}

impl ActionSpec {
    pub fn applies(&self, facts: &MessageFacts) -> bool {
        self.when.iter().all(|w| facts.holds(*w))
    }
}

/// A validated manifest.
#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub api_version: u32,
    /// Sorted, without duplicates.
    pub permissions: Vec<Permission>,
    /// Exact lowercase host names `http_fetch` may reach.
    pub network_hosts: Vec<String>,
    /// The user may add more hosts on the Plugins page (`network` only).
    pub user_network_hosts: bool,
    pub events: Vec<String>,
    pub settings: Vec<SettingSpec>,
    pub commands: Vec<CommandSpec>,
    pub actions: Vec<ActionSpec>,
    /// Unknown top-level keys that were ignored (a newer manifest format,
    /// or a typo); shown on the Plugins page as a hint.
    pub ignored_keys: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    api_version: u32,
    #[serde(default)]
    permissions: Vec<Permission>,
    #[serde(default)]
    network_hosts: Vec<String>,
    #[serde(default)]
    user_network_hosts: bool,
    #[serde(default)]
    events: Vec<String>,
    #[serde(default)]
    settings: Vec<RawSetting>,
    #[serde(default)]
    commands: Vec<RawCommand>,
    #[serde(default)]
    actions: Vec<RawAction>,
}

/// The top-level keys of [`Raw`]. Others are ignored with a warning, so a
/// manifest written for a newer Ferrocord still loads here; inside
/// `[[settings]]`, `[[commands]]` and `[[actions]]` unknown keys stay
/// errors.
const TOP_LEVEL_KEYS: [&str; 14] = [
    "id",
    "name",
    "version",
    "author",
    "description",
    "api_version",
    "permissions",
    "network_hosts",
    "user_network_hosts",
    "events",
    "settings",
    "commands",
    "actions",
    // Reserved for packaging tools; never read by the host.
    "package",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSetting {
    key: String,
    #[serde(rename = "type")]
    kind: String,
    label: String,
    #[serde(default)]
    description: String,
    /// Required, except for secrets (always empty by default).
    default: Option<toml::Value>,
    min: Option<i64>,
    max: Option<i64>,
    max_len: Option<usize>,
    #[serde(default)]
    choices: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCommand {
    name: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAction {
    id: String,
    label: String,
    #[serde(default)]
    when: Vec<String>,
}

/// `[a-z0-9]` then `[a-z0-9._-]`, 1..=max bytes.
pub fn valid_ident(s: &str, max: usize, extra: &[char]) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extra.contains(&c))
}

fn short(field: &str, s: &str, max: usize) -> Result<String, String> {
    let s = s.trim();
    if s.chars().count() > max {
        return Err(format!("`{field}` is longer than {max} characters"));
    }
    if s.chars().any(char::is_control) {
        return Err(format!("`{field}` contains control characters"));
    }
    Ok(s.to_owned())
}

/// A bare DNS name: no scheme, port, path, wildcard or IP literal.
pub fn valid_host(h: &str) -> bool {
    h.len() <= 253
        && h.contains('.')
        && !h.starts_with('.')
        && !h.ends_with('.')
        && h.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        && !h
            .rsplit('.')
            .next()
            .is_some_and(|tld| tld.chars().all(|c| c.is_ascii_digit()))
}

/// Name suffixes that never reach the public internet (RFC 6761 / 6762 and
/// common private zones): refused for hosts the user adds.
const PRIVATE_SUFFIXES: [&str; 9] = [
    "localhost",
    "local",
    "internal",
    "intranet",
    "lan",
    "home",
    "corp",
    "arpa",
    "onion",
];

/// Discord's own hosts: plugins never talk to Discord (they get no token
/// anyway), so the user cannot add them either.
const DISCORD_HOSTS: [&str; 6] = [
    "discord.com",
    "discordapp.com",
    "discord.gg",
    "discordapp.net",
    "discord.media",
    "discord.gift",
];

/// A host the user may add to a plugin: what [`valid_host`] accepts for
/// manifests, minus private / special-use names and Discord's hosts.
pub fn valid_user_host(h: &str) -> bool {
    let tld = h.rsplit('.').next().unwrap_or_default();
    let under = |d: &str| h == d || h.ends_with(&format!(".{d}"));
    valid_host(h)
        && !PRIVATE_SUFFIXES.contains(&tld)
        && !h.ends_with(".home.arpa")
        && !DISCORD_HOSTS.iter().any(|d| under(d))
}

/// Normalises what the user typed into a host (`https://Api.Example.com/`
/// → `api.example.com`); `None` if it is not an acceptable host.
pub fn parse_user_host(input: &str) -> Option<String> {
    let s = input.trim();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);
    let s = s.split('/').next().unwrap_or_default().to_ascii_lowercase();
    valid_user_host(&s).then_some(s)
}

/// A plugin id: 1-64 characters of `a-z 0-9 . _ -`, starting with a
/// letter or digit.
pub fn valid_id(id: &str) -> bool {
    valid_ident(id, 64, &['.', '_', '-'])
}

/// `https://host/...` with a real host, at most 300 bytes, no spaces,
/// credentials or control characters. Used for links the user may open.
pub fn valid_https_url(s: &str) -> bool {
    if s.len() > 300 || s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    url::Url::parse(s).is_ok_and(|u| {
        u.scheme() == "https"
            && u.host_str().is_some_and(|h| !h.is_empty())
            && u.username().is_empty()
            && u.password().is_none()
    })
}

/// A dotted version (`1`, `0.22`, `1.2.3`): up to four numeric parts.
pub fn valid_version_number(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() <= 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Compares two versions part by part: numeric parts as numbers
/// (`1.10 > 1.9`), anything else as text; a missing part counts as 0, and
/// a `-suffix` (pre-release) sorts before the plain version.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let split = |v: &str| {
        let v = v.trim().trim_start_matches('v');
        match v.split_once('-') {
            Some((core, pre)) => (core.to_owned(), Some(pre.to_owned())),
            None => (v.to_owned(), None),
        }
    };
    let ((ca, pa), (cb, pb)) = (split(a), split(b));
    let (xa, xb): (Vec<&str>, Vec<&str>) = (ca.split('.').collect(), cb.split('.').collect());
    for i in 0..xa.len().max(xb.len()) {
        let (l, r) = (
            xa.get(i).copied().unwrap_or("0"),
            xb.get(i).copied().unwrap_or("0"),
        );
        let o = match (l.parse::<u64>(), r.parse::<u64>()) {
            (Ok(l), Ok(r)) => l.cmp(&r),
            _ => l.cmp(r),
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    match (pa, pb) {
        (None, None) => Ordering::Equal,
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (Some(l), Some(r)) => l.cmp(&r),
    }
}

/// This build's version.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether this build is at least `min` (`""`: no minimum).
pub fn app_satisfies(min: &str) -> bool {
    min.is_empty() || version_cmp(APP_VERSION, min) != std::cmp::Ordering::Less
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err("plugin.toml is too large".into());
        }
        let mut table: toml::Table =
            toml::from_str(text).map_err(|e| format!("plugin.toml: {}", e.message()))?;
        let ignored_keys: Vec<String> = table
            .keys()
            .filter(|k| !TOP_LEVEL_KEYS.contains(&k.as_str()))
            .take(16)
            .map(|k| k.chars().take(40).collect())
            .collect();
        table.retain(|k, _| TOP_LEVEL_KEYS.contains(&k));
        table.remove("package");
        if !ignored_keys.is_empty() {
            tracing::warn!(keys = ?ignored_keys, "plugin.toml: unknown top-level keys ignored");
        }
        let raw: Raw = toml::Value::Table(table)
            .try_into()
            .map_err(|e: toml::de::Error| format!("plugin.toml: {}", e.message()))?;
        if !valid_id(&raw.id) {
            return Err("`id` must be 1-64 characters of a-z, 0-9, '.', '_' or '-'".into());
        }
        if raw.api_version != ABI_VERSION {
            return Err(format!(
                "built for plugin API {}, this Ferrocord supports {ABI_VERSION}",
                raw.api_version
            ));
        }
        let name = short("name", &raw.name, 64)?;
        if name.is_empty() {
            return Err("`name` is empty".into());
        }
        let mut permissions = raw.permissions;
        permissions.sort();
        permissions.dedup();
        let has = |p| permissions.contains(&p);

        if raw.network_hosts.len() > MAX_HOSTS {
            return Err(format!("at most {MAX_HOSTS} `network_hosts`"));
        }
        let mut hosts = Vec::new();
        for h in &raw.network_hosts {
            if !valid_host(h) {
                return Err(format!(
                    "network host {h:?} must be a lowercase domain name (no scheme, port, IP or wildcard)"
                ));
            }
            if !hosts.contains(h) {
                hosts.push(h.clone());
            }
        }
        if raw.user_network_hosts && !has(Permission::Network) {
            return Err("`user_network_hosts` needs the `network` permission".into());
        }
        if has(Permission::Network) != (!hosts.is_empty() || raw.user_network_hosts) {
            return Err("the `network` permission and `network_hosts` go together".into());
        }

        let mut events = Vec::new();
        for e in &raw.events {
            if !EVENT_NAMES.contains(&e.as_str()) {
                return Err(format!("unknown event {e:?}"));
            }
            let needs = match e.as_str() {
                "presence" => Some(Permission::ReadPresence),
                "channel_switch" => None,
                _ => Some(Permission::ReadMessages),
            };
            if let Some(p) = needs
                && !has(p)
            {
                return Err(format!("event {e:?} needs the {p:?} permission"));
            }
            if !events.contains(e) {
                events.push(e.clone());
            }
        }

        if raw.settings.len() > MAX_SETTINGS {
            return Err(format!("at most {MAX_SETTINGS} settings"));
        }
        let mut settings: Vec<SettingSpec> = Vec::new();
        for s in raw.settings {
            if !valid_ident(&s.key, 32, &['_']) || settings.iter().any(|o| o.key == s.key) {
                return Err(format!("bad or duplicate setting key {:?}", s.key));
            }
            let kind = match s.kind.as_str() {
                "bool" => SettingKind::Bool,
                "int" => {
                    let (min, max) = (s.min.unwrap_or(i64::MIN), s.max.unwrap_or(i64::MAX));
                    if min > max {
                        return Err(format!("setting {:?}: min > max", s.key));
                    }
                    SettingKind::Int { min, max }
                }
                "string" => SettingKind::Str {
                    max_len: s.max_len.unwrap_or(200).min(MAX_STRING_SETTING),
                },
                "secret" => SettingKind::Secret {
                    max_len: s.max_len.unwrap_or(200).min(MAX_STRING_SETTING),
                },
                "choice" => {
                    if s.choices.is_empty() || s.choices.len() > MAX_CHOICES {
                        return Err(format!("setting {:?}: 1-{MAX_CHOICES} choices", s.key));
                    }
                    for c in &s.choices {
                        short("choice", c, 40)?;
                    }
                    SettingKind::Choice { choices: s.choices }
                }
                other => return Err(format!("setting {:?}: unknown type {other:?}", s.key)),
            };
            let default = match s.default {
                _ if kind.is_secret() => {
                    // A secret has no default value in the manifest.
                    if s.default.is_some_and(|d| d.as_str() != Some("")) {
                        return Err(format!("setting {:?}: a secret has no default", s.key));
                    }
                    SettingValue::Str(String::new())
                }
                Some(toml::Value::Boolean(b)) => SettingValue::Bool(b),
                Some(toml::Value::Integer(i)) => SettingValue::Int(i),
                Some(toml::Value::String(st)) => SettingValue::Str(st),
                None => return Err(format!("setting {:?}: missing default", s.key)),
                _ => return Err(format!("setting {:?}: unsupported default", s.key)),
            };
            let spec = SettingSpec {
                label: short("label", &s.label, 64)?,
                description: short("description", &s.description, 200)?,
                key: s.key,
                kind,
                default,
            };
            spec.check(&spec.default)
                .map_err(|e| format!("setting {:?}: default {e}", spec.key))?;
            settings.push(spec);
        }

        if raw.commands.len() > MAX_COMMANDS {
            return Err(format!("at most {MAX_COMMANDS} commands"));
        }
        let mut commands: Vec<CommandSpec> = Vec::new();
        for c in raw.commands {
            if !valid_ident(&c.name, 32, &['_', '-']) || commands.iter().any(|o| o.name == c.name) {
                return Err(format!("bad or duplicate command {:?}", c.name));
            }
            commands.push(CommandSpec {
                description: short("description", &c.description, 100)?,
                name: c.name,
            });
        }
        if raw.actions.len() > MAX_ACTIONS {
            return Err(format!("at most {MAX_ACTIONS} actions"));
        }
        let mut actions: Vec<ActionSpec> = Vec::new();
        for a in raw.actions {
            if !valid_ident(&a.id, 32, &['_', '-']) || actions.iter().any(|o| o.id == a.id) {
                return Err(format!("bad or duplicate action {:?}", a.id));
            }
            let label = short("label", &a.label, 40)?;
            if label.is_empty() {
                return Err("an action has an empty label".into());
            }
            let mut when = Vec::new();
            for w in &a.when {
                let c = When::parse(w).ok_or_else(|| {
                    format!("action {:?}: unknown condition {w:?} in `when`", a.id)
                })?;
                if !when.contains(&c) {
                    when.push(c);
                }
            }
            actions.push(ActionSpec {
                id: a.id,
                label,
                when,
            });
        }

        Ok(Self {
            id: raw.id,
            name,
            version: short("version", &raw.version, 32)?,
            author: short("author", &raw.author, 64)?,
            description: short("description", &raw.description, 500)?,
            api_version: raw.api_version,
            permissions,
            network_hosts: hosts,
            user_network_hosts: raw.user_network_hosts,
            events,
            settings,
            commands,
            actions,
            ignored_keys,
        })
    }

    pub fn has(&self, p: Permission) -> bool {
        self.permissions.contains(&p)
    }

    pub fn setting(&self, key: &str) -> Option<&SettingSpec> {
        self.settings.iter().find(|s| s.key == key)
    }

    /// Keys of the `secret` settings.
    pub fn secret_keys(&self) -> impl Iterator<Item = &str> {
        self.settings
            .iter()
            .filter(|s| s.kind.is_secret())
            .map(|s| s.key.as_str())
    }

    /// Stored values, with defaults for missing or no-longer-valid ones.
    /// Secrets always come out empty here: their values live in the
    /// keyring, never in `state.json` (see `auth::secrets`).
    pub fn effective_settings(
        &self,
        stored: &BTreeMap<String, SettingValue>,
    ) -> BTreeMap<String, SettingValue> {
        self.settings
            .iter()
            .map(|s| {
                let v = stored
                    .get(&s.key)
                    .filter(|v| !s.kind.is_secret() && s.check(v).is_ok())
                    .cloned()
                    .unwrap_or_else(|| s.default.clone());
                (s.key.clone(), v)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
id = "demo"
name = "Demo"
version = "1.0.0"
api_version = 1
permissions = ["network", "read_messages", "network"]
network_hosts = ["api.example.com"]
events = ["message_create", "channel_switch"]

[[settings]]
key = "n"
type = "int"
label = "N"
default = 3
min = 1
max = 5

[[settings]]
key = "mode"
type = "choice"
label = "Mode"
choices = ["a", "b"]
default = "b"

[[commands]]
name = "hello"

[[actions]]
id = "x"
label = "Do X"
"#;

    #[test]
    fn parses_a_full_manifest() {
        let m = Manifest::parse(GOOD).unwrap();
        assert_eq!(m.id, "demo");
        assert_eq!(
            m.permissions,
            [Permission::ReadMessages, Permission::Network]
        );
        assert_eq!(m.network_hosts, ["api.example.com"]);
        assert_eq!(m.settings.len(), 2);
        assert!(
            m.setting("n")
                .unwrap()
                .check(&SettingValue::Int(6))
                .is_err()
        );
        let mut stored = BTreeMap::new();
        stored.insert("n".into(), SettingValue::Int(99));
        let eff = m.effective_settings(&stored);
        assert_eq!(eff["n"], SettingValue::Int(3));
        assert_eq!(eff["mode"], SettingValue::Str("b".into()));
    }

    #[test]
    fn rejects_bad_manifests() {
        let bad = [
            GOOD.replace("id = \"demo\"", "id = \"Demo!\""),
            GOOD.replace("api_version = 1", "api_version = 2"),
            GOOD.replace("\"api.example.com\"", "\"*.example.com\""),
            GOOD.replace("\"api.example.com\"", "\"https://api.example.com\""),
            GOOD.replace("\"api.example.com\"", "\"127.0.0.1\""),
            GOOD.replace("network_hosts = [\"api.example.com\"]", ""),
            GOOD.replace("\"read_messages\", ", ""),
            GOOD.replace("\"message_create\"", "\"gateway_raw\""),
            GOOD.replace("default = 3", "default = 9"),
            GOOD.replace("\"network\", \"read", "\"read_token\", \"read"),
            GOOD.replace("label = \"N\"", "label = \"N\"\ntoken = true"),
        ];
        for b in bad {
            assert!(Manifest::parse(&b).is_err(), "accepted:\n{b}");
        }
        // An unknown top-level key grants nothing: it is ignored (newer
        // manifest formats still load), and reported.
        let m = Manifest::parse(&GOOD.replace("permissions = [", "token = true\npermissions = ["))
            .unwrap();
        assert_eq!(m.ignored_keys, ["token"]);
    }

    #[test]
    fn hosts() {
        assert!(valid_host("api.example.com"));
        assert!(!valid_host("localhost"));
        assert!(!valid_host("API.example.com"));
        assert!(!valid_host("example.com:443"));
        assert!(!valid_host("10.0.0.1"));
        assert!(!valid_host("-a.com"));
    }

    #[test]
    fn example_manifests_are_valid() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins");
        for p in ["text-replacer", "word-highlighter", "quote-message"] {
            let t = std::fs::read_to_string(root.join(p).join("plugin.toml")).unwrap();
            let m = Manifest::parse(&t).unwrap();
            assert_eq!(m.id, p);
        }
    }

    #[test]
    fn unknown_top_level_keys_are_ignored_not_fatal() {
        let base = "id = \"s\"\nname = \"S\"\nversion = \"1\"\napi_version = 1\n";
        let m = Manifest::parse(base).unwrap();
        assert!(m.ignored_keys.is_empty());
        // A manifest from a newer Ferrocord (or a typo at the top level).
        let m = Manifest::parse(&format!(
            "{base}homepage = \"https://github.com/a/b\"\nfuture = {{ x = 1 }}\n"
        ))
        .unwrap();
        assert_eq!(m.ignored_keys, ["future", "homepage"]);
        // Unknown keys inside tables stay errors.
        let bad = format!("{base}[[commands]]\nname = \"x\"\nsecret = true\n");
        assert!(Manifest::parse(&bad).is_err());
        let bad = format!("{base}[[actions]]\nid = \"x\"\nlabel = \"X\"\nrun = \"y\"\n");
        assert!(Manifest::parse(&bad).is_err());
        // Unknown permissions are refused (never silently dropped).
        assert!(Manifest::parse(&format!("{base}permissions = [\"teleport\"]\n")).is_err());
        // ABI mismatch is refused with a clear message.
        let e = Manifest::parse(&base.replace("api_version = 1", "api_version = 2")).unwrap_err();
        assert!(e.contains("plugin API 2"), "{e}");
    }

    #[test]
    fn secret_settings() {
        let base = "id = \"s\"\nname = \"S\"\nversion = \"1\"\napi_version = 1\n";
        let m = Manifest::parse(&format!(
            "{base}[[settings]]\nkey = \"api_key\"\ntype = \"secret\"\nlabel = \"API key\"\nmax_len = 64\n"
        ))
        .unwrap();
        let s = m.setting("api_key").unwrap();
        assert_eq!(s.kind, SettingKind::Secret { max_len: 64 });
        assert_eq!(m.secret_keys().collect::<Vec<_>>(), ["api_key"]);
        assert!(s.check(&SettingValue::Str("k".repeat(64))).is_ok());
        assert!(s.check(&SettingValue::Str("k".repeat(65))).is_err());
        // A value that somehow reached state.json is never used.
        let mut stored = BTreeMap::new();
        stored.insert("api_key".into(), SettingValue::Str("leak".into()));
        assert_eq!(
            m.effective_settings(&stored)["api_key"],
            SettingValue::Str(String::new())
        );
        // Secrets cannot ship a default value; other settings need one.
        assert!(
            Manifest::parse(&format!(
                "{base}[[settings]]\nkey = \"k\"\ntype = \"secret\"\nlabel = \"K\"\ndefault = \"x\"\n"
            ))
            .is_err()
        );
        assert!(
            Manifest::parse(&format!(
                "{base}[[settings]]\nkey = \"k\"\ntype = \"string\"\nlabel = \"K\"\n"
            ))
            .is_err()
        );
    }

    #[test]
    fn user_network_hosts() {
        let base = "id = \"s\"\nname = \"S\"\nversion = \"1\"\napi_version = 1\n";
        let m = Manifest::parse(&format!(
            "{base}permissions = [\"network\"]\nuser_network_hosts = true\n"
        ))
        .unwrap();
        assert!(m.user_network_hosts && m.network_hosts.is_empty());
        assert!(m.ignored_keys.is_empty());
        // Needs the permission.
        assert!(Manifest::parse(&format!("{base}user_network_hosts = true\n")).is_err());
        for good in ["api.example.com", "translate.example.org", "a-b.co"] {
            assert!(valid_user_host(good), "{good}");
        }
        for bad in [
            "localhost",
            "printer.local",
            "nas.lan",
            "router.home.arpa",
            "1.0.0.10.in-addr.arpa",
            "db.internal",
            "abc.onion",
            "10.0.0.1",
            "127.0.0.1",
            "discord.com",
            "cdn.discordapp.com",
            "*.example.com",
            "example.com:8443",
            "Example.com",
        ] {
            assert!(!valid_user_host(bad), "{bad}");
        }
        assert_eq!(
            parse_user_host(" https://Api.Example.com/translate "),
            Some("api.example.com".into())
        );
        assert_eq!(parse_user_host("http://192.168.1.2/"), None);
        assert_eq!(parse_user_host("user@example.com"), None);
    }

    #[test]
    fn action_conditions() {
        let base = "id = \"s\"\nname = \"S\"\nversion = \"1\"\napi_version = 1\n";
        let m = Manifest::parse(&format!(
            "{base}[[actions]]\nid = \"a\"\nlabel = \"A\"\nwhen = [\"others\", \"has_links\"]\n\
             [[actions]]\nid = \"b\"\nlabel = \"B\"\n"
        ))
        .unwrap();
        let (a, b) = (&m.actions[0], &m.actions[1]);
        assert_eq!(a.when, [When::Others, When::HasLinks]);
        let mut f = MessageFacts {
            has_links: has_link("see HTTPS://x.y"),
            ..Default::default()
        };
        assert!(a.applies(&f) && b.applies(&f));
        f.mine = true;
        assert!(!a.applies(&f) && b.applies(&f));
        assert!(!has_link("no link here"));
        // Unknown conditions are refused, not ignored.
        assert!(
            Manifest::parse(&format!(
                "{base}[[actions]]\nid = \"a\"\nlabel = \"A\"\nwhen = [\"always\"]\n"
            ))
            .is_err()
        );
    }

    #[test]
    fn versions_compare_numerically() {
        use std::cmp::Ordering::*;
        assert_eq!(version_cmp("1.10.0", "1.9.9"), Greater);
        assert_eq!(version_cmp("1.0", "1.0.0"), Equal);
        assert_eq!(version_cmp("v2", "1.99"), Greater);
        assert_eq!(version_cmp("1.0.0-beta", "1.0.0"), Less);
        assert!(app_satisfies(""));
        assert!(app_satisfies("0.0.1"));
        assert!(!app_satisfies("9999"));
    }
}
