//! End to end for the plugin host additions (own user id, user lookups,
//! richer `message_update`, secret settings, user-added hosts, persisted
//! decorations, conditional menu actions, transform notices, untrimmed
//! composer text): the real `App` in mock mode, the real plugin thread and
//! a tiny plugin written in WebAssembly text. No network, no real account.
//!
//! The plugin records every hook input it gets in its private store
//! (`h<hook>`), so the test reads exactly what the host handed it.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferrocord::app::plugins::PluginMsg;
use ferrocord::app::{App, Message, Ui};
use ferrocord::auth::secrets::{MemoryStore, Secret, SecretStore, plugin_secret_key};
use ferrocord::config::Config;
use ferrocord::mock;
use ferrocord::net::Event;
use ferrocord::net::model::{MessagePatch, Snowflake};
use ferrocord::plugins::abi::{
    self, Decoration, DecorationKind, HttpRequest, LoadInfo, SelfUser, SettingChanged, TextReq,
    UserLookupReq, UsersResult, hook, op,
};
use ferrocord::plugins::hostcalls::Out;
use ferrocord::plugins::kv::Kv;
use ferrocord::plugins::{Plugins, package};
use futures::channel::mpsc;

const ID: &str = "gaps";

fn escape(b: &[u8]) -> String {
    b.iter().map(|x| format!("\\{x:02x}")).collect()
}

/// Constant payloads laid out from offset 16: (offset, len) of each.
struct Data {
    bytes: Vec<u8>,
}

impl Data {
    fn add(&mut self, b: &[u8]) -> (usize, usize) {
        let at = 16 + self.bytes.len();
        self.bytes.extend_from_slice(b);
        (at, b.len())
    }
}

/// The test plugin. `decorate_id`: the message its menu action decorates
/// (persistently).
fn module(decorate_id: u64) -> Vec<u8> {
    let mut d = Data { bytes: Vec::new() };
    let lookup = d.add(
        &abi::encode(&UserLookupReq {
            user_ids: vec![2, 1, 999_999],
            guild_id: None,
        })
        .unwrap(),
    );
    let insert = d.add(
        &abi::encode(&TextReq {
            text: " 42 ".into(),
        })
        .unwrap(),
    );
    let users = d.add(
        &abi::encode(&TextReq {
            text: "users".into(),
        })
        .unwrap(),
    );
    let fetch = d.add(
        &abi::encode(&HttpRequest {
            method: "GET".into(),
            url: "https://tr.example.org/x".into(),
            ..Default::default()
        })
        .unwrap(),
    );
    let transformed = d.add(
        &abi::encode(&abi::TransformOutput {
            text: None,
            notice: Some("2 links cleaned".into()),
        })
        .unwrap(),
    );
    let decorate = d.add(
        &abi::encode(&abi::DecorateReq {
            message_id: decorate_id,
            persist: true,
            decorations: vec![Decoration {
                kind: DecorationKind::Line,
                text: "remembered".into(),
                tooltip: Some("kept across restarts".into()),
            }],
        })
        .unwrap(),
    );
    let call = |op: i32, (at, len): (usize, usize)| {
        format!("(call $hc (i32.const {op}) (i32.const {at}) (i32.const {len}))")
    };
    let src = format!(
        r#"(module
  (import "ferrocord" "host_call" (func $hc (param i32 i32 i32) (result i32)))
  (import "ferrocord" "host_take" (func $ht (param i32 i32) (result i32)))
  (memory (export "memory") 4)
  (global $bump (mut i32) (i32.const 8192))
  (data (i32.const 16) "{data}")
  (func (export "fc_abi_version") (result i32) (i32.const 1))
  (func (export "fc_alloc") (param $n i32) (result i32) (local $p i32)
    (local.set $p (global.get $bump))
    (global.set $bump (i32.add (global.get $bump) (local.get $n)))
    (local.get $p))
  ;; kv_set("h" + $k, bytes at $p..$p+$l)
  (func $save (param $k i32) (param $p i32) (param $l i32) (local $b i32)
    (local.set $b (i32.const 131072))
    (i32.store8 (local.get $b) (i32.const 0x82))
    (i32.store8 offset=1 (local.get $b) (i32.const 0xa3))
    (i32.store8 offset=2 (local.get $b) (i32.const 0x6b))
    (i32.store8 offset=3 (local.get $b) (i32.const 0x65))
    (i32.store8 offset=4 (local.get $b) (i32.const 0x79))
    (i32.store8 offset=5 (local.get $b) (i32.const 0xa2))
    (i32.store8 offset=6 (local.get $b) (i32.const 0x68))
    (i32.store8 offset=7 (local.get $b) (local.get $k))
    (i32.store8 offset=8 (local.get $b) (i32.const 0xa5))
    (i32.store8 offset=9 (local.get $b) (i32.const 0x76))
    (i32.store8 offset=10 (local.get $b) (i32.const 0x61))
    (i32.store8 offset=11 (local.get $b) (i32.const 0x6c))
    (i32.store8 offset=12 (local.get $b) (i32.const 0x75))
    (i32.store8 offset=13 (local.get $b) (i32.const 0x65))
    (i32.store8 offset=14 (local.get $b) (i32.const 0xc6))
    (i32.store8 offset=15 (local.get $b) (i32.shr_u (local.get $l) (i32.const 24)))
    (i32.store8 offset=16 (local.get $b) (i32.shr_u (local.get $l) (i32.const 16)))
    (i32.store8 offset=17 (local.get $b) (i32.shr_u (local.get $l) (i32.const 8)))
    (i32.store8 offset=18 (local.get $b) (local.get $l))
    (memory.copy (i32.add (local.get $b) (i32.const 19)) (local.get $p) (local.get $l))
    (drop (call $hc (i32.const {kv_set}) (local.get $b) (i32.add (local.get $l) (i32.const 19)))))
  ;; Saves a host call's result (or its error code as one byte) under $k.
  (func $result (param $k i32) (param $n i32)
    (if (i32.lt_s (local.get $n) (i32.const 0))
      (then
        (i32.store8 (i32.const 196608) (local.get $n))
        (call $save (local.get $k) (i32.const 196608) (i32.const 1))
        (return)))
    (drop (call $ht (i32.const 196608) (local.get $n)))
    (call $save (local.get $k) (i32.const 196608) (local.get $n)))
  (func (export "fc_call") (param $h i32) (param $p i32) (param $l i32) (result i64)
    (call $save (i32.add (i32.const 0x30) (local.get $h)) (local.get $p) (local.get $l))
    (if (i32.eq (local.get $h) (i32.const {load}))
      (then (call $result (i32.const 0x73) (call $hc (i32.const {self_user}) (i32.const 0) (i32.const 0)))))
    (if (i32.eq (local.get $h) (i32.const {transform}))
      (then (return (i64.or (i64.shl (i64.const {t_at}) (i64.const 32)) (i64.const {t_len})))))
    (if (i32.eq (local.get $h) (i32.const {command}))
      (then
        (call $result (i32.const 0x6c) {lookup})
        (drop {insert})
        (call $result (i32.const 0x66) {fetch})))
    (if (i32.eq (local.get $h) (i32.const {users}))
      (then (drop {users_insert})))
    (if (i32.eq (local.get $h) (i32.const {action}))
      (then (drop {decorate})))
    (i64.const 0)))"#,
        data = escape(&d.bytes),
        kv_set = op::KV_SET,
        load = hook::LOAD,
        self_user = op::SELF_USER,
        transform = hook::TRANSFORM,
        t_at = transformed.0,
        t_len = transformed.1,
        command = hook::COMMAND,
        lookup = call(op::LOOKUP_USERS, lookup),
        insert = call(op::COMPOSER_INSERT, insert),
        fetch = call(op::HTTP_FETCH, fetch),
        users = hook::USERS,
        users_insert = call(op::COMPOSER_INSERT, users),
        action = hook::ACTION,
        decorate = call(op::DECORATE, decorate),
    );
    wat::parse_str(src).unwrap()
}

const MANIFEST: &str = r#"
id = "gaps"
name = "Gaps"
version = "1.0.0"
api_version = 1
permissions = ["read_messages", "storage", "decorations", "composer", "transform_outgoing", "network"]
user_network_hosts = true
events = ["message_update", "channel_switch"]

[[settings]]
key = "api_key"
type = "secret"
label = "API key"

[[commands]]
name = "gap"

[[actions]]
id = "decorate"
label = "Mine only"
when = ["mine"]

[[actions]]
id = "others"
label = "Others with links"
when = ["others", "has_links"]
"#;

struct Harness {
    app: App,
    rx: Option<mpsc::Receiver<Out>>,
    kv: std::path::PathBuf,
}

impl Harness {
    /// A fresh app on `dir` (plugins folder) with the store file `kv` and
    /// the secret store `secrets`.
    fn new(dir: &Path, kv: &Path, secrets: &MemoryStore) -> Self {
        let mut cfg = Config::for_tests();
        cfg.plugins_dir = Some(dir.to_path_buf());
        let mut app = App::boot(cfg).0;
        // Mock mode keeps the store in memory; give it a file to inspect.
        app.plugins = Plugins::new(Some(dir.to_path_buf()), Some(kv.to_path_buf()), false);
        app.plugins.secrets = Some(Arc::new(secrets.clone()));
        let scan = package::scan(dir);
        assert_eq!(scan.found.len(), 1, "{:?}", scan.broken);
        let _ = app.update(Message::Plugin(PluginMsg::Scanned {
            state: None,
            scan: Box::new(scan),
            boot: false,
            reload: false,
        }));
        Self {
            app,
            rx: None,
            kv: kv.to_path_buf(),
        }
    }

    fn enable(&mut self) {
        let _ = self
            .app
            .update(Message::Plugin(PluginMsg::Toggle(ID.into())));
        let _ = self.app.update(Message::Plugin(PluginMsg::ConfirmEnable));
        self.rx = self
            .app
            .plugins
            .receiver()
            .and_then(|r| r.lock().unwrap().take());
        self.pump(|a| a.plugins.manifest(ID).is_some());
    }

    fn pump(&mut self, done: impl Fn(&App) -> bool) {
        let t = Instant::now();
        loop {
            if let Some(rx) = self.rx.as_mut() {
                while let Ok(o) = rx.try_recv() {
                    let _ = self
                        .app
                        .update(Message::Plugin(PluginMsg::Out(Box::new(o))));
                }
            }
            if done(&self.app) {
                return;
            }
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "timed out (toast: {:?}, running: {:?})",
                self.app.toast,
                self.app
                    .plugins
                    .active()
                    .iter()
                    .map(|m| &m.id)
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// What the plugin recorded under `key` (another connection to the
    /// store file, as a second process would see it).
    fn recorded(&self, key: &str) -> Option<Vec<u8>> {
        Kv::new(Some(self.kv.clone()))
            .get(ID, &format!("h{key}"))
            .unwrap()
    }

    fn wait_recorded(&mut self, key: &str, pred: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let kv = self.kv.clone();
        self.pump(|_| {
            Kv::new(Some(kv.clone()))
                .get(ID, &format!("h{key}"))
                .unwrap()
                .is_some_and(|v| pred(&v))
        });
        self.recorded(key).unwrap()
    }

    fn clear_recorded(&self, key: &str) {
        Kv::new(Some(self.kv.clone()))
            .delete(ID, &format!("h{key}"))
            .unwrap();
    }

    fn type_and_send(&mut self, s: &str) {
        let _ = self.app.update(Message::Ui(Ui::ComposerChanged(s.into())));
        let _ = self.app.update(Message::Ui(Ui::Send));
    }
}

fn install(decorate_id: u64) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("plugins").join(ID);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join("plugin.toml"), MANIFEST).unwrap();
    std::fs::write(p.join("plugin.wasm"), module(decorate_id)).unwrap();
    dir
}

#[test]
fn sdk_gaps_end_to_end() {
    let me = mock::ready().me.unwrap();
    let target = Snowflake(9_100_000_000_000_001);
    let root = install(target.0);
    let dir = root.path().join("plugins");
    let kv = root.path().join("plugins.sqlite3");
    let secrets = MemoryStore::new();
    secrets
        .set(&plugin_secret_key(ID, "api_key"), &Secret::new("s3cret"))
        .unwrap();

    let mut h = Harness::new(&dir, &kv, &secrets);
    // READY through the real path: the host learns who is logged in.
    let _ = h
        .app
        .update(Message::Net(Event::Ready(Box::new(mock::ready()))));
    h.enable();

    // 1. Own user id in LoadInfo and through `self_user`; 4. the secret is
    // read from the keyring store on the plugin thread.
    let load: LoadInfo = abi::decode(&h.wait_recorded("1", |_| true)).unwrap();
    assert_eq!(load.self_user_id, Some(me.id.0));
    assert_eq!(
        load.settings["api_key"],
        abi::SettingValue::Str("s3cret".into())
    );
    let s: Option<SelfUser> = abi::decode(&h.wait_recorded("s", |_| true)).unwrap();
    assert_eq!(s.map(|u| u.id), Some(me.id.0));

    // 8. Conditional menu actions.
    let c = h.app.open_channel().unwrap();
    let mine = mock::text_message(c, target, me.clone(), "my words");
    let theirs = Snowflake(9_100_000_000_000_002);
    let other = mock::text_message(c, theirs, mock::user(2), "see https://example.com");
    for m in [mine, other] {
        let _ = h
            .app
            .update(Message::Net(Event::MessageCreate(Box::new(m))));
    }
    let labels = |id| -> Vec<String> {
        ferrocord::ui::plugins::menu_entries(&h.app, id)
            .into_iter()
            .map(|(l, _)| l)
            .collect()
    };
    assert_eq!(labels(target), ["Mine only"]);
    assert_eq!(labels(theirs), ["Others with links"]);

    // 3. message_update carries the old text and the author.
    let _ = h
        .app
        .update(Message::Net(Event::MessageUpdate(Box::new(MessagePatch {
            id: theirs,
            channel_id: c,
            content: Some("edited".into()),
            embeds: None,
            attachments: None,
            flags: None,
            edited: true,
            ..Default::default()
        }))));
    let ev: abi::Event = abi::decode(&h.wait_recorded("3", |b| {
        abi::decode::<abi::Event>(b).is_ok_and(|e| e.name() == "message_update")
    }))
    .unwrap();
    match ev {
        abi::Event::MessageUpdate {
            content,
            old_content,
            author_id,
            author_name,
            mine,
            ..
        } => {
            assert_eq!(content.as_deref(), Some("edited"));
            assert_eq!(old_content.as_deref(), Some("see https://example.com"));
            assert_eq!(author_id, Some(2));
            assert!(author_name.is_some_and(|n| !n.is_empty()));
            assert!(!mine);
        }
        e => panic!("{e:?}"),
    }

    // 2. + 10. A command: user lookup (answered with the grant, so the
    // answer may insert), composer text kept with its spaces. 5. Before a
    // host is added, the fetch is refused.
    h.type_and_send("/gap");
    h.pump(|a| a.composer.text().contains("users"));
    assert_eq!(h.app.composer.text(), " 42 users");
    let users: UsersResult = abi::decode(&h.wait_recorded("9", |_| true)).unwrap();
    let ids: Vec<u64> = users.users.iter().map(|u| u.id).collect();
    assert_eq!(ids, [1, 2], "unknown ids are left out");
    assert!(users.users.iter().all(|u| !u.name.is_empty()));
    assert_eq!(
        h.wait_recorded("f", |_| true),
        [abi::err::HOST_NOT_ALLOWED as u8]
    );

    // 5. The user adds a host: invalid ones are refused, a valid one is
    // normalised, and the plugin may now reach it (the host call returns
    // a request id instead of HOST_NOT_ALLOWED).
    let edit_host = |h: &mut Harness, s: &str| {
        let _ = h
            .app
            .update(Message::Plugin(PluginMsg::EditHost(ID.into(), s.into())));
        let _ = h.app.update(Message::Plugin(PluginMsg::AddHost(ID.into())));
    };
    edit_host(&mut h, "http://192.168.1.10/");
    assert!(h.app.plugins.page.notice.as_ref().is_some_and(|n| n.0));
    edit_host(&mut h, " https://Tr.Example.org/path ");
    assert_eq!(
        h.app.plugins.state.plugins[ID].user_hosts,
        ["tr.example.org"]
    );
    h.clear_recorded("f");
    h.app.composer.clear();
    h.type_and_send("/gap");
    let id = h.wait_recorded("f", |_| true);
    assert_eq!(
        abi::decode::<u64>(&id).unwrap(),
        3,
        "lookups and fetches share the id counter"
    );
    // (The app's answer, "network is off in mock mode", comes back
    // through a `Task`, which this harness does not run.)

    // 9. Transform notice, rate-limited.
    h.app.toast = None;
    h.type_and_send("hello");
    h.pump(|a| a.plugins.pending_transform.is_none());
    assert_eq!(h.app.toast.as_deref(), Some("Gaps: 2 links cleaned"));
    h.app.toast = None;
    h.type_and_send("again");
    h.pump(|a| a.plugins.pending_transform.is_none());
    assert_eq!(h.app.toast, None, "a second notice within 5 s is dropped");

    // 4. Saving a secret from the Plugins page: keyring, not state.json.
    let _ = h.app.update(Message::Plugin(PluginMsg::EditSecret(
        ID.into(),
        "api_key".into(),
        "n3w-secret".into(),
    )));
    let _ = h.app.update(Message::Plugin(PluginMsg::SaveSecret(
        ID.into(),
        "api_key".into(),
    )));
    let changed: SettingChanged = abi::decode(&h.wait_recorded("7", |_| true)).unwrap();
    assert_eq!(changed.value, abi::SettingValue::Str("n3w-secret".into()));
    let t = Instant::now();
    while secrets
        .get(&plugin_secret_key(ID, "api_key"))
        .unwrap()
        .map(|s| s.expose().to_owned())
        != Some("n3w-secret".into())
    {
        assert!(t.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    let json = serde_json::to_string(&h.app.plugins.state).unwrap();
    assert!(!json.contains("n3w-secret") && !json.contains("s3cret"));
    assert_eq!(h.app.plugins.state.plugins[ID].secrets_set, ["api_key"]);
    assert!(
        !h.app.plugins.state.plugins[ID]
            .settings
            .contains_key("api_key")
    );

    // 6. + 7. A persistent decoration (a line with a tooltip) ...
    let _ = h.app.update(Message::Plugin(PluginMsg::Action {
        plugin: ID.into(),
        action: "decorate".into(),
        message: target,
    }));
    h.pump(|a| !a.plugins.decorations.get(target.0).is_empty());
    let d = &h.app.plugins.decorations.get(target.0)[0].1;
    assert_eq!(d.tooltip.as_deref(), Some("kept across restarts"));
    let state = h.app.plugins.state.clone();
    drop(h);

    // ... comes back after a restart without the plugin decorating again.
    let mut h = Harness::new(&dir, &kv, &secrets);
    h.app.plugins.state = state;
    let mine = mock::text_message(c, target, me.clone(), "my words");
    let _ = h
        .app
        .update(Message::Net(Event::MessageCreate(Box::new(mine))));
    // Restarted plugins start from the saved state: turn it on again.
    h.app.plugins.state.plugins.get_mut(ID).unwrap().enabled = false;
    h.enable();
    h.pump(|a| !a.plugins.decorations.get(target.0).is_empty());
    assert_eq!(
        h.app.plugins.decorations.get(target.0)[0].1.text,
        "remembered"
    );
    assert_eq!(Kv::new(Some(kv.clone())).decoration_count(ID).unwrap(), 1);

    // Disabling forgets them (on screen and in the store file).
    let _ = h.app.update(Message::Plugin(PluginMsg::Toggle(ID.into())));
    assert!(h.app.plugins.decorations.get(target.0).is_empty());
    let t = Instant::now();
    while Kv::new(Some(kv.clone())).decoration_count(ID).unwrap() != 0 {
        assert!(t.elapsed() < Duration::from_secs(5), "not forgotten");
        std::thread::sleep(Duration::from_millis(5));
    }
    // User hosts and the secret marker survive disabling, like settings.
    let r = &h.app.plugins.state.plugins[ID];
    assert_eq!(r.user_hosts, ["tr.example.org"]);
    assert_eq!(r.secrets_set, ["api_key"]);
}
