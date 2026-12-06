//! The community plugin catalog: an `index.json` kept in a public GitHub
//! repository ([`DEFAULT_INDEX_URL`]), fetched only when the user opens the
//! Browse tab of the Plugins page (never at startup, never in mock /
//! screenshot mode). See `docs/plugins.md` §1.2.
//!
//! The index is untrusted data: every entry is parsed on its own (a bad one
//! is skipped, unknown fields are ignored), text is stripped of control and
//! bidi characters and capped, links must be `https://`, and downloads must
//! come from GitHub's release hosts. Nothing from the index is executed;
//! the package it points to goes through the same install path as a file
//! the user picked, after its SHA-256 matches the index.

use std::path::Path;
use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::manifest::{
    self, Manifest, Permission, valid_host, valid_https_url, valid_id, valid_version_number,
};
use super::package::MAX_PACKAGE_BYTES;
use crate::update::net::{redact_url, url_allowed};

/// Where the catalog lives (the `main` branch of FerroApps/Ferrocord-plugins).
pub const DEFAULT_INDEX_URL: &str =
    "https://raw.githubusercontent.com/FerroApps/Ferrocord-plugins/main/index.json";
/// Overrides [`DEFAULT_INDEX_URL`] (mirrors, tests): an `https://` URL, or
/// `http://` to loopback.
pub const INDEX_URL_ENV: &str = "FERROCORD_PLUGIN_INDEX_URL";
/// The `schema` this build understands. A higher one is refused as a whole
/// (a breaking change); additions keep the number.
pub const SCHEMA_VERSION: u32 = 1;
/// Largest `index.json` read.
pub const MAX_INDEX_BYTES: u64 = 2 * 1024 * 1024;
/// Most entries kept from one index.
pub const MAX_ENTRIES: usize = 1000;
/// Largest package downloaded (the installer's own cap).
pub const MAX_DOWNLOAD: u64 = MAX_PACKAGE_BYTES;
/// Hosts a package may be downloaded from, or redirected to: GitHub
/// release assets and raw files.
pub const DOWNLOAD_HOSTS: [&str; 4] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
    "raw.githubusercontent.com",
];
/// File of the cached index (in the app's cache folder).
pub const CACHE_FILE: &str = "plugin-index.json";

const MAX_NAME: usize = 64;
const MAX_AUTHOR: usize = 64;
const MAX_DESCRIPTION: usize = 300;
const MAX_VERSION: usize = 32;
const MAX_HOSTS: usize = 16;

/// Where the index comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    /// A loopback override: loopback download URLs are allowed too.
    pub loopback: bool,
}

fn is_loopback(u: &url::Url) -> bool {
    matches!(
        u.host(),
        Some(url::Host::Domain("localhost"))
            | Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
            | Some(url::Host::Ipv6(std::net::Ipv6Addr::LOCALHOST))
    )
}

impl Source {
    pub fn from_env() -> Self {
        Self::resolve(std::env::var(INDEX_URL_ENV).ok().as_deref())
    }

    /// [`DEFAULT_INDEX_URL`], or `over` when it is an `https://` URL or a
    /// loopback `http://` one.
    pub fn resolve(over: Option<&str>) -> Self {
        let default = Self {
            url: DEFAULT_INDEX_URL.to_owned(),
            loopback: false,
        };
        let Some(raw) = over.map(str::trim).filter(|s| !s.is_empty()) else {
            return default;
        };
        match url::Url::parse(raw) {
            Ok(u) if u.scheme() == "https" && u.host_str().is_some() => Self {
                url: raw.to_owned(),
                loopback: is_loopback(&u),
            },
            Ok(u) if u.scheme() == "http" && is_loopback(&u) => Self {
                url: raw.to_owned(),
                loopback: true,
            },
            _ => {
                tracing::warn!("{INDEX_URL_ENV} ignored (needs https or a loopback http URL)");
                default
            }
        }
    }

    /// Whether a package may be downloaded from `url`.
    pub fn download_allowed(&self, url: &str) -> bool {
        url::Url::parse(url).is_ok_and(|u| url_allowed(&u, &DOWNLOAD_HOSTS, self.loopback))
    }
}

/// Why an entry cannot be installed on this build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    /// Built for another plugin ABI.
    Api(u32),
    /// Needs a newer Ferrocord.
    App(String),
    /// Asks for a permission this build does not know.
    UnknownPermission,
}

/// One plugin of the catalog (validated, text cleaned).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub api_version: u32,
    pub min_app_version: String,
    /// Sorted, without duplicates (the known ones).
    pub permissions: Vec<Permission>,
    pub network_hosts: Vec<String>,
    /// `https://` or empty.
    pub homepage: String,
    /// `https://` or empty.
    pub icon_url: String,
    pub download_url: String,
    pub sha256: [u8; 32],
    /// Size of the package in bytes (`0`: not given).
    pub size: u64,
    pub blocked: Option<Blocked>,
}

impl Entry {
    pub fn installable(&self) -> bool {
        self.blocked.is_none()
    }

    /// The installed manifest is older than this entry.
    pub fn newer_than(&self, installed: &Manifest) -> bool {
        manifest::version_cmp(&self.version, &installed.version) == std::cmp::Ordering::Greater
    }
}

/// A parsed index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Index {
    /// Sorted by name.
    pub entries: Vec<Entry>,
    /// Entries left out (invalid, duplicate id, over the cap).
    pub skipped: usize,
}

impl Index {
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Entries whose name, author, description or id contain every word of
    /// `query` (case-insensitive).
    pub fn search<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a Entry> + 'a {
        let words: Vec<String> = query
            .split_whitespace()
            .take(8)
            .map(str::to_lowercase)
            .collect();
        self.entries.iter().filter(move |e| {
            let hay = format!("{} {} {} {}", e.name, e.author, e.description, e.id).to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
    }
}

#[derive(Deserialize)]
struct RawIndex {
    schema: u32,
    #[serde(default)]
    plugins: Vec<serde_json::Value>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawEntry {
    id: String,
    name: String,
    version: String,
    author: String,
    description: String,
    api_version: u32,
    min_app_version: String,
    permissions: Vec<String>,
    network_hosts: Vec<String>,
    homepage: String,
    icon_url: String,
    download_url: String,
    sha256: String,
    size: u64,
}

/// Invisible formatting characters that can disguise text (bidi overrides,
/// zero-width joiners, BOM).
fn is_format_char(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{00ad}')
}

/// Untrusted text for display: one line, no control or formatting
/// characters, at most `max` characters (an ellipsis marks a cut).
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut space = false;
    for c in s.chars() {
        if c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if c.is_control() || is_format_char(c) {
            continue;
        }
        if space {
            out.push(' ');
            n += 1;
            space = false;
        }
        if n >= max {
            out.push('…');
            return out;
        }
        out.push(c);
        n += 1;
    }
    out
}

/// 64 hex digits.
pub fn parse_sha256(s: &str) -> Option<[u8; 32]> {
    let s = s.trim();
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

pub fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn entry(raw: RawEntry, source: &Source) -> Option<Entry> {
    if !valid_id(&raw.id) {
        return None;
    }
    let name = clean(&raw.name, MAX_NAME);
    let version = clean(&raw.version, MAX_VERSION);
    if name.is_empty() || version.is_empty() {
        return None;
    }
    let sha256 = parse_sha256(&raw.sha256)?;
    if raw.size > MAX_DOWNLOAD {
        return None;
    }
    if !source.download_allowed(&raw.download_url) || raw.download_url.len() > 500 {
        return None;
    }
    if raw.network_hosts.len() > MAX_HOSTS || !raw.network_hosts.iter().all(|h| valid_host(h)) {
        return None;
    }
    let mut blocked = None;
    let mut permissions = Vec::new();
    for p in &raw.permissions {
        match serde_json::from_value::<Permission>(serde_json::Value::String(p.clone())) {
            Ok(p) => permissions.push(p),
            Err(_) => blocked = Some(Blocked::UnknownPermission),
        }
    }
    permissions.sort();
    permissions.dedup();
    if permissions.contains(&Permission::Network) != !raw.network_hosts.is_empty() {
        return None;
    }
    let min_app_version = if valid_version_number(&raw.min_app_version) {
        raw.min_app_version
    } else {
        String::new()
    };
    if !manifest::app_satisfies(&min_app_version) {
        blocked = Some(Blocked::App(min_app_version.clone()));
    }
    if raw.api_version != ferrocord_plugin_sdk::abi::ABI_VERSION {
        blocked = Some(Blocked::Api(raw.api_version));
    }
    let link = |s: String| {
        if valid_https_url(&s) {
            s
        } else {
            String::new()
        }
    };
    let mut hosts = raw.network_hosts;
    hosts.dedup();
    Some(Entry {
        id: raw.id,
        name,
        version,
        author: clean(&raw.author, MAX_AUTHOR),
        description: clean(&raw.description, MAX_DESCRIPTION),
        api_version: raw.api_version,
        min_app_version,
        permissions,
        network_hosts: hosts,
        homepage: link(raw.homepage),
        icon_url: link(raw.icon_url),
        download_url: raw.download_url,
        sha256,
        size: raw.size,
        blocked,
    })
}

/// Parses `index.json`. Unknown fields anywhere are ignored; an invalid
/// entry is skipped, not fatal; a newer `schema` is an error.
pub fn parse(bytes: &[u8], source: &Source) -> Result<Index, String> {
    if bytes.len() as u64 > MAX_INDEX_BYTES {
        return Err("the plugin index is too large".into());
    }
    let raw: RawIndex =
        serde_json::from_slice(bytes).map_err(|_| "the plugin index is not valid".to_owned())?;
    if raw.schema == 0 || raw.schema > SCHEMA_VERSION {
        return Err(format!(
            "the plugin index uses format {}; update Ferrocord to browse it",
            raw.schema
        ));
    }
    let mut out = Index::default();
    for v in raw.plugins {
        if out.entries.len() >= MAX_ENTRIES {
            out.skipped += 1;
            continue;
        }
        match serde_json::from_value::<RawEntry>(v)
            .ok()
            .and_then(|r| entry(r, source))
        {
            Some(e) if out.get(&e.id).is_none() => out.entries.push(e),
            _ => out.skipped += 1,
        }
    }
    out.entries.sort_by_key(|e| e.name.to_lowercase());
    Ok(out)
}

/// The cached index: its ETag and body.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cached {
    pub etag: Option<String>,
    pub body: String,
    /// The index URL it came from (a changed override ignores the cache).
    pub url: String,
}

/// Reads the cache (blocking; a detached thread).
pub fn read_cache(dir: &Path, url: &str) -> Option<Cached> {
    let p = dir.join(CACHE_FILE);
    if std::fs::metadata(&p).ok()?.len() > MAX_INDEX_BYTES * 2 {
        return None;
    }
    let c: Cached = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    (c.url == url).then_some(c)
}

/// Writes the cache atomically (blocking; a detached thread).
pub fn write_cache(dir: &Path, c: &Cached) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{CACHE_FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec(c).map_err(std::io::Error::other)?)?;
    std::fs::rename(tmp, dir.join(CACHE_FILE))
}

/// The HTTP client of the catalog: HTTPS only (loopback HTTP for tests),
/// redirects only to [`DOWNLOAD_HOSTS`], no cookies, timeouts.
fn client(source: &Source, total: Duration) -> Result<reqwest::Client, String> {
    let loopback = source.loopback;
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            attempt.error("too many redirects")
        } else if url_allowed(attempt.url(), &DOWNLOAD_HOSTS, loopback) {
            attempt.follow()
        } else {
            tracing::warn!(to = %redact_url(attempt.url().as_str()), "plugin catalog: redirect refused");
            attempt.stop()
        }
    });
    reqwest::Client::builder()
        .user_agent(concat!("ferrocord/", env!("CARGO_PKG_VERSION")))
        .redirect(policy)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(20))
        .timeout(total)
        .https_only(!loopback)
        .build()
        .map_err(|_| "no HTTP client".to_owned())
}

async fn read_capped(resp: reqwest::Response, cap: u64) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|n| n > cap) {
        return Err("the download is too large".into());
    }
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "the connection was lost".to_owned())?;
        if out.len() as u64 + chunk.len() as u64 > cap {
            return Err("the download is too large".into());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn net_error(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "the request timed out".into()
    } else {
        "could not reach the server".into()
    }
}

/// What a fetch of the index found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// `304`: the cached body still stands.
    NotModified,
    Fresh {
        body: Vec<u8>,
        etag: Option<String>,
    },
}

/// `GET` the index with `If-None-Match`.
pub async fn fetch_index(source: &Source, etag: Option<&str>) -> Result<Fetched, String> {
    let c = client(source, Duration::from_secs(30))?;
    let mut req = c
        .get(&source.url)
        .header(reqwest::header::ACCEPT, "application/json");
    if let Some(t) = etag {
        req = req.header(reqwest::header::IF_NONE_MATCH, t);
    }
    tracing::info!(url = %redact_url(&source.url), "plugin catalog: fetching the index");
    let resp = req.send().await.map_err(net_error)?;
    match resp.status().as_u16() {
        304 => Ok(Fetched::NotModified),
        200 => {
            let etag = resp
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|v| v.to_str().ok())
                .filter(|v| v.len() <= 200)
                .map(str::to_owned);
            let body = read_capped(resp, MAX_INDEX_BYTES).await?;
            Ok(Fetched::Fresh { body, etag })
        }
        s => Err(format!("the plugin index answered HTTP {s}")),
    }
}

/// Downloads `entry`'s package into memory (capped) and checks it against
/// the index's SHA-256. Dropping the future cancels it.
pub async fn download(source: &Source, entry: &Entry) -> Result<Vec<u8>, String> {
    if !source.download_allowed(&entry.download_url) {
        return Err("the download link is not a GitHub release".into());
    }
    let c = client(source, Duration::from_secs(120))?;
    tracing::info!(plugin = %entry.id, url = %redact_url(&entry.download_url), "plugin catalog: downloading");
    let resp = c
        .get(&entry.download_url)
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .send()
        .await
        .map_err(net_error)?;
    match resp.status().as_u16() {
        200 => {}
        s @ 300..=399 => return Err(format!("redirect refused ({s})")),
        s => return Err(format!("the download answered HTTP {s}")),
    }
    let cap = if entry.size > 0 {
        entry.size
    } else {
        MAX_DOWNLOAD
    };
    let bytes = read_capped(resp, cap).await?;
    if entry.size > 0 && bytes.len() as u64 != entry.size {
        return Err("the download does not have the catalog's size".into());
    }
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    if digest != entry.sha256 {
        tracing::warn!(plugin = %entry.id, "plugin catalog: checksum mismatch");
        return Err("the download does not match the catalog's checksum".into());
    }
    Ok(bytes)
}

/// A built-in index for `--mock` and screenshots (no network): the example
/// plugins plus two made-up ones.
pub fn mock_index() -> Index {
    let manifests = [
        include_str!("../../examples/plugins/text-replacer/plugin.toml"),
        include_str!("../../examples/plugins/word-highlighter/plugin.toml"),
        include_str!("../../examples/plugins/quote-message/plugin.toml"),
    ];
    let mut entries: Vec<Entry> = manifests
        .iter()
        .filter_map(|t| Manifest::parse(t).ok())
        .map(|m| Entry {
            version: if m.id == "word-highlighter" {
                "1.1.0".into()
            } else {
                m.version.clone()
            },
            download_url: format!(
                "https://github.com/FerroApps/Ferrocord/releases/download/plugins/{}.ferroplug",
                m.id
            ),
            homepage: "https://github.com/FerroApps/Ferrocord/tree/main/examples/plugins".into(),
            id: m.id,
            name: m.name,
            author: m.author,
            description: m.description,
            api_version: m.api_version,
            min_app_version: String::new(),
            permissions: m.permissions,
            network_hosts: m.network_hosts,
            icon_url: String::new(),
            sha256: [0; 32],
            size: 0,
            blocked: None,
        })
        .collect();
    let fake = |id: &str, name: &str, author: &str, desc: &str, perms: Vec<Permission>| Entry {
        id: id.into(),
        name: name.into(),
        version: "0.3.1".into(),
        author: author.into(),
        description: desc.into(),
        api_version: 1,
        min_app_version: String::new(),
        network_hosts: if perms.contains(&Permission::Network) {
            vec!["api.mymemory.translated.net".into()]
        } else {
            vec![]
        },
        permissions: perms,
        homepage: format!("https://github.com/example/{id}"),
        icon_url: String::new(),
        download_url: format!(
            "https://github.com/example/{id}/releases/download/v0.3.1/{id}.ferroplug"
        ),
        sha256: [0; 32],
        size: 0,
        blocked: None,
    };
    entries.push(fake(
        "translator",
        "Translator",
        "example",
        "Translates a message into your language from its context menu.",
        vec![
            Permission::Decorations,
            Permission::Network,
            Permission::ReadMessages,
        ],
    ));
    entries.push(fake(
        "read-time",
        "Read Time",
        "example",
        "Shows an estimated reading time under long messages.",
        vec![Permission::Decorations, Permission::ReadMessages],
    ));
    entries.sort_by_key(|e| e.name.to_lowercase());
    Index {
        entries,
        skipped: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn src() -> Source {
        Source::resolve(None)
    }

    fn entry_json(id: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": "Demo",
            "version": "1.2.0",
            "author": "someone",
            "description": "Does things.",
            "api_version": 1,
            "permissions": ["storage"],
            "homepage": "https://github.com/someone/demo",
            "download_url": format!("https://github.com/someone/{id}/releases/download/v1.2.0/{id}.ferroplug"),
            "sha256": SHA,
            "a_future_field": {"nested": [1, 2, 3]}
        })
    }

    #[test]
    fn source_override_rules() {
        assert_eq!(src().url, DEFAULT_INDEX_URL);
        assert!(DEFAULT_INDEX_URL.contains("FerroApps/Ferrocord-plugins"));
        let s = Source::resolve(Some("http://127.0.0.1:9/index.json"));
        assert!(s.loopback && s.url.starts_with("http://127.0.0.1"));
        assert_eq!(Source::resolve(Some("http://example.com/i.json")), src());
        assert_eq!(Source::resolve(Some("file:///etc/passwd")), src());
        let m = Source::resolve(Some("https://mirror.example.org/index.json"));
        assert!(!m.loopback);
        assert!(m.download_allowed("https://github.com/a/b/releases/download/v1/a.zip"));
        assert!(!m.download_allowed("https://evil.example/a.zip"));
        assert!(!m.download_allowed("http://github.com/a.zip"));
        assert!(!m.download_allowed("http://127.0.0.1/a.zip"));
        assert!(s.download_allowed("http://127.0.0.1:5/a.zip"));
    }

    #[test]
    fn parses_and_tolerates_unknown_fields() {
        let doc = serde_json::json!({
            "schema": 1,
            "generated": "2026-12-01",
            "plugins": [entry_json("demo")]
        });
        let i = parse(doc.to_string().as_bytes(), &src()).unwrap();
        assert_eq!(i.entries.len(), 1);
        let e = &i.entries[0];
        assert_eq!(e.id, "demo");
        assert_eq!(e.permissions, [Permission::Storage]);
        assert_eq!(hex(&e.sha256), SHA);
        assert!(e.installable());
    }

    #[test]
    fn bad_entries_are_skipped_not_fatal() {
        let mut bad_sha = entry_json("a");
        bad_sha["sha256"] = "xyz".into();
        let mut bad_host = entry_json("b");
        bad_host["download_url"] = "https://evil.example/b.zip".into();
        let mut bad_id = entry_json("c");
        bad_id["id"] = "../c".into();
        let mut wrong_type = entry_json("d");
        wrong_type["permissions"] = "storage".into();
        let mut net_mismatch = entry_json("e");
        net_mismatch["permissions"] = serde_json::json!(["network"]);
        let dup = entry_json("ok");
        let mut newer_api = entry_json("future");
        newer_api["api_version"] = 2.into();
        let mut unknown_perm = entry_json("perm");
        unknown_perm["permissions"] = serde_json::json!(["storage", "teleport"]);
        let mut newer_app = entry_json("app");
        newer_app["min_app_version"] = "999.0.0".into();
        let doc = serde_json::json!({"schema": 1, "plugins": [
            bad_sha, bad_host, bad_id, wrong_type, net_mismatch, "not an object",
            entry_json("ok"), dup, newer_api, unknown_perm, newer_app
        ]});
        let i = parse(doc.to_string().as_bytes(), &src()).unwrap();
        let ids: Vec<&str> = i.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids.len(), 4, "{ids:?}");
        assert_eq!(i.skipped, 7);
        assert_eq!(i.get("future").unwrap().blocked, Some(Blocked::Api(2)));
        assert_eq!(
            i.get("perm").unwrap().blocked,
            Some(Blocked::UnknownPermission)
        );
        assert_eq!(
            i.get("app").unwrap().blocked,
            Some(Blocked::App("999.0.0".into()))
        );
        assert!(i.get("ok").unwrap().installable());
    }

    #[test]
    fn newer_schema_and_garbage_are_errors() {
        assert!(parse(br#"{"schema": 2, "plugins": []}"#, &src()).is_err());
        assert!(parse(b"<html>", &src()).is_err());
        assert!(parse(br#"{"plugins": []}"#, &src()).is_err());
        let big = vec![b' '; MAX_INDEX_BYTES as usize + 1];
        assert!(parse(&big, &src()).is_err());
    }

    #[test]
    fn untrusted_text_is_cleaned() {
        assert_eq!(clean("  a\n\tb\u{202e}c\u{0}d  ", 50), "a bcd");
        assert_eq!(clean("abcdef", 3), "abc…");
        let mut e = entry_json("t");
        e["name"] = "Evil\u{202e}gnp.exe\nName".into();
        e["description"] = "x".repeat(5000).into();
        e["homepage"] = "javascript:alert(1)".into();
        let doc = serde_json::json!({"schema": 1, "plugins": [e]});
        let i = parse(doc.to_string().as_bytes(), &src()).unwrap();
        let e = &i.entries[0];
        assert_eq!(e.name, "Evilgnp.exe Name");
        assert!(e.description.chars().count() <= MAX_DESCRIPTION + 1);
        assert!(e.homepage.is_empty());
    }

    #[test]
    fn search_matches_every_word() {
        let i = mock_index();
        assert_eq!(i.search("").count(), i.entries.len());
        let hits: Vec<&str> = i.search("WORD high").map(|e| e.id.as_str()).collect();
        assert_eq!(hits, ["word-highlighter"]);
        assert_eq!(i.search("nothing-like-this").count(), 0);
    }

    #[test]
    fn sha_parsing() {
        assert!(parse_sha256(SHA).is_some());
        assert!(parse_sha256(&SHA.to_uppercase()).is_some());
        assert!(parse_sha256(&SHA[1..]).is_none());
        assert!(parse_sha256(&format!("{}é", &SHA[..62])).is_none());
    }

    #[test]
    fn cache_roundtrip_is_bound_to_its_url() {
        let d = tempfile::tempdir().unwrap();
        let c = Cached {
            etag: Some("\"e\"".into()),
            body: "{}".into(),
            url: "u1".into(),
        };
        write_cache(d.path(), &c).unwrap();
        assert_eq!(read_cache(d.path(), "u1").unwrap().etag, c.etag);
        assert!(read_cache(d.path(), "u2").is_none());
    }
}
