//! The community plugin catalog against a local HTTP server: the index with
//! ETag revalidation, a package download checked against the index's
//! SHA-256, then the real install path. Plus the Browse tab in mock mode
//! (built-in index, no network, installs refused).

use std::collections::HashMap;
use std::io::Write;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

use ferrocord::app::plugins::{PluginMsg, install_from_catalog};
use ferrocord::app::{App, Message};
use ferrocord::config::Config;
use ferrocord::plugins::catalog::{self, Fetched, Source};
use ferrocord::plugins::{Catalog, PendingInstall, Tab, package, state};

type Seen = Arc<Mutex<Vec<(String, HashMap<String, String>)>>>;

/// One request per connection. `/index.json` answers 304 to
/// `If-None-Match: "v1"`.
async fn server(routes: HashMap<String, Vec<u8>>) -> (SocketAddr, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Seen = Arc::default();
    let seen2 = seen.clone();
    let routes = Arc::new(routes);
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            let routes = routes.clone();
            let seen = seen2.clone();
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut line = String::new();
                if r.read_line(&mut line).await.unwrap_or(0) == 0 {
                    return;
                }
                let path = line.split_whitespace().nth(1).unwrap_or("").to_owned();
                let mut headers = HashMap::new();
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).await.unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
                    }
                }
                seen.lock().unwrap().push((path.clone(), headers.clone()));
                let (status, body, extra) = if path == "/index.json"
                    && headers.get("if-none-match").map(String::as_str) == Some("\"v1\"")
                {
                    (304, vec![], String::new())
                } else {
                    match routes.get(&path) {
                        Some(b) if path == "/index.json" => {
                            (200, b.clone(), "etag: \"v1\"\r\n".to_owned())
                        }
                        Some(b) => (200, b.clone(), String::new()),
                        None => (404, b"nope".to_vec(), String::new()),
                    }
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n{extra}\r\n",
                    body.len()
                );
                let _ = w.write_all(head.as_bytes()).await;
                let _ = w.write_all(&body).await;
                let _ = w.shutdown().await;
            });
        }
    });
    (addr, seen)
}

const TOML: &str = "id = \"demo\"\nname = \"Demo\"\nversion = \"1.2.0\"\nauthor = \"someone\"\n\
api_version = 1\npermissions = [\"storage\"]\n";

fn wasm() -> Vec<u8> {
    wat::parse_str(
        r#"(module
  (memory (export "memory") 1)
  (func (export "fc_abi_version") (result i32) (i32.const 1))
  (func (export "fc_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "fc_call") (param i32 i32 i32) (result i64) (i64.const 0)))"#,
    )
    .unwrap()
}

fn package_bytes() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        z.start_file("plugin.toml", o).unwrap();
        z.write_all(TOML.as_bytes()).unwrap();
        z.start_file("plugin.wasm", o).unwrap();
        z.write_all(&wasm()).unwrap();
        z.finish().unwrap();
    }
    buf.into_inner()
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Serves an index listing `demo` (and `bad`, whose checksum is wrong) and
/// both packages.
async fn catalog_server() -> (Source, Seen) {
    let pkg = package_bytes();
    // The index needs the address, so bind a package server first.
    let mut files = HashMap::new();
    files.insert("/dl/demo.ferroplug".to_owned(), pkg.clone());
    files.insert("/dl/bad.ferroplug".to_owned(), pkg.clone());
    let (dl, _) = server(files).await;
    let entry = |id: &str, sha: String| {
        serde_json::json!({
            "id": id, "name": "Demo", "version": "1.2.0", "author": "someone",
            "description": "A demo.", "api_version": 1, "permissions": ["storage"],
            "homepage": "https://github.com/someone/demo",
            "download_url": format!("http://{dl}/dl/{id}.ferroplug"),
            "sha256": sha, "reviewed_by": "a future field",
        })
    };
    let index = serde_json::json!({
        "schema": 1,
        "plugins": [
            entry("demo", hex(&Sha256::digest(&pkg))),
            entry("bad", hex(&Sha256::digest(b"something else"))),
        ]
    });
    let mut routes = HashMap::new();
    routes.insert("/index.json".to_owned(), index.to_string().into_bytes());
    let (addr, seen) = server(routes).await;
    let source = Source::resolve(Some(&format!("http://{addr}/index.json")));
    assert!(source.loopback);
    (source, seen)
}

#[tokio::test]
async fn index_is_revalidated_with_its_etag() {
    let (source, seen) = catalog_server().await;
    let Fetched::Fresh { body, etag } = catalog::fetch_index(&source, None).await.unwrap() else {
        panic!("expected a body");
    };
    assert_eq!(etag.as_deref(), Some("\"v1\""));
    let index = catalog::parse(&body, &source).unwrap();
    assert_eq!(index.entries.len(), 2);
    assert_eq!(
        catalog::fetch_index(&source, etag.as_deref())
            .await
            .unwrap(),
        Fetched::NotModified
    );
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(
        seen[1].1.get("if-none-match").map(String::as_str),
        Some("\"v1\"")
    );
    // No account data travels with the request.
    assert!(
        seen.iter()
            .all(|(_, h)| !h.contains_key("authorization") && !h.contains_key("cookie"))
    );
}

#[tokio::test]
async fn install_from_the_catalog_verifies_and_installs() {
    let (source, _) = catalog_server().await;
    let Fetched::Fresh { body, .. } = catalog::fetch_index(&source, None).await.unwrap() else {
        panic!("expected a body");
    };
    let index = catalog::parse(&body, &source).unwrap();
    let plugins = tempfile::tempdir().unwrap();

    // Checksum mismatch: nothing is installed.
    let bad = index.get("bad").unwrap().clone();
    let e = install_from_catalog(source.clone(), bad, plugins.path().to_path_buf())
        .await
        .unwrap_err();
    assert!(e.contains("checksum"), "{e}");
    assert_eq!(std::fs::read_dir(plugins.path()).unwrap().count(), 0);

    // The package's id must be the entry's.
    let mut renamed = index.get("demo").unwrap().clone();
    renamed.id = "other".into();
    assert!(
        install_from_catalog(source.clone(), renamed, plugins.path().to_path_buf())
            .await
            .is_err()
    );
    assert_eq!(std::fs::read_dir(plugins.path()).unwrap().count(), 0);

    // The real one: installed, disabled, no download left behind.
    let demo = index.get("demo").unwrap().clone();
    let done = install_from_catalog(source, demo, plugins.path().to_path_buf())
        .await
        .unwrap();
    assert_eq!(done.manifest.id, "demo");
    let names: Vec<String> = std::fs::read_dir(plugins.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["demo"]);
    assert!(package::scan(plugins.path()).get("demo").is_some());
    assert!(!state::State::load(plugins.path()).is_enabled("demo"));
}

#[tokio::test]
async fn downloads_outside_github_are_refused() {
    let (loopback, _) = catalog_server().await;
    let Fetched::Fresh { body, .. } = catalog::fetch_index(&loopback, None).await.unwrap() else {
        panic!("expected a body");
    };
    // The same index read as if it came from the real (non-loopback) URL:
    // loopback download links are dropped from it.
    let real = Source::resolve(None);
    assert!(catalog::parse(&body, &real).unwrap().entries.is_empty());
    // And a hand-made entry pointing elsewhere is refused before any request.
    let mut e = catalog::parse(&body, &loopback).unwrap().entries[0].clone();
    e.download_url = "https://evil.example/demo.ferroplug".into();
    assert!(catalog::download(&real, &e).await.is_err());
}

#[test]
fn browse_tab_in_mock_mode_uses_the_builtin_index() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::for_tests();
    cfg.plugins_dir = Some(dir.path().to_path_buf());
    let (mut app, _) = App::boot(cfg);
    assert!(matches!(app.plugins.page.catalog, Catalog::Idle));
    let _ = app.update(Message::Plugin(PluginMsg::Tab(Tab::Browse)));
    let Catalog::Ready(index) = &app.plugins.page.catalog else {
        panic!("the mock catalog did not load");
    };
    assert!(index.get("word-highlighter").is_some());
    // Install shows the permissions first, then mock mode refuses it.
    let _ = app.update(Message::Plugin(PluginMsg::Get("word-highlighter".into())));
    assert!(matches!(
        app.plugins.page.install,
        Some(PendingInstall::Catalog(_))
    ));
    let _ = app.update(Message::Plugin(PluginMsg::ConfirmInstall));
    assert!(app.plugins.page.install.is_none());
    assert!(app.plugins.page.busy.is_none());
    assert!(matches!(app.plugins.page.notice, Some((true, _))));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert!(!app.plugins.is_running());
}

/// A real community package (FixEmbeds 1.0.0 by Dasemu, MIT; its LICENSE is
/// inside the package) served by a local mock, with the catalog's real
/// checksum and size: it installs through the same path as the app.
#[tokio::test]
async fn a_real_community_package_installs() {
    let pkg = include_bytes!("fixtures/plugins/fixembeds-1.0.0.ferroplug").to_vec();
    let sha = "b73e5c17f822d7a5b3f4b97acd30fbaa594e78c58274a22b01657823ff3ca046";
    assert_eq!(hex(&Sha256::digest(&pkg)), sha);
    let mut files = HashMap::new();
    files.insert("/dl/fixembeds-1.0.0.ferroplug".to_owned(), pkg.clone());
    let (dl, _) = server(files).await;
    let index = serde_json::json!({"schema": 1, "plugins": [{
        "id": "fixembeds", "name": "FixEmbeds", "version": "1.0.0", "author": "Dasemu",
        "description": "Rewrites X/Twitter, Instagram, TikTok, Reddit, Bluesky and Pixiv links to embed-fixing mirrors before you send them.",
        "api_version": 1, "permissions": ["transform_outgoing", "clipboard"], "network_hosts": [],
        "homepage": "https://github.com/Dasemu/ferrocord-plugin-fixembeds",
        "license": "MIT",
        "download_url": format!("http://{dl}/dl/fixembeds-1.0.0.ferroplug"),
        "sha256": sha, "size": pkg.len(),
    }]});
    let source = Source::resolve(Some(&format!("http://{dl}/index.json")));
    let index = catalog::parse(index.to_string().as_bytes(), &source).unwrap();
    let entry = index.get("fixembeds").unwrap().clone();
    assert_eq!(entry.size, 77447);

    // A size that does not match is refused like a bad checksum.
    let plugins = tempfile::tempdir().unwrap();
    let mut short = entry.clone();
    short.size = 1000;
    assert!(
        install_from_catalog(source.clone(), short, plugins.path().to_path_buf())
            .await
            .is_err()
    );

    let done = install_from_catalog(source, entry.clone(), plugins.path().to_path_buf())
        .await
        .unwrap();
    let m = &done.manifest;
    assert_eq!((m.id.as_str(), m.version.as_str()), ("fixembeds", "1.0.0"));
    assert_eq!(m.permissions, entry.permissions);
    assert!(done.path.join("LICENSE").is_file());
    assert!(done.path.join("plugin.wasm").is_file());
    assert!(!state::State::load(plugins.path()).is_enabled("fixembeds"));
}

/// `FERROCORD_TEST_PACKAGES=<dir>`: installs every `.ferroplug` in `dir`
/// (catalog maintenance: check released packages against this build).
#[test]
fn packages_from_env_install() {
    let Some(dir) = std::env::var_os("FERROCORD_TEST_PACKAGES") else {
        return;
    };
    let plugins = tempfile::tempdir().unwrap();
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "ferroplug") {
            let r = ferrocord::plugins::install::install(plugins.path(), &p, None);
            println!("{}: {:?}", p.display(), r.as_ref().map(|d| &d.manifest.id));
            assert!(r.is_ok(), "{}: {:?}", p.display(), r.err());
            n += 1;
        }
    }
    assert!(n > 0);
}
