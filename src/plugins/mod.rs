//! Plugin host: sandboxed WebAssembly plugins (`wasmi`), declared by a
//! manifest, run on one worker thread, reaching the app only through a
//! small, capability-checked host ABI. See `docs/plugins.md`.
//!
//! Zero cost when no plugin is enabled: no engine, no thread, no
//! subscription; the only work at startup is one `stat` of the state file.
//!
//! This module holds the iced-free side (`Plugins`, the registry of what
//! the loaded plugins declared, decorations). The `App` glue lives in
//! `app/plugins.rs`, the views in `ui/plugins.rs`.

pub mod catalog;
pub mod hostcalls;
pub mod install;
pub mod kv;
pub mod manifest;
pub mod package;
pub mod runtime;
pub mod state;
pub mod worker;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use ferrocord_plugin_sdk::abi::{self, Decoration, DecorationKind};
use futures::channel::mpsc;

use hostcalls::{Grant, Out};
use manifest::Manifest;
use package::Scan;
use state::State;

use crate::net::model::{Message, Presence};

/// Messages with decorations kept at most (oldest dropped first).
pub const MAX_DECORATED: usize = 4096;
/// HTTP requests one plugin may have in flight.
pub const MAX_HTTP_INFLIGHT: u8 = 4;
/// Message ids remembered as already restored (persisted decorations).
const MAX_RESTORED: usize = 20_000;
/// One transform notice per plugin per this many milliseconds.
pub const NOTICE_INTERVAL_MS: u64 = 5_000;

/// Decorations attached by plugins, keyed by message id.
#[derive(Default)]
pub struct Decorations {
    map: HashMap<u64, Vec<(Arc<str>, Decoration)>>,
    order: VecDeque<u64>,
}

impl Decorations {
    /// Replaces `plugin`'s decorations of `message`.
    pub fn set(&mut self, plugin: &str, message: u64, decos: Vec<Decoration>) {
        let entry = self.map.entry(message).or_insert_with(|| {
            self.order.push_back(message);
            Vec::new()
        });
        entry.retain(|(p, _)| &**p != plugin);
        let p: Arc<str> = plugin.into();
        entry.extend(decos.into_iter().map(|d| (p.clone(), d)));
        if entry.is_empty() {
            self.map.remove(&message);
            self.order.retain(|m| *m != message);
        }
        while self.order.len() > MAX_DECORATED {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
    }

    pub fn remove_plugin(&mut self, plugin: &str) {
        self.map.retain(|_, v| {
            v.retain(|(p, _)| &**p != plugin);
            !v.is_empty()
        });
        let map = &self.map;
        self.order.retain(|m| map.contains_key(m));
    }

    pub fn get(&self, message: u64) -> &[(Arc<str>, Decoration)] {
        self.map.get(&message).map_or(&[], Vec::as_slice)
    }

    pub fn highlighted(&self, message: u64) -> bool {
        self.get(message)
            .iter()
            .any(|(_, d)| d.kind == DecorationKind::Highlight)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// Tabs of the Plugins page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Installed,
    /// The community catalog.
    Browse,
}

/// The community catalog as the Browse tab sees it.
#[derive(Debug, Clone, Default)]
pub enum Catalog {
    /// Never opened: nothing fetched (zero cost when unused).
    #[default]
    Idle,
    Loading,
    Ready(Arc<catalog::Index>),
    Failed(String),
}

/// What the install confirmation shows (permissions before installing).
#[derive(Debug, Clone)]
pub enum PendingInstall {
    /// A package the user picked or dropped.
    File {
        path: PathBuf,
        manifest: Box<Manifest>,
    },
    /// A catalog entry (downloaded on confirm).
    Catalog(Box<catalog::Entry>),
}

impl PendingInstall {
    pub fn id(&self) -> &str {
        match self {
            Self::File { manifest, .. } => &manifest.id,
            Self::Catalog(e) => &e.id,
        }
    }
}

/// State of the Plugins settings page.
#[derive(Debug, Default)]
pub struct Page {
    /// Plugin whose permissions are being shown before enabling.
    pub prompt: Option<String>,
    /// Text being typed into string/int/secret settings, by (plugin, key).
    /// Secret drafts start empty and are never filled from the keyring.
    pub drafts: HashMap<(String, String), String>,
    /// The "add a host" box of each plugin with `user_network_hosts`.
    pub host_drafts: HashMap<String, String>,
    pub scanning: bool,
    pub tab: Tab,
    pub catalog: Catalog,
    /// The Browse tab's search box.
    pub search: String,
    /// Waiting for the user to confirm an install.
    pub install: Option<PendingInstall>,
    /// Waiting for the user to confirm removing this plugin.
    pub uninstall: Option<String>,
    /// An install / uninstall is running (the plugin id, or `""` while a
    /// picked file is read).
    pub busy: Option<String>,
    /// Result of the last install / uninstall: (is an error, text).
    pub notice: Option<(bool, String)>,
}

/// A transform waiting for the plugin thread before the send.
#[derive(Debug, Clone)]
pub struct PendingTransform {
    pub ticket: u64,
    pub channel: u64,
    pub content: String,
}

/// The running plugin thread and what its plugins declared.
struct Running {
    handle: worker::Handle,
    generation: u64,
    rx: Arc<Mutex<Option<mpsc::Receiver<Out>>>>,
    /// Sent to the thread, not confirmed yet.
    starting: HashMap<String, Arc<Manifest>>,
    /// Loaded and running.
    loaded: Vec<Arc<Manifest>>,
}

/// The app's plugin state. Holds no engine and no thread until a plugin
/// is enabled.
pub struct Plugins {
    /// `<config dir>/plugins` (`None`: plugins unavailable).
    pub dir: Option<PathBuf>,
    kv_path: Option<PathBuf>,
    /// Write `state.json` (off in mock mode).
    pub persist: bool,
    pub state: State,
    /// Last scan of the plugins directory.
    pub scan: Option<Scan>,
    running: Option<Running>,
    generation: u64,
    pub decorations: Decorations,
    pub page: Page,
    pub pending_transform: Option<PendingTransform>,
    next_ticket: u64,
    next_grant: u64,
    pub http_inflight: HashMap<String, u8>,
    pub http: Option<reqwest::Client>,
    /// ETag of the catalog index last fetched this session.
    pub catalog_etag: Option<String>,
    /// The keyring (or the in-memory store in mock mode / tests) that the
    /// plugin thread reads `secret` settings from.
    pub secrets: Option<Arc<dyn crate::auth::secrets::SecretStore>>,
    /// The logged-in user, handed to plugins with `read_messages`.
    me: Option<abi::SelfUser>,
    /// Messages whose persisted decorations were already asked for.
    restored: HashSet<u64>,
    /// When each plugin's last transform notice was shown.
    pub notice_shown: HashMap<String, u64>,
}

impl Plugins {
    pub fn new(dir: Option<PathBuf>, kv_path: Option<PathBuf>, persist: bool) -> Self {
        Self {
            dir,
            kv_path,
            persist,
            state: State::default(),
            scan: None,
            running: None,
            generation: 0,
            decorations: Decorations::default(),
            page: Page::default(),
            pending_transform: None,
            next_ticket: 0,
            next_grant: 0,
            http_inflight: HashMap::new(),
            http: None,
            catalog_etag: None,
            secrets: None,
            me: None,
            restored: HashSet::new(),
            notice_shown: HashMap::new(),
        }
    }

    /// The logged-in user changed (READY). Stored for plugins started
    /// later; cheap when no plugin runs.
    pub fn set_self(&mut self, me: Option<abi::SelfUser>) {
        if self.me == me {
            return;
        }
        self.me.clone_from(&me);
        if let Some(r) = &self.running {
            r.handle.send(worker::Job::SetSelf(me));
        }
    }

    /// Whether any running plugin may decorate messages.
    pub fn decorates(&self) -> bool {
        self.active()
            .iter()
            .any(|m| m.has(manifest::Permission::Decorations))
    }

    /// Asks the plugin thread to re-apply persisted decorations of the
    /// given (just loaded) messages; each message is asked for once.
    pub fn restore(&mut self, ids: impl IntoIterator<Item = u64>) {
        if !self.decorates() {
            return;
        }
        if self.restored.len() > MAX_RESTORED {
            self.restored.clear();
        }
        let fresh: Vec<u64> = ids
            .into_iter()
            .filter(|id| self.restored.insert(*id))
            .take(worker::MAX_RESTORE)
            .collect();
        if !fresh.is_empty() {
            self.send(worker::Job::Restore(fresh));
        }
    }

    /// Forgets `id`'s decorations: on screen, on the plugin thread and in
    /// the store file (`kv_path`; on a detached thread, since the plugin
    /// thread may be stopping).
    pub fn forget_decorations(&mut self, id: &str) {
        self.decorations.remove_plugin(id);
        self.send(worker::Job::ForgetDecorations(id.to_owned()));
        // Restores must run again for the next plugin that persists.
        self.restored.clear();
        if let Some(path) = self.kv_path.clone().filter(|p| p.is_file()) {
            let id = id.to_owned();
            drop(install::detached("ferrocord-plugin-forget", move || {
                let _ = kv::Kv::new(Some(path)).clear_decorations(&id);
            }));
        }
    }

    /// The user changed the hosts they added to `id`.
    pub fn set_user_hosts(&mut self, id: &str, hosts: Vec<String>) {
        self.send(worker::Job::SetHosts {
            id: id.to_owned(),
            hosts,
        });
    }

    /// Whether a transform notice of `id` may be shown now (rate limit);
    /// records it if so.
    pub fn take_notice_slot(&mut self, id: &str, now_ms: u64) -> bool {
        match self.notice_shown.get(id) {
            Some(t) if now_ms.saturating_sub(*t) < NOTICE_INTERVAL_MS => false,
            _ => {
                self.notice_shown.insert(id.to_owned(), now_ms);
                true
            }
        }
    }

    /// Whether startup has anything to look at: the state file exists.
    /// One `stat`, nothing else, when the user never enabled a plugin.
    pub fn may_have_enabled(&self) -> bool {
        self.dir
            .as_ref()
            .is_some_and(|d| d.join(state::STATE_FILE).is_file())
    }

    /// The plugin thread and wasm engine exist.
    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The receiver of the running thread's outputs (taken once by the
    /// subscription).
    pub fn receiver(&self) -> Option<Arc<Mutex<Option<mpsc::Receiver<Out>>>>> {
        self.running.as_ref().map(|r| r.rx.clone())
    }

    /// Starts the thread if needed.
    fn ensure_running(&mut self) -> Option<&mut Running> {
        if self.running.is_none() {
            let (tx, rx) = mpsc::channel(worker::OUT_QUEUE);
            match worker::spawn(self.kv_path.clone(), tx, crate::app::now_ms) {
                Ok(handle) => {
                    self.generation += 1;
                    if self.me.is_some() {
                        handle.send(worker::Job::SetSelf(self.me.clone()));
                    }
                    self.restored.clear();
                    self.running = Some(Running {
                        handle,
                        generation: self.generation,
                        rx: Arc::new(Mutex::new(Some(rx))),
                        starting: HashMap::new(),
                        loaded: Vec::new(),
                    });
                }
                Err(e) => {
                    tracing::warn!(error = %e, "could not start the plugin thread");
                    return None;
                }
            }
        }
        self.running.as_mut()
    }

    /// Loads `m` from `source` (enabling must already be recorded).
    pub fn load(&mut self, m: &Manifest, source: worker::Source) {
        let record = self.state.plugins.get(&m.id);
        let settings = record.map(|r| r.settings.clone()).unwrap_or_default();
        let user_hosts = record.map(|r| r.extra_hosts(m)).unwrap_or_default();
        // Only a plugin that declares secrets gets the store.
        let secrets = self
            .secrets
            .clone()
            .filter(|_| m.secret_keys().next().is_some());
        let Some(r) = self.ensure_running() else {
            return;
        };
        r.starting.insert(m.id.clone(), Arc::new(m.clone()));
        r.handle.send(worker::Job::Load(Box::new(worker::LoadSpec {
            manifest: m.clone(),
            source,
            settings,
            user_hosts,
            secrets,
        })));
    }

    /// Unloads `id`; stops the thread when nothing is left.
    pub fn unload(&mut self, id: &str) {
        self.decorations.remove_plugin(id);
        self.http_inflight.remove(id);
        let Some(r) = self.running.as_mut() else {
            return;
        };
        r.handle.send(worker::Job::Unload(id.to_owned()));
        r.loaded.retain(|m| m.id != id);
        r.starting.remove(id);
        self.stop_if_idle();
    }

    /// Drops the thread (and engine) when no plugin is loaded or starting.
    fn stop_if_idle(&mut self) {
        if self
            .running
            .as_ref()
            .is_some_and(|r| r.loaded.is_empty() && r.starting.is_empty())
        {
            // A pending transform is kept: its timeout sends the text as
            // typed, so stopping the thread never loses a message.
            self.running = None;
        }
    }

    /// The thread confirmed (or refused) a load. Returns the manifest.
    pub fn loaded(&mut self, id: &str, ok: bool) -> Option<Arc<Manifest>> {
        let r = self.running.as_mut()?;
        let m = r.starting.remove(id)?;
        if ok {
            r.loaded.retain(|o| o.id != id);
            r.loaded.push(m.clone());
        } else {
            self.stop_if_idle();
        }
        Some(m)
    }

    /// A fault disabled `id` on the thread side.
    pub fn faulted_out(&mut self, id: &str) {
        self.decorations.remove_plugin(id);
        if let Some(r) = self.running.as_mut() {
            r.loaded.retain(|m| m.id != id);
            r.starting.remove(id);
        }
        self.stop_if_idle();
    }

    /// Running plugins (loaded).
    pub fn active(&self) -> &[Arc<Manifest>] {
        self.running.as_ref().map_or(&[], |r| r.loaded.as_slice())
    }

    pub fn manifest(&self, id: &str) -> Option<&Arc<Manifest>> {
        self.active().iter().find(|m| m.id == id)
    }

    /// Whether any running plugin subscribed to event `name`.
    pub fn wants(&self, name: &str) -> bool {
        self.active()
            .iter()
            .any(|m| m.events.iter().any(|e| e == name))
    }

    pub fn has_transform(&self) -> bool {
        self.active()
            .iter()
            .any(|m| m.has(manifest::Permission::TransformOutgoing))
    }

    /// The plugin that registered `/name` (first enabled wins).
    pub fn command(&self, name: &str) -> Option<&Arc<Manifest>> {
        self.active()
            .iter()
            .find(|m| m.commands.iter().any(|c| c.name == name))
    }

    /// Context-menu actions: (plugin id, action).
    pub fn actions(&self) -> impl Iterator<Item = (&str, &manifest::ActionSpec)> {
        self.active()
            .iter()
            .flat_map(|m| m.actions.iter().map(move |a| (m.id.as_str(), a)))
    }

    /// Queues an observer event if any plugin listens to it.
    pub fn observe(&self, ev: abi::Event) {
        if let Some(r) = &self.running
            && self.wants(ev.name())
        {
            r.handle.event(ev);
        }
    }

    pub fn send(&self, job: worker::Job) {
        if let Some(r) = &self.running {
            r.handle.send(job);
        }
    }

    /// A grant for one user action in `channel` (and on `message`).
    pub fn grant(&mut self, channel: u64, guild: Option<u64>, message: Option<u64>) -> Grant {
        self.next_grant += 1;
        Grant {
            id: self.next_grant,
            channel,
            guild,
            message,
            expires_ms: crate::app::now_ms() + hostcalls::GRANT_TTL_MS,
        }
    }

    pub fn next_ticket(&mut self) -> u64 {
        self.next_ticket += 1;
        self.next_ticket
    }

    /// Observer events dropped because plugins were too slow.
    pub fn dropped_events(&self) -> u64 {
        self.running.as_ref().map_or(0, |r| r.handle.dropped())
    }

    /// Path to the private store (for uninstall).
    pub fn kv_path(&self) -> Option<&std::path::Path> {
        self.kv_path.as_deref()
    }

    pub fn running_generation(&self) -> Option<u64> {
        self.running.as_ref().map(|r| r.generation)
    }
}

/// A chat message as plugins see it.
pub fn message_info(m: &Message, me: Option<crate::net::model::UserId>) -> abi::MessageInfo {
    abi::MessageInfo {
        id: m.id.0,
        channel_id: m.channel_id.0,
        guild_id: m.guild_id.map(|g| g.0),
        author_id: m.author.id.0,
        author_name: m
            .author_nick
            .clone()
            .filter(|_| m.guild_id.is_some())
            .unwrap_or_else(|| m.author.display_name().to_owned()),
        content: m.content.clone(),
        timestamp_ms: m.timestamp_ms(),
        mine: Some(m.author.id) == me,
    }
}

pub fn presence_name(p: Presence) -> &'static str {
    match p {
        Presence::Online => "online",
        Presence::Idle => "idle",
        Presence::Dnd => "dnd",
        Presence::Offline => "offline",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deco(kind: DecorationKind, t: &str) -> Decoration {
        Decoration {
            kind,
            text: t.into(),
            tooltip: None,
        }
    }

    #[test]
    fn decorations_replace_per_plugin_and_stay_bounded() {
        let mut d = Decorations::default();
        d.set("a", 1, vec![deco(DecorationKind::Badge, "x")]);
        d.set("b", 1, vec![deco(DecorationKind::Highlight, "")]);
        assert_eq!(d.get(1).len(), 2);
        assert!(d.highlighted(1));
        d.set("b", 1, vec![]);
        assert!(!d.highlighted(1));
        assert_eq!(d.get(1).len(), 1);
        d.remove_plugin("a");
        assert!(d.is_empty());
        for i in 0..(MAX_DECORATED as u64 + 10) {
            d.set("a", i, vec![deco(DecorationKind::Line, "l")]);
        }
        assert_eq!(d.len(), MAX_DECORATED);
        assert!(d.get(0).is_empty());
    }

    #[test]
    fn nothing_runs_without_plugins() {
        let dir = tempfile::tempdir().unwrap();
        let p = Plugins::new(Some(dir.path().to_path_buf()), None, false);
        assert!(!p.may_have_enabled());
        assert!(!p.is_running());
        assert!(p.receiver().is_none());
        assert!(!p.wants("message_create"));
    }
}
