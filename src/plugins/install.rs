//! Installing and removing plugin packages (`.ferroplug`, or the same zip
//! named `.zip`). See `docs/plugins.md` §1.1.
//!
//! An install never leaves a half-written plugin: the archive is unpacked
//! by the updater's safe extractor (no absolute paths, no `..`, no
//! symlinks, size and entry caps) into a hidden staging folder inside the
//! plugins folder, the manifest and module are validated there (the module
//! is compiled and instantiated under the normal limits, its ABI checked),
//! and only then is the folder renamed into place. On an upgrade the old
//! folder is swapped out and put back if the rename fails. Grants and
//! settings live in `state.json`, keyed by id, so an upgrade keeps them;
//! the install itself never enables or grants anything.
//!
//! Everything here blocks (file system, wasm validation): call it from a
//! detached thread ([`detached`]), never from the UI thread or tokio's
//! blocking pool (quit waits for that pool).

use std::cell::RefCell;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use super::hostcalls::Env;
use super::kv::Kv;
use super::manifest::{MAX_MANIFEST_BYTES, Manifest};
use super::package::{self, MAX_PACKAGE_BYTES, MAX_WASM_BYTES};
use super::runtime::{self, Instance};
use crate::update::extract::{self, Limits};

/// What an archive may unpack to: a module (8 MiB), the manifest, an icon,
/// a README and a licence fit easily.
pub const LIMITS: Limits = Limits {
    max_total: 24 * 1024 * 1024,
    max_entries: 64,
};
/// Largest `icon.png` kept.
pub const MAX_ICON_BYTES: u64 = 256 * 1024;
/// Largest README / licence kept.
const MAX_DOC_BYTES: u64 = 256 * 1024;
/// The files copied from a package; anything else in the archive is
/// ignored (never written into the plugins folder).
pub const KEPT_FILES: [&str; 7] = [
    "plugin.toml",
    "plugin.wasm",
    "icon.png",
    "README.md",
    "LICENSE",
    "LICENSE.md",
    "LICENSE.txt",
];
/// Prefix of the staging folders (dot entries are skipped by the scan).
const STAGING_PREFIX: &str = ".install-";
/// Prefix of catalog downloads waiting to be installed.
pub const DOWNLOAD_PREFIX: &str = ".download-";

/// A finished install.
#[derive(Debug, Clone)]
pub struct Installed {
    pub manifest: Manifest,
    pub path: PathBuf,
    /// The version it replaced, if it was an upgrade.
    pub previous: Option<String>,
}

/// Whether `path` names a plugin package the installer accepts.
pub fn is_archive(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case(package::PACKAGE_EXT) || e.eq_ignore_ascii_case("zip")
    })
}

/// A staging folder removed on drop (also after a failure).
struct Staging(PathBuf);

impl Staging {
    fn new(plugins_dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(plugins_dir).map_err(|e| format!("plugins folder: {e}"))?;
        for _ in 0..8 {
            let p = plugins_dir.join(format!("{STAGING_PREFIX}{:016x}", fastrand::u64(..)));
            match std::fs::create_dir(&p) {
                Ok(()) => return Ok(Self(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("staging folder: {e}")),
            }
        }
        Err("staging folder: no free name".into())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read_capped(path: &Path, max: u64, what: &str) -> Result<Vec<u8>, String> {
    let f = std::fs::File::open(path).map_err(|_| format!("the package has no {what}"))?;
    let mut buf = Vec::new();
    f.take(max + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("{what}: {e}"))?;
    if buf.len() as u64 > max {
        return Err(format!("{what} is too large"));
    }
    Ok(buf)
}

/// The folder of an unpacked archive that holds `plugin.toml`: the root,
/// or its only subfolder (zipping a folder instead of its files).
fn package_root(unpacked: &Path) -> Result<PathBuf, String> {
    if unpacked.join("plugin.toml").is_file() {
        return Ok(unpacked.to_path_buf());
    }
    let dirs: Vec<PathBuf> = std::fs::read_dir(unpacked)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    match dirs.as_slice() {
        [one] if one.join("plugin.toml").is_file() => Ok(one.clone()),
        _ => Err("the package has no plugin.toml at its top level".into()),
    }
}

fn open_zip(archive: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let f = std::fs::File::open(archive).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    if len > MAX_PACKAGE_BYTES {
        return Err(format!(
            "the package is larger than {} MiB",
            MAX_PACKAGE_BYTES >> 20
        ));
    }
    zip::ZipArchive::new(f).map_err(|_| "not a valid plugin package (zip)".to_owned())
}

/// Reads and validates the manifest of `archive` without unpacking it, to
/// show what the plugin asks for before installing.
pub fn inspect(archive: &Path) -> Result<Manifest, String> {
    let mut z = open_zip(archive)?;
    if z.len() > LIMITS.max_entries {
        return Err("too many files in the package".into());
    }
    // `plugin.toml` at the root, or in the only top-level folder.
    let name = if z.index_for_name("plugin.toml").is_some() {
        "plugin.toml".to_owned()
    } else {
        let tops: std::collections::BTreeSet<String> = z
            .file_names()
            .filter_map(|n| n.split_once('/').map(|(d, _)| d.to_owned()))
            .collect();
        let tops: Vec<String> = tops.into_iter().collect();
        match tops.as_slice() {
            [d] if z.index_for_name(&format!("{d}/plugin.toml")).is_some() => {
                format!("{d}/plugin.toml")
            }
            _ => return Err("the package has no plugin.toml at its top level".into()),
        }
    };
    let e = z.by_name(&name).map_err(|e| e.to_string())?;
    if e.is_symlink() {
        return Err("symlink in archive".into());
    }
    let mut buf = Vec::new();
    e.take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() > MAX_MANIFEST_BYTES {
        return Err("plugin.toml is too large".into());
    }
    let text = String::from_utf8(buf).map_err(|_| "plugin.toml is not UTF-8".to_owned())?;
    Manifest::parse(&text)
}

/// Compiles and instantiates `wasm` under the plugin limits (memory cap,
/// load fuel, no storage) and checks its ABI exports and version. Nothing
/// runs beyond a start function and `fc_abi_version`.
pub fn validate_wasm(wasm: &[u8], manifest: &Manifest) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| {
        let engine = runtime::engine();
        let module = runtime::compile(&engine, wasm)?;
        let env = Env::new(
            Arc::new(manifest.clone()),
            manifest.effective_settings(&Default::default()),
            Rc::new(RefCell::new(Kv::new(None))),
            runtime::limits(),
            crate::app::now_ms,
        );
        Instance::new(&engine, &module, env)
            .map(drop)
            .map_err(|f| format!("the plugin does not start: it {f}"))
    }))
    .unwrap_or_else(|_| Err("the plugin crashed the validator".into()))
}

/// Removes a file, a symlink (only the link) or a folder.
fn remove_path(p: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(p)?;
    if meta.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    }
}

/// Installs `archive` into `plugins_dir/<id>/`. `expect_id`: the id the
/// catalog promised (a package with another id is refused).
pub fn install(
    plugins_dir: &Path,
    archive: &Path,
    expect_id: Option<&str>,
) -> Result<Installed, String> {
    if !is_archive(archive) {
        return Err("plugin packages are .ferroplug or .zip files".into());
    }
    // Size and format checks before anything is written.
    drop(open_zip(archive)?);
    let staging = Staging::new(plugins_dir)?;
    let unpacked = staging.0.join("x");
    std::fs::create_dir(&unpacked).map_err(|e| e.to_string())?;
    extract::extract_zip(archive, &unpacked, LIMITS).map_err(|e| e.to_string())?;
    let root = package_root(&unpacked)?;

    // Only the known files, each a regular file, go into the new folder.
    let pkg = staging.0.join("pkg");
    std::fs::create_dir(&pkg).map_err(|e| e.to_string())?;
    for name in KEPT_FILES {
        let src = root.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&src) else {
            continue;
        };
        if !meta.is_file() {
            return Err(format!("{name} is not a regular file"));
        }
        let cap = match name {
            "plugin.toml" => MAX_MANIFEST_BYTES as u64,
            "plugin.wasm" => MAX_WASM_BYTES,
            "icon.png" => MAX_ICON_BYTES,
            _ => MAX_DOC_BYTES,
        };
        let bytes = read_capped(&src, cap, name)?;
        if name == "icon.png" && !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            // A bad icon is dropped, not fatal.
            continue;
        }
        std::fs::write(pkg.join(name), bytes).map_err(|e| e.to_string())?;
    }

    let text = String::from_utf8(read_capped(
        &pkg.join("plugin.toml"),
        MAX_MANIFEST_BYTES as u64,
        "plugin.toml",
    )?)
    .map_err(|_| "plugin.toml is not UTF-8".to_owned())?;
    let manifest = Manifest::parse(&text)?;
    if let Some(want) = expect_id
        && want != manifest.id
    {
        return Err(format!(
            "the package holds the plugin {:?}, not {want:?}",
            manifest.id
        ));
    }
    let wasm = package::read_wasm(&pkg)?;
    validate_wasm(&wasm, &manifest)?;

    // Where it goes, and what it replaces.
    let target = plugins_dir.join(&manifest.id);
    let existing = package::scan(plugins_dir)
        .get(&manifest.id)
        .map(|f| (f.path.clone(), f.manifest.version.clone()));
    let occupied = std::fs::symlink_metadata(&target).is_ok();
    if occupied && existing.as_ref().is_none_or(|(p, _)| *p != target) {
        return Err(format!(
            "{} already exists and is not this plugin; remove it first",
            target.display()
        ));
    }
    let old = staging.0.join("old");
    if occupied {
        std::fs::rename(&target, &old).map_err(|e| format!("could not replace: {e}"))?;
    }
    if let Err(e) = std::fs::rename(&pkg, &target) {
        if occupied {
            let _ = std::fs::rename(&old, &target);
        }
        return Err(format!("could not install: {e}"));
    }
    // The same id installed under another name (a `.ferroplug` file or a
    // differently named folder): the new folder replaces it.
    if let Some((p, _)) = &existing
        && *p != target
        && let Err(e) = remove_path(p)
    {
        tracing::warn!(error = %e, "could not remove the previous copy of a plugin");
    }
    drop(staging);
    tracing::info!(plugin = %manifest.id, version = %manifest.version, "plugin installed");
    Ok(Installed {
        path: target,
        previous: existing.map(|(_, v)| v),
        manifest,
    })
}

/// Removes the plugin at `path` (a folder or package directly inside
/// `plugins_dir`) and its private store. Its record in `state.json` is the
/// caller's.
pub fn uninstall(
    plugins_dir: &Path,
    path: &Path,
    id: &str,
    kv_path: Option<&Path>,
) -> Result<(), String> {
    if path.parent() != Some(plugins_dir)
        || path
            .file_name()
            .is_none_or(|n| n.to_string_lossy().starts_with('.'))
    {
        return Err("not a plugin of the plugins folder".into());
    }
    remove_path(path).map_err(|e| format!("could not remove the plugin: {e}"))?;
    if let Some(kv) = kv_path.filter(|p| p.is_file()) {
        let _ = Kv::new(Some(kv.to_path_buf())).clear(id);
    }
    tracing::info!(plugin = %id, "plugin uninstalled");
    Ok(())
}

/// Removes staging folders left by an install that was cut short (the app
/// quit mid-install). One directory listing.
pub fn cleanup(plugins_dir: &Path) {
    let Ok(rd) = std::fs::read_dir(plugins_dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with(STAGING_PREFIX) {
            let _ = std::fs::remove_dir_all(e.path());
        } else if name.starts_with(DOWNLOAD_PREFIX) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Runs `f` on a new detached thread and resolves to its result (`None` if
/// it panicked). Quit never waits for it, unlike tokio's blocking pool.
pub fn detached<T: Send + 'static>(
    name: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> impl std::future::Future<Output = Option<T>> + Send + 'static {
    let (tx, rx) = futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .is_ok();
    async move { if spawned { rx.await.ok() } else { None } }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    pub const TOML: &str = "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi_version = 1\npermissions = [\"storage\"]\n";

    /// The smallest module that passes validation.
    pub fn good_wasm() -> Vec<u8> {
        wat::parse_str(
            r#"(module
  (memory (export "memory") 1)
  (func (export "fc_abi_version") (result i32) (i32.const 1))
  (func (export "fc_alloc") (param i32) (result i32) (i32.const 1024))
  (func (export "fc_call") (param i32 i32 i32) (result i64) (i64.const 0)))"#,
        )
        .unwrap()
    }

    pub fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            for (name, data) in entries {
                z.start_file(*name, o).unwrap();
                z.write_all(data).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    pub fn package(toml: &str, wasm: &[u8]) -> Vec<u8> {
        zip_of(&[("plugin.toml", toml.as_bytes()), ("plugin.wasm", wasm)])
    }

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn installs_and_keeps_only_known_files() {
        let src = tempfile::tempdir().unwrap();
        let plugins = tempfile::tempdir().unwrap();
        let wasm = good_wasm();
        let a = write(
            src.path(),
            "demo.zip",
            &zip_of(&[
                ("demo/plugin.toml", TOML.as_bytes()),
                ("demo/plugin.wasm", &wasm),
                ("demo/README.md", b"# Demo"),
                ("demo/build.rs", b"fn main() {}"),
                ("demo/icon.png", b"not a png"),
            ]),
        );
        assert_eq!(inspect(&a).unwrap().id, "demo");
        let done = install(plugins.path(), &a, Some("demo")).unwrap();
        assert_eq!(done.path, plugins.path().join("demo"));
        assert!(done.previous.is_none());
        assert_eq!(
            entries(&done.path),
            ["README.md", "plugin.toml", "plugin.wasm"]
        );
        // No staging left; the scan sees it.
        assert_eq!(entries(plugins.path()), ["demo"]);
        assert!(package::scan(plugins.path()).get("demo").is_some());
    }

    fn symlink_zip() -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("plugin.toml", o).unwrap();
            z.write_all(TOML.as_bytes()).unwrap();
            z.add_symlink("plugin.wasm", "/etc/passwd", o).unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn hostile_archives_install_nothing() {
        let src = tempfile::tempdir().unwrap();
        let plugins = tempfile::tempdir().unwrap();
        let wasm = good_wasm();
        let big = vec![0u8; LIMITS.max_total as usize + 1];
        let names: Vec<String> = (0..=LIMITS.max_entries).map(|i| format!("f{i}")).collect();
        let many: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        let cases: Vec<(&str, Vec<u8>)> = vec![
            (
                "traversal",
                zip_of(&[
                    ("plugin.toml", TOML.as_bytes()),
                    ("plugin.wasm", &wasm),
                    ("../evil", b"x"),
                ]),
            ),
            (
                "absolute",
                zip_of(&[
                    ("plugin.toml", TOML.as_bytes()),
                    ("plugin.wasm", &wasm),
                    ("/tmp/evil", b"x"),
                ]),
            ),
            ("symlink", symlink_zip()),
            (
                "oversize",
                zip_of(&[("plugin.toml", TOML.as_bytes()), ("big.bin", &big)]),
            ),
            ("too many files", zip_of(&many)),
            ("no manifest", zip_of(&[("plugin.wasm", &wasm)])),
            ("not wasm", package(TOML, b"\0asm-but-not-really")),
            ("not a zip", b"PK nothing".to_vec()),
        ];
        for (what, bytes) in cases {
            let a = write(src.path(), "p.ferroplug", &bytes);
            let r = install(plugins.path(), &a, None);
            assert!(r.is_err(), "{what} was installed");
            assert!(
                entries(plugins.path()).is_empty(),
                "{what} left {:?}",
                entries(plugins.path())
            );
        }
        assert!(!plugins.path().parent().unwrap().join("evil").exists());
    }

    #[test]
    fn oversized_package_file_is_refused_before_unpacking() {
        let src = tempfile::tempdir().unwrap();
        let plugins = tempfile::tempdir().unwrap();
        let a = src.path().join("big.zip");
        let f = std::fs::File::create(&a).unwrap();
        f.set_len(MAX_PACKAGE_BYTES + 1).unwrap();
        let e = install(plugins.path(), &a, None).unwrap_err();
        assert!(e.contains("larger"), "{e}");
        assert!(entries(plugins.path()).is_empty());
        assert!(install(plugins.path(), &src.path().join("x.tar"), None).is_err());
    }

    fn module(abi: i32, pages: u32, start: bool) -> Vec<u8> {
        let start = if start {
            "(func $s (loop $l (br $l))) (start $s)"
        } else {
            ""
        };
        wat::parse_str(format!(
            r#"(module (memory (export "memory") {pages}) {start}
  (func (export "fc_abi_version") (result i32) (i32.const {abi}))
  (func (export "fc_alloc") (param i32) (result i32) (i32.const 0))
  (func (export "fc_call") (param i32 i32 i32) (result i64) (i64.const 0)))"#
        ))
        .unwrap()
    }

    #[test]
    fn manifest_and_abi_are_validated() {
        let src = tempfile::tempdir().unwrap();
        let plugins = tempfile::tempdir().unwrap();
        // Manifest built for another ABI.
        let a = write(
            src.path(),
            "a.zip",
            &package(
                &TOML.replace("api_version = 1", "api_version = 7"),
                &good_wasm(),
            ),
        );
        assert!(
            install(plugins.path(), &a, None)
                .unwrap_err()
                .contains("API 7")
        );
        assert!(inspect(&a).is_err());
        // Module reporting another ABI.
        let a = write(src.path(), "b.zip", &package(TOML, &module(2, 1, false)));
        let e = install(plugins.path(), &a, None).unwrap_err();
        assert!(e.contains("ABI"), "{e}");
        // Module asking for more than 16 MiB of memory.
        let a = write(src.path(), "c.zip", &package(TOML, &module(1, 300, false)));
        assert!(install(plugins.path(), &a, None).is_err());
        // Start function that never ends: out of load fuel.
        let a = write(src.path(), "d.zip", &package(TOML, &module(1, 1, true)));
        assert!(install(plugins.path(), &a, None).is_err());
        // Catalog id mismatch.
        let a = write(src.path(), "e.zip", &package(TOML, &good_wasm()));
        assert!(install(plugins.path(), &a, Some("other")).is_err());
        assert!(entries(plugins.path()).is_empty());
    }

    #[test]
    fn upgrade_replaces_files_and_keeps_state() {
        use super::super::state::State;
        let src = tempfile::tempdir().unwrap();
        let plugins = tempfile::tempdir().unwrap();
        // v1 installed by hand as a .ferroplug file, enabled, one setting.
        write(
            plugins.path(),
            "demo.ferroplug",
            &package(TOML, &good_wasm()),
        );
        let mut st = State::default();
        st.enable(&Manifest::parse(TOML).unwrap());
        st.plugins
            .get_mut("demo")
            .unwrap()
            .settings
            .insert("k".into(), ferrocord_plugin_sdk::abi::SettingValue::Int(3));
        st.save(plugins.path()).unwrap();

        let v2 = TOML.replace("1.0.0", "2.0.0");
        let a = write(src.path(), "demo.zip", &package(&v2, &good_wasm()));
        let done = install(plugins.path(), &a, None).unwrap();
        assert_eq!(done.previous.as_deref(), Some("1.0.0"));
        assert_eq!(entries(plugins.path()), ["demo", "state.json"]);
        // Same permissions: the grant and settings still stand.
        let st = State::load(plugins.path());
        assert!(st.is_enabled("demo"));
        assert!(st.plugins["demo"].covers(&done.manifest));
        assert_eq!(st.plugins["demo"].settings.len(), 1);

        // v3 asks for more: the stored grant no longer covers it (the app
        // turns it off on the rescan and asks again).
        let v3 = v2
            .replace("2.0.0", "3.0.0")
            .replace("[\"storage\"]", "[\"storage\", \"clipboard\"]");
        let a = write(src.path(), "demo3.zip", &package(&v3, &good_wasm()));
        let done = install(plugins.path(), &a, None).unwrap();
        assert_eq!(done.previous.as_deref(), Some("2.0.0"));
        assert!(!st.plugins["demo"].covers(&done.manifest));

        // A failed upgrade leaves v3 in place.
        let bad = package(&v3.replace("3.0.0", "4.0.0"), b"\0asm");
        let a = write(src.path(), "bad.zip", &bad);
        assert!(install(plugins.path(), &a, None).is_err());
        let left = package::scan(plugins.path());
        assert_eq!(left.get("demo").unwrap().manifest.version, "3.0.0");
        assert_eq!(entries(plugins.path()), ["demo", "state.json"]);
    }

    #[test]
    fn a_foreign_folder_is_not_overwritten() {
        let src = tempfile::tempdir().unwrap();
        let plugins = tempfile::tempdir().unwrap();
        std::fs::create_dir(plugins.path().join("demo")).unwrap();
        write(&plugins.path().join("demo"), "notes.txt", b"mine");
        let a = write(src.path(), "demo.zip", &package(TOML, &good_wasm()));
        assert!(install(plugins.path(), &a, None).is_err());
        assert!(plugins.path().join("demo/notes.txt").exists());
    }

    #[test]
    fn uninstall_stays_inside_the_plugins_folder() {
        let src = tempfile::tempdir().unwrap();
        let plugins = tempfile::tempdir().unwrap();
        let a = write(src.path(), "demo.zip", &package(TOML, &good_wasm()));
        let done = install(plugins.path(), &a, None).unwrap();
        assert!(uninstall(plugins.path(), src.path(), "demo", None).is_err());
        assert!(src.path().exists());
        uninstall(plugins.path(), &done.path, "demo", None).unwrap();
        assert!(entries(plugins.path()).is_empty());
    }

    #[test]
    fn cleanup_removes_leftover_staging() {
        let plugins = tempfile::tempdir().unwrap();
        std::fs::create_dir(plugins.path().join(".install-0123")).unwrap();
        std::fs::create_dir(plugins.path().join("keep")).unwrap();
        std::fs::write(plugins.path().join(".download-1.ferroplug"), b"x").unwrap();
        cleanup(plugins.path());
        assert_eq!(entries(plugins.path()), ["keep"]);
    }
}
