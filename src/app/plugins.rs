//! App glue for plugins (`crate::plugins`): the Plugins page, the hook
//! points in sending / channel switches / gateway events, and the requests
//! plugins hand back (performed here with the app's own code paths).
//!
//! Every hook point is a no-op while no plugin is running.

use crate::i18n::{tr, trf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt;
use iced::{Subscription, Task};

use super::{App, Done, Message, View};
use crate::net::Event;
use crate::net::model::*;
use crate::plugins::catalog::{self, Index};
use crate::plugins::hostcalls::{self, Grant, Out};
use crate::plugins::install::{self, Installed};
use crate::plugins::manifest::{self, Manifest};
use crate::plugins::package::{self, Scan};
use crate::plugins::state::State;
use crate::plugins::worker::{Job, Source};
use crate::plugins::{self, PendingInstall, Tab, abi, message_info};

/// How long a send waits for the transform chain before going out as typed.
pub const TRANSFORM_TIMEOUT: Duration = Duration::from_millis(300);
/// Largest HTTP answer handed to a plugin.
pub const MAX_HTTP_RESPONSE: usize = 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// Most messages of a window sent in one `history` event.
const HISTORY_EVENT_MAX: usize = 50;

/// Plugin messages (page input, worker output, task results).
#[derive(Clone)]
pub enum PluginMsg {
    /// Directory scan done; `boot`: start the enabled plugins; `reload`:
    /// restart them all from disk.
    Scanned {
        state: Option<Box<State>>,
        scan: Box<Scan>,
        boot: bool,
        reload: bool,
    },
    Out(Box<Out>),
    /// The Plugins settings page opened: rescan the folder.
    OpenPage,
    /// The switch next to a plugin.
    Toggle(String),
    ConfirmEnable,
    CancelPrompt,
    SetBool(String, String, bool),
    SetChoice(String, String, String),
    EditText(String, String, String),
    /// Typing into a `secret` setting (kept as a draft until saved).
    EditSecret(String, String, String),
    /// Store the typed secret in the keyring.
    SaveSecret(String, String),
    /// Remove a secret from the keyring.
    ClearSecret(String, String),
    /// A keyring write finished: (plugin, key, ok).
    SecretSaved(String, String, bool),
    /// Typing into the "add a host" box of a plugin.
    EditHost(String, String),
    AddHost(String),
    RemoveHost(String, String),
    Reload,
    OpenFolder,
    /// A message context-menu item of a plugin.
    Action {
        plugin: String,
        action: String,
        message: MessageId,
    },
    TransformTimeout(u64),
    /// A tab of the Plugins page.
    Tab(Tab),
    /// The Browse tab's search box.
    Search(String),
    /// Fetch the catalog again.
    RefreshCatalog,
    /// The catalog arrived (index, ETag to remember).
    Catalog(Result<Arc<Index>, String>, Option<String>),
    /// "Install from file…".
    PickFile,
    /// A file dropped on the Plugins page.
    Dropped(std::path::PathBuf),
    /// A picked / dropped package was read (its manifest, or why not).
    Inspected(std::path::PathBuf, Result<Box<Manifest>, String>),
    /// Install / Update on a catalog card.
    Get(String),
    ConfirmInstall,
    CancelInstall,
    Installed(Result<Box<Installed>, String>),
    Uninstall(String),
    ConfirmUninstall,
    CancelUninstall,
    Uninstalled(String, Result<(), String>),
    /// A plugin's homepage / source link.
    OpenLink(String),
    HttpDone {
        plugin: String,
        request: u64,
        grant: Option<Grant>,
        response: Box<abi::HttpResponse>,
    },
}

impl std::fmt::Debug for PluginMsg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Out(o) => write!(f, "PluginMsg::Out({o:?})"),
            Self::Scanned { .. } => f.write_str("PluginMsg::Scanned"),
            Self::Toggle(id) => write!(f, "PluginMsg::Toggle({id})"),
            Self::Action { plugin, action, .. } => {
                write!(f, "PluginMsg::Action({plugin}/{action})")
            }
            Self::TransformTimeout(t) => write!(f, "PluginMsg::TransformTimeout({t})"),
            Self::HttpDone { plugin, .. } => write!(f, "PluginMsg::HttpDone({plugin})"),
            Self::Tab(t) => write!(f, "PluginMsg::Tab({t:?})"),
            Self::Catalog(r, _) => write!(f, "PluginMsg::Catalog(ok: {})", r.is_ok()),
            Self::Get(id) => write!(f, "PluginMsg::Get({id})"),
            Self::Installed(r) => write!(f, "PluginMsg::Installed(ok: {})", r.is_ok()),
            Self::Uninstall(id) => write!(f, "PluginMsg::Uninstall({id})"),
            Self::Uninstalled(id, _) => write!(f, "PluginMsg::Uninstalled({id})"),
            other => f.write_str(match other {
                Self::OpenPage => "PluginMsg::OpenPage",
                Self::ConfirmEnable => "PluginMsg::ConfirmEnable",
                Self::CancelPrompt => "PluginMsg::CancelPrompt",
                Self::Reload => "PluginMsg::Reload",
                Self::OpenFolder => "PluginMsg::OpenFolder",
                Self::Search(_) => "PluginMsg::Search",
                Self::RefreshCatalog => "PluginMsg::RefreshCatalog",
                Self::PickFile => "PluginMsg::PickFile",
                Self::Dropped(_) => "PluginMsg::Dropped",
                Self::Inspected(..) => "PluginMsg::Inspected",
                Self::ConfirmInstall => "PluginMsg::ConfirmInstall",
                Self::CancelInstall => "PluginMsg::CancelInstall",
                Self::ConfirmUninstall => "PluginMsg::ConfirmUninstall",
                Self::CancelUninstall => "PluginMsg::CancelUninstall",
                Self::OpenLink(_) => "PluginMsg::OpenLink",
                _ => "PluginMsg::Setting",
            }),
        }
    }
}

fn msg(m: PluginMsg) -> Message {
    Message::Plugin(m)
}

/// Subscription key: one stream per plugin-thread generation.
struct OutKey {
    generation: u64,
    rx: Arc<Mutex<Option<futures::channel::mpsc::Receiver<Out>>>>,
}

impl std::hash::Hash for OutKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        "plugins".hash(state);
        self.generation.hash(state);
    }
}

fn out_stream(k: &OutKey) -> futures::stream::BoxStream<'static, Out> {
    match k.rx.lock().ok().and_then(|mut r| r.take()) {
        Some(rx) => rx.boxed(),
        None => futures::stream::empty().boxed(),
    }
}

fn scan_task(dir: std::path::PathBuf, boot: bool) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let state = boot.then(|| Box::new(State::load(&dir)));
                if !boot {
                    // Leftovers of an install cut short by a quit.
                    install::cleanup(&dir);
                }
                // At boot nothing is scanned unless something is enabled.
                let scan = if state.as_ref().is_none_or(|s| s.any_enabled()) {
                    package::scan(&dir)
                } else {
                    Scan::default()
                };
                (state, Box::new(scan))
            })
            .await
            .unwrap_or_default()
        },
        move |(state, scan)| {
            msg(PluginMsg::Scanned {
                state,
                scan,
                boot,
                reload: false,
            })
        },
    )
}

impl App {
    /// Startup: nothing at all unless a state file exists (then its
    /// enabled plugins are started off the UI thread).
    pub(super) fn boot_plugins(&mut self) -> Task<Message> {
        match &self.plugins.dir {
            Some(dir) if self.plugins.may_have_enabled() => scan_task(dir.clone(), true),
            _ => Task::none(),
        }
    }

    /// The plugin thread's outputs, while it runs.
    pub(super) fn plugin_subscription(&self) -> Option<Subscription<Message>> {
        let rx = self.plugins.receiver()?;
        let key = OutKey {
            generation: self.plugins.running_generation()?,
            rx,
        };
        Some(Subscription::run_with(key, out_stream).map(|o| msg(PluginMsg::Out(Box::new(o)))))
    }

    fn persist_plugins(&self) -> Task<Message> {
        let (Some(dir), true) = (self.plugins.dir.clone(), self.plugins.persist) else {
            return Task::none();
        };
        let state = self.plugins.state.clone();
        Task::perform(
            async move { tokio::task::spawn_blocking(move || state.save(&dir)).await },
            |r| {
                if !matches!(r, Ok(Ok(()))) {
                    tracing::warn!("could not save the plugins state");
                }
                Message::Done(Done::Ignored)
            },
        )
    }

    fn plugin_name(&self, id: &str) -> String {
        self.plugins
            .manifest(id)
            .map(|m| m.name.clone())
            .or_else(|| {
                self.plugins
                    .scan
                    .as_ref()
                    .and_then(|s| s.get(id))
                    .map(|f| f.manifest.name.clone())
            })
            .unwrap_or_else(|| id.to_owned())
    }

    /// Starts `m` from the scanned folder (the grant must cover it).
    fn start_plugin(&mut self, m: &Manifest, path: std::path::PathBuf) {
        self.plugins.load(m, Source::Path(path));
    }

    /// Disables `id` (persisted) and unloads it.
    fn disable_plugin(&mut self, id: &str, reason: Option<String>) -> Task<Message> {
        self.plugins.state.disable(id, reason);
        // Persisted decorations belong to the enabled plugin only.
        self.plugins.forget_decorations(id);
        self.plugins.unload(id);
        self.persist_plugins()
    }

    /// Stores a `secret` setting in the keyring (an empty value removes
    /// it) on a detached thread, records that it is set (never the value)
    /// and tells the running plugin.
    fn store_plugin_secret(&mut self, id: &str, key: &str, text: String) -> Task<Message> {
        let Some(spec) = self
            .plugins
            .scan
            .as_ref()
            .and_then(|s| s.get(id))
            .and_then(|f| f.manifest.setting(key))
            .filter(|s| s.kind.is_secret())
            .cloned()
        else {
            return Task::none();
        };
        let value = abi::SettingValue::Str(text);
        if spec.check(&value).is_err() {
            self.plugins.page.notice = Some((true, tr("The secret is too long.").into()));
            return Task::none();
        }
        let abi::SettingValue::Str(text) = value else {
            return Task::none();
        };
        let set = !text.is_empty();
        let r = self.plugins.state.plugins.entry(id.to_owned()).or_default();
        r.secrets_set.retain(|k| k != key);
        if set {
            r.secrets_set.push(key.to_owned());
        }
        self.plugins.page.notice = None;
        self.plugins.send(Job::SettingChanged {
            id: id.to_owned(),
            key: key.to_owned(),
            value: abi::SettingValue::Str(text.clone()),
        });
        let Some(store) = self.plugins.secrets.clone() else {
            return self.persist_plugins();
        };
        let (pid, k) = (id.to_owned(), key.to_owned());
        let write = Task::perform(
            install::detached("ferrocord-plugin-secret", move || {
                let secret = crate::auth::secrets::Secret::new(text);
                crate::auth::secrets::set_plugin_secret(&*store, &pid, &k, Some(&secret)).is_ok()
            }),
            {
                let (id, key) = (id.to_owned(), key.to_owned());
                move |ok| {
                    msg(PluginMsg::SecretSaved(
                        id.clone(),
                        key.clone(),
                        ok == Some(true),
                    ))
                }
            },
        );
        Task::batch([self.persist_plugins(), write])
    }

    /// Adds a host the user typed to a plugin with `user_network_hosts`.
    fn add_user_host(&mut self, id: &str, typed: &str) -> Task<Message> {
        let Some(m) = self
            .plugins
            .scan
            .as_ref()
            .and_then(|s| s.get(id))
            .map(|f| f.manifest.clone())
            .filter(|m| m.user_network_hosts)
        else {
            return Task::none();
        };
        let Some(host) = manifest::parse_user_host(typed) else {
            self.plugins.page.notice = Some((
                true,
                tr("Enter a public domain name such as api.example.com (no IP addresses, local names or Discord hosts).").into(),
            ));
            return Task::none();
        };
        let r = self.plugins.state.plugins.entry(id.to_owned()).or_default();
        if !r.user_hosts.contains(&host) && !m.network_hosts.contains(&host) {
            if r.user_hosts.len() >= manifest::MAX_USER_HOSTS {
                self.plugins.page.notice = Some((
                    true,
                    trf(
                        tr("At most {count} hosts can be added to a plugin."),
                        &[("count", &manifest::MAX_USER_HOSTS)],
                    ),
                ));
                return Task::none();
            }
            r.user_hosts.push(host);
        }
        self.plugins.page.notice = None;
        self.plugins.page.host_drafts.remove(id);
        self.push_user_hosts(id);
        self.persist_plugins()
    }

    /// Hands a running plugin its current user hosts.
    fn push_user_hosts(&mut self, id: &str) {
        let Some(m) = self.plugins.manifest(id).cloned() else {
            return;
        };
        let hosts = self
            .plugins
            .state
            .plugins
            .get(id)
            .map(|r| r.extra_hosts(&m))
            .unwrap_or_default();
        self.plugins.set_user_hosts(id, hosts);
    }

    /// Names of users from what the app already holds (no request is
    /// made): the server nickname in `guild_id`, else the global name,
    /// else the username. Unknown ids are left out.
    pub(super) fn plugin_users(&self, req: &abi::UserLookupReq) -> Vec<abi::UserInfo> {
        let guild = req.guild_id.map(Snowflake);
        let open = self.open_channel().and_then(|c| self.chat.messages.get(&c));
        req.user_ids
            .iter()
            .take(hostcalls::MAX_LOOKUP_USERS)
            .filter_map(|&id| {
                let uid = Snowflake(id);
                let user = self
                    .chat
                    .me
                    .as_ref()
                    .filter(|u| u.id == uid)
                    .or_else(|| self.chat.users.get(&uid))
                    .or_else(|| {
                        open.and_then(|w| {
                            w.messages
                                .iter()
                                .rev()
                                .find(|m| m.author.id == uid)
                                .map(|m| &m.author)
                        })
                    })?;
                let nick = self.chat.nick(guild, uid).map(str::to_owned);
                Some(abi::UserInfo {
                    id,
                    name: nick
                        .clone()
                        .unwrap_or_else(|| user.display_name().to_owned()),
                    username: user.username.clone(),
                    global_name: user.global_name.clone().filter(|g| !g.is_empty()),
                    nick,
                    bot: user.bot,
                })
            })
            .collect()
    }

    pub(super) fn on_plugin(&mut self, m: PluginMsg) -> Task<Message> {
        match m {
            PluginMsg::Scanned {
                state,
                scan,
                boot,
                reload,
            } => {
                if let Some(s) = state {
                    self.plugins.state = *s;
                }
                self.plugins.scan = Some(*scan);
                self.plugins.page.scanning = false;
                self.fill_plugin_drafts();
                if boot || reload {
                    return self.start_enabled(reload);
                }
                Task::none()
            }
            PluginMsg::Out(o) => self.on_plugin_out(*o),
            PluginMsg::OpenPage => {
                let page = &mut self.plugins.page;
                page.prompt = None;
                page.install = None;
                page.uninstall = None;
                self.rescan()
            }
            PluginMsg::Toggle(id) => {
                if self.plugins.state.is_enabled(&id) {
                    self.disable_plugin(&id, None)
                } else {
                    // Enabling always shows what the plugin may do first.
                    self.plugins.page.prompt = Some(id);
                    Task::none()
                }
            }
            PluginMsg::CancelPrompt => {
                self.plugins.page.prompt = None;
                Task::none()
            }
            PluginMsg::ConfirmEnable => {
                let Some(id) = self.plugins.page.prompt.take() else {
                    return Task::none();
                };
                let Some(found) = self.plugins.scan.as_ref().and_then(|s| s.get(&id)).cloned()
                else {
                    return Task::none();
                };
                self.plugins.state.enable(&found.manifest);
                self.start_plugin(&found.manifest, found.path);
                self.persist_plugins()
            }
            PluginMsg::SetBool(id, key, v) => {
                self.set_plugin_setting(&id, &key, abi::SettingValue::Bool(v))
            }
            PluginMsg::SetChoice(id, key, v) => {
                self.set_plugin_setting(&id, &key, abi::SettingValue::Str(v))
            }
            PluginMsg::EditSecret(id, key, text) => {
                self.plugins.page.drafts.insert((id, key), text);
                Task::none()
            }
            PluginMsg::SaveSecret(id, key) => {
                let text = self
                    .plugins
                    .page
                    .drafts
                    .remove(&(id.clone(), key.clone()))
                    .unwrap_or_default();
                if text.is_empty() {
                    return Task::none();
                }
                self.store_plugin_secret(&id, &key, text)
            }
            PluginMsg::ClearSecret(id, key) => {
                self.plugins.page.drafts.remove(&(id.clone(), key.clone()));
                self.store_plugin_secret(&id, &key, String::new())
            }
            PluginMsg::SecretSaved(id, key, ok) => {
                if !ok {
                    // The keyring refused: do not claim it is saved.
                    if let Some(r) = self.plugins.state.plugins.get_mut(&id) {
                        r.secrets_set.retain(|k| *k != key);
                    }
                    self.plugins.page.notice = Some((
                        true,
                        tr("The secret could not be saved in the system keyring.").into(),
                    ));
                    return self.persist_plugins();
                }
                Task::none()
            }
            PluginMsg::EditHost(id, text) => {
                self.plugins
                    .page
                    .host_drafts
                    .insert(id, text.chars().take(300).collect());
                Task::none()
            }
            PluginMsg::AddHost(id) => {
                let typed = self
                    .plugins
                    .page
                    .host_drafts
                    .get(&id)
                    .cloned()
                    .unwrap_or_default();
                self.add_user_host(&id, &typed)
            }
            PluginMsg::RemoveHost(id, host) => {
                if let Some(r) = self.plugins.state.plugins.get_mut(&id) {
                    r.user_hosts.retain(|h| *h != host);
                }
                self.push_user_hosts(&id);
                self.persist_plugins()
            }
            PluginMsg::EditText(id, key, text) => {
                let spec = self
                    .plugins
                    .scan
                    .as_ref()
                    .and_then(|s| s.get(&id))
                    .and_then(|f| f.manifest.setting(&key))
                    .cloned();
                self.plugins
                    .page
                    .drafts
                    .insert((id.clone(), key.clone()), text.clone());
                let value = match spec.map(|s| s.kind) {
                    // Secrets are saved explicitly (`SaveSecret`), never
                    // on every keystroke.
                    Some(manifest::SettingKind::Secret { .. }) => return Task::none(),
                    Some(manifest::SettingKind::Int { .. }) => match text.trim().parse() {
                        Ok(i) => abi::SettingValue::Int(i),
                        Err(_) => return Task::none(),
                    },
                    _ => abi::SettingValue::Str(text),
                };
                self.set_plugin_setting(&id, &key, value)
            }
            PluginMsg::Reload => {
                self.plugins.page.prompt = None;
                let Some(dir) = self.plugins.dir.clone() else {
                    return Task::none();
                };
                self.plugins.page.scanning = true;
                // Rescan, then restart every enabled plugin from disk.
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || package::scan(&dir))
                            .await
                            .unwrap_or_default()
                    },
                    |scan| {
                        msg(PluginMsg::Scanned {
                            state: None,
                            scan: Box::new(scan),
                            boot: false,
                            reload: true,
                        })
                    },
                )
            }
            PluginMsg::OpenFolder => {
                let Some(dir) = self.plugins.dir.clone() else {
                    return Task::none();
                };
                if self.cfg.mock {
                    return Task::none();
                }
                Task::perform(
                    async move {
                        let d = dir.clone();
                        let _ =
                            tokio::task::spawn_blocking(move || std::fs::create_dir_all(d)).await;
                        super::opener::open(dir.to_string_lossy().into_owned()).await
                    },
                    |_| Message::Done(Done::Ignored),
                )
            }
            PluginMsg::Action {
                plugin,
                action,
                message,
            } => {
                self.menu = None;
                let Some(c) = self.open_chan() else {
                    return Task::none();
                };
                let Some(m) = self.chat.message(c, message) else {
                    return Task::none();
                };
                let info = message_info(m, self.chat.me_id());
                let guild = m.guild_id.map(|g| g.0);
                let grant = self.plugins.grant(c.0, guild, Some(message.0));
                self.plugins.send(Job::Action {
                    id: plugin,
                    input: abi::ActionInput {
                        action,
                        message: info,
                    },
                    grant,
                });
                Task::none()
            }
            PluginMsg::TransformTimeout(ticket) => match self.plugins.pending_transform.take() {
                Some(p) if p.ticket == ticket => {
                    tracing::warn!("plugin transform timed out; sending as typed");
                    self.send_plugin_text(Snowflake(p.channel), p.content, true)
                }
                other => {
                    self.plugins.pending_transform = other;
                    Task::none()
                }
            },
            PluginMsg::Tab(t) => {
                self.plugins.page.tab = t;
                self.plugins.page.prompt = None;
                match (t, &self.plugins.page.catalog) {
                    (Tab::Browse, plugins::Catalog::Idle | plugins::Catalog::Failed(_)) => {
                        self.load_catalog()
                    }
                    _ => Task::none(),
                }
            }
            PluginMsg::Search(q) => {
                self.plugins.page.search = q.chars().take(100).collect();
                Task::none()
            }
            PluginMsg::RefreshCatalog => {
                if matches!(self.plugins.page.catalog, plugins::Catalog::Loading) {
                    return Task::none();
                }
                self.load_catalog()
            }
            PluginMsg::Catalog(r, etag) => {
                self.plugins.page.catalog = match r {
                    Ok(i) => {
                        if etag.is_some() {
                            self.plugins.catalog_etag = etag;
                        }
                        plugins::Catalog::Ready(i)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "plugin catalog unavailable");
                        plugins::Catalog::Failed(e)
                    }
                };
                Task::none()
            }
            PluginMsg::PickFile => {
                if self.cfg.mock {
                    self.toast = Some(tr("File dialogs are disabled in mock mode.").into());
                    return Task::none();
                }
                if self.plugins.dir.is_none() || self.plugins.page.busy.is_some() {
                    return Task::none();
                }
                Task::perform(
                    async {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title(tr("Install a plugin"))
                            .add_filter(tr("Ferrocord plugin"), &["ferroplug", "zip"])
                            .pick_file()
                            .await;
                        picked.map(|f| f.path().to_path_buf())
                    },
                    |p| match p {
                        Some(p) => msg(PluginMsg::Dropped(p)),
                        None => Message::Done(Done::Ignored),
                    },
                )
            }
            PluginMsg::Dropped(path) => {
                if self.plugins.dir.is_none() || self.plugins.page.busy.is_some() {
                    return Task::none();
                }
                if !install::is_archive(&path) {
                    self.plugins.page.notice = Some((
                        true,
                        tr("Plugins are installed from .ferroplug or .zip files.").into(),
                    ));
                    return Task::none();
                }
                self.plugins.page.busy = Some(String::new());
                let p = path.clone();
                Task::perform(
                    install::detached("ferrocord-plugin-read", move || {
                        install::inspect(&p).map(Box::new)
                    }),
                    move |r| {
                        msg(PluginMsg::Inspected(
                            path.clone(),
                            r.unwrap_or_else(|| Err("crashed".into())),
                        ))
                    },
                )
            }
            PluginMsg::Inspected(path, r) => {
                let page = &mut self.plugins.page;
                page.busy = None;
                match r {
                    Ok(manifest) => {
                        page.tab = Tab::Installed;
                        page.prompt = None;
                        page.notice = None;
                        page.install = Some(PendingInstall::File { path, manifest });
                    }
                    Err(e) => {
                        page.notice = Some((
                            true,
                            trf(
                                tr("This is not a plugin Ferrocord can install: {error}"),
                                &[("error", &e)],
                            ),
                        ));
                    }
                }
                Task::none()
            }
            PluginMsg::Get(id) => {
                let plugins::Catalog::Ready(index) = &self.plugins.page.catalog else {
                    return Task::none();
                };
                let Some(e) = index.get(&id).filter(|e| e.installable()) else {
                    return Task::none();
                };
                self.plugins.page.notice = None;
                self.plugins.page.install = Some(PendingInstall::Catalog(Box::new(e.clone())));
                Task::none()
            }
            PluginMsg::CancelInstall => {
                self.plugins.page.install = None;
                Task::none()
            }
            PluginMsg::ConfirmInstall => self.confirm_install(),
            PluginMsg::Installed(r) => {
                self.plugins.page.busy = None;
                match r {
                    Ok(done) => {
                        let m = &done.manifest;
                        let text = match &done.previous {
                            Some(_) if self.plugins.state.is_enabled(&m.id) => trf(
                                tr("{name} was updated to version {version}."),
                                &[("name", &m.name), ("version", &m.version)],
                            ),
                            Some(_) => trf(
                                tr("{name} was updated to version {version}. It is still off."),
                                &[("name", &m.name), ("version", &m.version)],
                            ),
                            None => trf(
                                tr(
                                    "{name} is installed. It stays off until you turn it on and accept its permissions.",
                                ),
                                &[("name", &m.name)],
                            ),
                        };
                        self.plugins.page.notice = Some((false, text));
                        // Rescan and restart enabled plugins from disk: an
                        // upgrade that asks for more is turned off there.
                        self.on_plugin(PluginMsg::Reload)
                    }
                    Err(e) => {
                        self.plugins.page.notice = Some((
                            true,
                            trf(
                                tr("The plugin was not installed: {error}"),
                                &[("error", &e)],
                            ),
                        ));
                        Task::none()
                    }
                }
            }
            PluginMsg::Uninstall(id) => {
                self.plugins.page.prompt = None;
                self.plugins.page.uninstall = Some(id);
                Task::none()
            }
            PluginMsg::CancelUninstall => {
                self.plugins.page.uninstall = None;
                Task::none()
            }
            PluginMsg::ConfirmUninstall => self.confirm_uninstall(),
            PluginMsg::Uninstalled(id, r) => {
                self.plugins.page.busy = None;
                self.plugins.page.notice = Some(match r {
                    Ok(()) => (
                        false,
                        trf(
                            tr("{name} was removed."),
                            &[("name", &self.plugin_name(&id))],
                        ),
                    ),
                    Err(e) => (
                        true,
                        trf(tr("The plugin was not removed: {error}"), &[("error", &e)]),
                    ),
                });
                self.rescan()
            }
            PluginMsg::OpenLink(url) => {
                if self.cfg.mock || !plugins::manifest::valid_https_url(&url) {
                    return Task::none();
                }
                Task::perform(super::opener::open(url), |_| Message::Done(Done::Ignored))
            }
            PluginMsg::HttpDone {
                plugin,
                request,
                grant,
                mut response,
            } => {
                if let Some(n) = self.plugins.http_inflight.get_mut(&plugin) {
                    *n = n.saturating_sub(1);
                }
                response.request_id = request;
                self.plugins.send(Job::HttpDone {
                    id: plugin,
                    response: *response,
                    grant,
                });
                Task::none()
            }
        }
    }

    /// Opens the catalog: the built-in index in mock / screenshot mode,
    /// otherwise the cached index revalidated with its ETag (network only
    /// here, when the user opens the Browse tab or refreshes it).
    fn load_catalog(&mut self) -> Task<Message> {
        if self.cfg.mock || self.cfg.screenshot.is_some() {
            self.plugins.page.catalog = plugins::Catalog::Ready(Arc::new(catalog::mock_index()));
            return Task::none();
        }
        self.plugins.page.catalog = plugins::Catalog::Loading;
        let source = catalog::Source::from_env();
        let cache_dir = self.cfg.cache_dir.clone();
        let known = self.plugins.catalog_etag.clone();
        Task::perform(fetch_catalog(source, cache_dir, known), |(r, etag)| {
            msg(PluginMsg::Catalog(r, etag))
        })
    }

    /// Installs the confirmed package (download + checksum first for a
    /// catalog entry). Blocking work runs on a detached thread.
    fn confirm_install(&mut self) -> Task<Message> {
        let Some(pending) = self.plugins.page.install.take() else {
            return Task::none();
        };
        let Some(dir) = self.plugins.dir.clone() else {
            return Task::none();
        };
        if self.cfg.mock {
            self.plugins.page.notice = Some((
                true,
                tr("Installing plugins is disabled in mock mode.").into(),
            ));
            return Task::none();
        }
        if self.plugins.page.busy.is_some() {
            return Task::none();
        }
        self.plugins.page.busy = Some(pending.id().to_owned());
        let done = |r: Option<Result<Installed, String>>| {
            msg(PluginMsg::Installed(
                r.unwrap_or_else(|| Err("crashed".into())).map(Box::new),
            ))
        };
        match pending {
            PendingInstall::File { path, .. } => Task::perform(
                install::detached("ferrocord-plugin-install", move || {
                    install::install(&dir, &path, None)
                }),
                done,
            ),
            PendingInstall::Catalog(entry) => Task::perform(
                install_from_catalog(catalog::Source::from_env(), *entry, dir),
                move |r| done(Some(r)),
            ),
        }
    }

    /// Removes the confirmed plugin: unloads it, forgets its record (grants,
    /// settings) and deletes its files and private store.
    fn confirm_uninstall(&mut self) -> Task<Message> {
        let Some(id) = self.plugins.page.uninstall.take() else {
            return Task::none();
        };
        let (Some(dir), Some(found)) = (
            self.plugins.dir.clone(),
            self.plugins.scan.as_ref().and_then(|s| s.get(&id)).cloned(),
        ) else {
            return Task::none();
        };
        if self.cfg.mock {
            self.plugins.page.notice = Some((
                true,
                tr("Removing plugins is disabled in mock mode.").into(),
            ));
            return Task::none();
        }
        self.plugins.unload(&id);
        self.plugins.forget_decorations(&id);
        self.plugins.state.plugins.remove(&id);
        let secret_keys: Vec<String> = found.manifest.secret_keys().map(str::to_owned).collect();
        if let (Some(store), false) = (self.plugins.secrets.clone(), secret_keys.is_empty()) {
            let pid = id.clone();
            drop(install::detached("ferrocord-plugin-secret", move || {
                crate::auth::secrets::delete_plugin_secrets(&*store, &pid, &secret_keys);
            }));
        }
        self.plugins.page.busy = Some(id.clone());
        let kv = self.plugins.kv_path().map(std::path::Path::to_path_buf);
        let persist = self.persist_plugins();
        let remove = Task::perform(
            install::detached("ferrocord-plugin-remove", {
                let id = id.clone();
                move || install::uninstall(&dir, &found.path, &id, kv.as_deref())
            }),
            move |r| {
                msg(PluginMsg::Uninstalled(
                    id.clone(),
                    r.unwrap_or_else(|| Err("crashed".into())),
                ))
            },
        );
        Task::batch([persist, remove])
    }

    /// Text and number settings are edited in `page.drafts`, filled once
    /// per scan (when the page opens), never rebuilt from the state while
    /// the user types.
    fn fill_plugin_drafts(&mut self) {
        let Some(scan) = &self.plugins.scan else {
            return;
        };
        let mut drafts = std::collections::HashMap::new();
        for f in &scan.found {
            let stored = self
                .plugins
                .state
                .plugins
                .get(&f.manifest.id)
                .map(|r| r.settings.clone())
                .unwrap_or_default();
            for (key, v) in f.manifest.effective_settings(&stored) {
                if f.manifest.setting(&key).is_some_and(|s| s.kind.is_secret()) {
                    // Secret boxes start empty: never filled from the keyring.
                    continue;
                }
                let text = match v {
                    abi::SettingValue::Int(i) => i.to_string(),
                    abi::SettingValue::Str(s) => s,
                    abi::SettingValue::Bool(_) => continue,
                };
                drafts.insert((f.manifest.id.clone(), key), text);
            }
        }
        self.plugins.page.drafts = drafts;
    }

    fn rescan(&mut self) -> Task<Message> {
        match self.plugins.dir.clone() {
            Some(dir) => {
                self.plugins.page.scanning = true;
                scan_task(dir, false)
            }
            None => Task::none(),
        }
    }

    /// Starts every enabled plugin whose grant still covers its manifest;
    /// `reload` restarts the running ones too (hot reload).
    fn start_enabled(&mut self, reload: bool) -> Task<Message> {
        let Some(scan) = self.plugins.scan.clone() else {
            return Task::none();
        };
        let mut changed = false;
        let enabled: Vec<String> = self
            .plugins
            .state
            .plugins
            .iter()
            .filter(|(_, r)| r.enabled)
            .map(|(id, _)| id.clone())
            .collect();
        for id in enabled {
            let Some(found) = scan.get(&id) else {
                // Removed from disk: stop it, keep it enabled for when it
                // comes back.
                self.plugins.unload(&id);
                continue;
            };
            let covered = self
                .plugins
                .state
                .plugins
                .get(&id)
                .is_some_and(|r| r.covers(&found.manifest));
            if !covered {
                self.plugins.state.disable(
                    &id,
                    Some(tr("The new version asks for more permissions: enable it again to review them.").into()),
                );
                self.plugins.forget_decorations(&id);
                self.plugins.unload(&id);
                changed = true;
                continue;
            }
            if reload || self.plugins.manifest(&id).is_none() {
                self.start_plugin(&found.manifest, found.path.clone());
            }
        }
        if changed {
            self.persist_plugins()
        } else {
            Task::none()
        }
    }

    fn set_plugin_setting(&mut self, id: &str, key: &str, v: abi::SettingValue) -> Task<Message> {
        let Some(spec) = self
            .plugins
            .scan
            .as_ref()
            .and_then(|s| s.get(id))
            .and_then(|f| f.manifest.setting(key))
        else {
            return Task::none();
        };
        if spec.check(&v).is_err() || spec.kind.is_secret() {
            return Task::none();
        }
        self.plugins
            .state
            .plugins
            .entry(id.to_owned())
            .or_default()
            .settings
            .insert(key.to_owned(), v.clone());
        self.plugins.send(Job::SettingChanged {
            id: id.to_owned(),
            key: key.to_owned(),
            value: v,
        });
        self.persist_plugins()
    }

    fn on_plugin_out(&mut self, o: Out) -> Task<Message> {
        match o {
            Out::Loaded { id, error } => {
                let ok = error.is_none();
                if self.plugins.loaded(&id, ok).is_none() {
                    // Disabled while it was loading.
                    return Task::none();
                }
                match error {
                    Some(e) => {
                        self.toast = Some(format!(
                            "Plugin \u{201c}{}\u{201d} could not start: {e}",
                            self.plugin_name(&id)
                        ));
                        self.disable_plugin(&id, Some(e))
                    }
                    None => {
                        // Let it see the open channel right away.
                        self.plugin_channel_switch();
                        Task::none()
                    }
                }
            }
            Out::Faulted {
                id,
                reason,
                disabled,
            } => {
                if !disabled {
                    return Task::none();
                }
                let name = self.plugin_name(&id);
                self.plugins.faulted_out(&id);
                self.plugins.forget_decorations(&id);
                self.toast = Some(format!(
                    "Plugin \u{201c}{name}\u{201d} was turned off: it {reason} repeatedly."
                ));
                self.plugins.state.disable(
                    &id,
                    Some(format!("Turned off after repeated errors: it {reason}.")),
                );
                self.persist_plugins()
            }
            Out::Toast { id, text } => {
                if self.plugins.manifest(&id).is_some() {
                    self.toast = Some(format!("{}: {text}", self.plugin_name(&id)));
                }
                Task::none()
            }
            Out::Transformed {
                ticket,
                text,
                notices,
            } => match self.plugins.pending_transform.take() {
                Some(p) if p.ticket == ticket => {
                    let content = text.unwrap_or(p.content);
                    let task = self.send_plugin_text(Snowflake(p.channel), content, true);
                    self.show_transform_notice(notices);
                    task
                }
                other => {
                    self.plugins.pending_transform = other;
                    Task::none()
                }
            },
            Out::Send {
                id,
                channel,
                content,
            } => {
                if self.plugins.manifest(&id).is_none()
                    || !self.chat.channels.contains_key(&Snowflake(channel))
                {
                    return Task::none();
                }
                tracing::info!(plugin = %id, "plugin sends a message for a user action");
                self.send_plugin_text(Snowflake(channel), content, false)
            }
            Out::React {
                id,
                channel,
                message,
                emoji,
            } => {
                let (c, m) = (Snowflake(channel), Snowflake(message));
                let e = Emoji::unicode(&emoji);
                let already = self
                    .chat
                    .message(c, m)
                    .is_some_and(|msg| msg.reactions.iter().any(|r| r.emoji == e && r.me));
                if self.plugins.manifest(&id).is_none() || already {
                    return Task::none();
                }
                self.react(c, m, e)
            }
            Out::Clipboard { id, text } => {
                if self.plugins.manifest(&id).is_none() {
                    return Task::none();
                }
                iced::clipboard::write(text)
            }
            Out::Composer { id, text } => {
                if self.plugins.manifest(&id).is_some() {
                    self.composer.push_str(&text);
                }
                iced::widget::operation::focus(super::actions::composer_id())
            }
            Out::Decorate {
                id,
                message,
                decorations,
            } => {
                if self.plugins.manifest(&id).is_some() {
                    self.plugins.decorations.set(&id, message, decorations);
                }
                Task::none()
            }
            Out::Http {
                id,
                request,
                req,
                grant,
            } => self.plugin_http(id, request, req, grant),
            Out::SettingSaved { id, key, value }
                if self
                    .plugins
                    .manifest(&id)
                    .and_then(|m| m.setting(&key))
                    .is_some_and(|s| s.kind.is_secret()) =>
            {
                // A plugin storing a secret (a token it obtained): keyring.
                let text = match value {
                    abi::SettingValue::Str(t) => t,
                    _ => return Task::none(),
                };
                self.store_plugin_secret(&id, &key, text)
            }
            Out::LookupUsers {
                id,
                request,
                req,
                grant,
            } => {
                let allowed = self
                    .plugins
                    .manifest(&id)
                    .is_some_and(|m| m.has(manifest::Permission::ReadMessages));
                if allowed {
                    let users = self.plugin_users(&req);
                    self.plugins.send(Job::Users {
                        id,
                        result: abi::UsersResult {
                            request_id: request,
                            guild_id: req.guild_id,
                            users,
                        },
                        grant,
                    });
                }
                Task::none()
            }
            Out::ClearDecorations { id } => {
                if self.plugins.manifest(&id).is_some() {
                    self.plugins.decorations.remove_plugin(&id);
                }
                Task::none()
            }
            Out::SettingSaved { id, key, value } => {
                self.plugins
                    .state
                    .plugins
                    .entry(id)
                    .or_default()
                    .settings
                    .insert(key, value);
                self.persist_plugins()
            }
        }
    }

    /// Shows the first transform notice whose plugin is not rate-limited.
    fn show_transform_notice(&mut self, notices: Vec<(String, String)>) {
        let now = super::now_ms();
        for (id, text) in notices {
            if self.plugins.manifest(&id).is_none() || !self.plugins.take_notice_slot(&id, now) {
                continue;
            }
            self.toast = Some(format!("{}: {text}", self.plugin_name(&id)));
            return;
        }
    }

    /// Sends `content` with the app's own send path. `with_reply`: keep
    /// the reply being composed (the user's own message); plugin sends
    /// never take it.
    fn send_plugin_text(
        &mut self,
        c: ChannelId,
        content: String,
        with_reply: bool,
    ) -> Task<Message> {
        if with_reply {
            return self.send_text(c, content);
        }
        let reply = self.reply.take();
        let t = self.send_text(c, content);
        self.reply = reply;
        t
    }

    fn plugin_http(
        &mut self,
        id: String,
        request: u64,
        mut req: abi::HttpRequest,
        grant: Option<Grant>,
    ) -> Task<Message> {
        let fail = |e: &str| {
            msg(PluginMsg::HttpDone {
                plugin: id.clone(),
                request,
                grant,
                response: Box::new(abi::HttpResponse {
                    error: Some(e.to_owned()),
                    ..Default::default()
                }),
            })
        };
        let Some(m) = self.plugins.manifest(&id).cloned() else {
            return Task::none();
        };
        // Checked again here: the network leaves from this side.
        let extra = self
            .plugins
            .state
            .plugins
            .get(&id)
            .map(|r| r.extra_hosts(&m))
            .unwrap_or_default();
        if hostcalls::check_http(&m, &extra, &mut req).is_err() {
            return Task::done(fail("host not allowed"));
        }
        if self.cfg.mock {
            return Task::done(fail("network is off in mock mode"));
        }
        let n = self.plugins.http_inflight.entry(id.clone()).or_default();
        if *n >= plugins::MAX_HTTP_INFLIGHT {
            return Task::done(fail("too many requests"));
        }
        *n += 1;
        let client = match &self.plugins.http {
            Some(c) => c.clone(),
            None => {
                // Its own client: no cookies, no Discord headers, no
                // redirects (a redirect could leave the allowlist).
                let c = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(HTTP_TIMEOUT)
                    .connect_timeout(Duration::from_secs(5))
                    .https_only(true)
                    .user_agent(concat!("Ferrocord-Plugin/", env!("CARGO_PKG_VERSION")))
                    .build();
                match c {
                    Ok(c) => {
                        self.plugins.http = Some(c.clone());
                        c
                    }
                    Err(_) => return Task::done(fail("no HTTP client")),
                }
            }
        };
        Task::perform(fetch(client, req), move |r| {
            msg(PluginMsg::HttpDone {
                plugin: id.clone(),
                request,
                grant,
                response: Box::new(r),
            })
        })
    }

    /// Screenshot screens: the example plugins as if installed (no wasm
    /// runs; the page only needs their manifests).
    pub(super) fn mock_plugin_screen(&mut self, screen: Option<crate::config::ScreenshotScreen>) {
        use crate::config::ScreenshotScreen as S;
        use crate::plugins::package::Found;
        use crate::plugins::{Decoration, DecorationKind};
        match screen {
            Some(S::Plugins | S::PluginPrompt | S::PluginsStore) => {
                let manifests = [
                    include_str!("../../examples/plugins/text-replacer/plugin.toml"),
                    include_str!("../../examples/plugins/word-highlighter/plugin.toml"),
                    include_str!("../../examples/plugins/quote-message/plugin.toml"),
                    MOCK_TRANSLATE,
                ];
                let mut scan = Scan::default();
                for t in manifests {
                    if let Ok(manifest) = Manifest::parse(t) {
                        scan.found.push(Found {
                            path: std::path::PathBuf::from(&manifest.id),
                            manifest,
                        });
                    }
                }
                if let Some(f) = scan.get("word-highlighter") {
                    self.plugins.state.enable(&f.manifest);
                }
                // A secret that is set and a host the user added.
                let r = self
                    .plugins
                    .state
                    .plugins
                    .entry("translate".into())
                    .or_default();
                r.secrets_set = vec!["api_key".into()];
                r.user_hosts = vec!["translate.example.org".into()];
                self.plugins.scan = Some(scan);
                self.plugins.dir = Some("~/.config/ferrocord/plugins".into());
                self.fill_plugin_drafts();
                self.settings_open = true;
                self.settings.category = Some(super::settings::Category::Plugins);
                if screen == Some(S::PluginPrompt) {
                    self.plugins.page.prompt = Some("translate".into());
                }
                if screen == Some(S::PluginsStore) {
                    self.plugins.page.tab = Tab::Browse;
                    self.plugins.page.catalog =
                        plugins::Catalog::Ready(Arc::new(catalog::mock_index()));
                }
            }
            Some(S::PluginDecorations) => {
                let Some(w) = self.open_channel().and_then(|c| self.chat.messages.get(&c)) else {
                    return;
                };
                let ids: Vec<u64> = w
                    .messages
                    .iter()
                    .rev()
                    .filter(|m| !m.content.is_empty())
                    .take(4)
                    .map(|m| m.id.0)
                    .collect();
                let d = |kind, text: &str, tip: Option<&str>| Decoration {
                    kind,
                    text: text.into(),
                    tooltip: tip.map(Into::into),
                };
                if let [c, b, a, ..] = ids[..] {
                    self.plugins.decorations.set(
                        "word-highlighter",
                        a,
                        vec![d(
                            DecorationKind::Highlight,
                            "rust",
                            Some("Matched by Word Highlighter"),
                        )],
                    );
                    self.plugins.decorations.set(
                        "translator",
                        b,
                        vec![d(
                            DecorationKind::Line,
                            "Translated from Spanish: see you tomorrow at the meetup",
                            None,
                        )],
                    );
                    self.plugins.decorations.set(
                        "read-time",
                        c,
                        vec![d(
                            DecorationKind::Badge,
                            "1 min read",
                            Some("Estimated reading time"),
                        )],
                    );
                }
            }
            _ => {}
        }
    }

    // -- hook points ----------------------------------------------------------

    /// Before a composer send: runs a plugin `/command` or the outgoing
    /// transform. `Some`: the plugins took over (the composer is cleared).
    pub(super) fn plugin_intercept_send(
        &mut self,
        c: ChannelId,
        content: &str,
    ) -> Option<Task<Message>> {
        if !self.plugins.is_running() {
            return None;
        }
        if let Some(rest) = content.strip_prefix('/') {
            let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            if let Some(m) = self.plugins.command(name).cloned() {
                self.composer.clear();
                let guild = self.chat.channels.get(&c).and_then(|ch| ch.guild_id);
                let grant = self.plugins.grant(c.0, guild.map(|g| g.0), None);
                self.plugins.send(Job::Command {
                    id: m.id.clone(),
                    input: abi::CommandInput {
                        name: name.to_owned(),
                        args: args.trim().to_owned(),
                        channel_id: c.0,
                        guild_id: guild.map(|g| g.0),
                    },
                    grant,
                });
                return Some(Task::none());
            }
        }
        if !self.plugins.has_transform() || self.plugins.pending_transform.is_some() {
            return None;
        }
        let ticket = self.plugins.next_ticket();
        self.plugins.pending_transform = Some(plugins::PendingTransform {
            ticket,
            channel: c.0,
            content: content.to_owned(),
        });
        self.plugins.send(Job::Transform {
            ticket,
            input: abi::TransformInput {
                channel_id: c.0,
                text: content.to_owned(),
            },
        });
        self.composer.clear();
        Some(Task::perform(
            async { tokio::time::sleep(TRANSFORM_TIMEOUT).await },
            move |()| msg(PluginMsg::TransformTimeout(ticket)),
        ))
    }

    /// What a `message_update` event carries from the app's copy of the
    /// message: read before the update is applied (the old text is gone
    /// afterwards). `None` unless a plugin listens.
    pub(super) fn plugin_update_before(&self, ev: &Event) -> Option<UpdateBefore> {
        let Event::MessageUpdate(p) = ev else {
            return None;
        };
        if !self.plugins.is_running() || !self.plugins.wants("message_update") {
            return None;
        }
        let m = self.chat.message(p.channel_id, p.id)?;
        Some(UpdateBefore {
            old_content: m.content.clone(),
            author_id: m.author.id.0,
            author_name: self.chat.author_name(m.guild_id, m).to_owned(),
            mine: Some(m.author.id) == self.chat.me_id(),
        })
    }

    /// Gateway events observers may see. `before`: from
    /// [`Self::plugin_update_before`].
    pub(super) fn plugin_observe(&mut self, ev: &Event, before: Option<UpdateBefore>) {
        if matches!(ev, Event::Ready(_)) {
            // Kept even with no plugin running, for plugins started later.
            let me = self.chat.me.as_ref().map(|u| abi::SelfUser {
                id: u.id.0,
                name: u.display_name().to_owned(),
            });
            self.plugins.set_self(me);
        }
        if !self.plugins.is_running() {
            return;
        }
        let e = match ev {
            Event::MessageCreate(m) if self.plugins.wants("message_create") => {
                abi::Event::MessageCreate {
                    message: message_info(m, self.chat.me_id()),
                }
            }
            Event::MessageUpdate(p) => {
                let before = before.unwrap_or_default();
                let known = before.author_id != 0;
                abi::Event::MessageUpdate {
                    id: p.id.0,
                    channel_id: p.channel_id.0,
                    content: p.content.clone(),
                    old_content: known.then_some(before.old_content),
                    author_id: known.then_some(before.author_id),
                    author_name: known.then_some(before.author_name),
                    guild_id: self
                        .chat
                        .channels
                        .get(&p.channel_id)
                        .and_then(|c| c.guild_id)
                        .map(|g| g.0),
                    mine: before.mine,
                }
            }
            Event::MessageDelete { channel_id, id } => abi::Event::MessageDelete {
                id: id.0,
                channel_id: channel_id.0,
            },
            Event::PresenceUpdate {
                user_id, status, ..
            } => abi::Event::Presence {
                user_id: user_id.0,
                status: plugins::presence_name(*status).into(),
            },
            _ => return,
        };
        self.plugins.observe(e);
    }

    /// The open channel changed (or a plugin just started): tell observers
    /// and hand them the messages already on screen.
    pub(super) fn plugin_channel_switch(&mut self) {
        if !self.plugins.is_running() {
            return;
        }
        let c = self.open_channel();
        let guild = match self.view {
            View::Guild { guild, .. } => Some(guild.0),
            View::Home(_) => None,
        };
        self.plugins.observe(abi::Event::ChannelSwitch {
            channel_id: c.map(|c| c.0),
            guild_id: guild,
        });
        if let Some(c) = c {
            self.plugin_history(c);
        }
    }

    /// The newest loaded messages of `c` (after a history page arrived):
    /// re-applies persisted decorations and tells `history` observers.
    pub(super) fn plugin_history(&mut self, c: ChannelId) {
        if !self.plugins.is_running() {
            return;
        }
        let Some(w) = self.chat.messages.get(&c) else {
            return;
        };
        if self.plugins.decorates() {
            let ids: Vec<u64> = w
                .messages
                .iter()
                .rev()
                .filter(|m| !m.pending)
                .take(crate::plugins::worker::MAX_RESTORE)
                .map(|m| m.id.0)
                .collect();
            self.plugins.restore(ids);
        }
        if !self.plugins.wants("history") {
            return;
        }
        let me = self.chat.me_id();
        let skip = w.messages.len().saturating_sub(HISTORY_EVENT_MAX);
        let messages: Vec<_> = w
            .messages
            .iter()
            .skip(skip)
            .filter(|m| !m.pending)
            .map(|m| message_info(m, me))
            .collect();
        if !messages.is_empty() {
            self.plugins.observe(abi::Event::History {
                channel_id: c.0,
                messages,
            });
        }
    }
}

/// A plugin with a secret setting and user-added hosts, for the Plugins
/// screenshots only (no module is loaded).
const MOCK_TRANSLATE: &str = r#"
id = "translate"
name = "Translate"
version = "0.2.0"
author = "Ferrocord community"
description = "Translates messages with a LibreTranslate-compatible server."
api_version = 1
permissions = ["network", "decorations", "composer"]
network_hosts = ["libretranslate.com"]
user_network_hosts = true

[[settings]]
key = "api_key"
type = "secret"
label = "API key"
description = "Kept in the system keyring."

[[actions]]
id = "translate"
label = "Translate"
when = ["has_content"]
"#;

/// The app's copy of an edited message, before the edit.
#[derive(Default)]
pub(super) struct UpdateBefore {
    old_content: String,
    author_id: u64,
    author_name: String,
    mine: bool,
}

/// Fetches the catalog: the cache (read on a detached thread) revalidated
/// with its ETag; a fresh body replaces the cache. Falls back to the cache
/// when the network fails.
async fn fetch_catalog(
    source: catalog::Source,
    cache_dir: Option<std::path::PathBuf>,
    known: Option<String>,
) -> (Result<Arc<Index>, String>, Option<String>) {
    let url = source.url.clone();
    let cached = match cache_dir.clone() {
        Some(d) => install::detached("ferrocord-plugin-cache", move || {
            catalog::read_cache(&d, &url)
        })
        .await
        .flatten(),
        None => None,
    };
    let etag = cached
        .as_ref()
        .and_then(|c| c.etag.clone())
        .or(known.filter(|_| cached.is_some()));
    let from_cache = |c: &Option<catalog::Cached>| {
        c.as_ref()
            .map(|c| catalog::parse(c.body.as_bytes(), &source))
    };
    match catalog::fetch_index(&source, etag.as_deref()).await {
        Ok(catalog::Fetched::NotModified) => match from_cache(&cached) {
            Some(r) => (r.map(Arc::new), etag),
            None => (Err("the plugin index cache is missing".into()), None),
        },
        Ok(catalog::Fetched::Fresh { body, etag }) => {
            let parsed = catalog::parse(&body, &source);
            if parsed.is_ok()
                && let (Some(d), Ok(body)) = (cache_dir, String::from_utf8(body))
            {
                let c = catalog::Cached {
                    etag: etag.clone(),
                    body,
                    url: source.url.clone(),
                };
                // Fire and forget: a lost cache write only costs a refetch.
                drop(install::detached("ferrocord-plugin-cache", move || {
                    catalog::write_cache(&d, &c)
                }));
            }
            (parsed.map(Arc::new), etag)
        }
        Err(e) => match from_cache(&cached) {
            Some(Ok(i)) => (Ok(Arc::new(i)), etag),
            _ => (Err(e), None),
        },
    }
}

/// Downloads a catalog package, checks its SHA-256 against the index, then
/// installs it like a picked file (expecting the entry's id).
pub async fn install_from_catalog(
    source: catalog::Source,
    entry: catalog::Entry,
    dir: std::path::PathBuf,
) -> Result<Installed, String> {
    let bytes = catalog::download(&source, &entry).await?;
    install::detached("ferrocord-plugin-install", move || {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tmp = dir.join(format!(
            "{}{:016x}.ferroplug",
            install::DOWNLOAD_PREFIX,
            fastrand::u64(..)
        ));
        std::fs::write(&tmp, &bytes).map_err(|e| e.to_string())?;
        let r = install::install(&dir, &tmp, Some(&entry.id));
        let _ = std::fs::remove_file(&tmp);
        r
    })
    .await
    .unwrap_or_else(|| Err("crashed".into()))
}

/// Performs a plugin's HTTP request (already allowlist-checked), reading
/// at most [`MAX_HTTP_RESPONSE`] bytes.
async fn fetch(client: reqwest::Client, req: abi::HttpRequest) -> abi::HttpResponse {
    let fail = |e: &str| abi::HttpResponse {
        error: Some(e.to_owned()),
        ..Default::default()
    };
    let method = if req.method == "POST" {
        reqwest::Method::POST
    } else {
        reqwest::Method::GET
    };
    let mut b = client.request(method, &req.url);
    for (k, v) in &req.headers {
        b = b.header(k, v);
    }
    if !req.body.is_empty() {
        b = b.body(req.body);
    }
    let resp = match b.send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return fail("timed out"),
        Err(_) => return fail("request failed"),
    };
    let status = resp.status().as_u16();
    if resp
        .content_length()
        .is_some_and(|l| l > MAX_HTTP_RESPONSE as u64)
    {
        return fail("response too large");
    }
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            return fail("connection lost");
        };
        if body.len() + chunk.len() > MAX_HTTP_RESPONSE {
            return fail("response too large");
        }
        body.extend_from_slice(&chunk);
    }
    abi::HttpResponse {
        request_id: 0,
        status,
        body,
        error: None,
    }
}
