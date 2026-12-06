//! Per-plugin key-value store (`storage` permission): one SQLite table in
//! `<data dir>/plugins.sqlite3`, opened on first use, with quotas.
//!
//! The same file keeps the decorations plugins asked the host to persist
//! (`decorate` with `persist`), bounded per plugin, oldest dropped first.

use std::collections::HashSet;
use std::path::PathBuf;

use ferrocord_plugin_sdk::abi::err;
use rusqlite::{Connection, OptionalExtension, params};

pub const MAX_KEY_BYTES: usize = 128;
pub const MAX_VALUE_BYTES: usize = 64 * 1024;
/// Total bytes (keys + values) one plugin may keep.
pub const MAX_PLUGIN_BYTES: i64 = 1024 * 1024;
pub const MAX_PLUGIN_KEYS: i64 = 1024;
/// Persisted decorated messages kept per plugin (oldest dropped first).
pub const MAX_PERSISTED_DECORATIONS: i64 = 4096;
/// Persisted decorations are trimmed every this many writes.
const TRIM_EVERY: u32 = 64;
/// Largest encoded decoration list stored for one message.
const MAX_DECORATION_BYTES: usize = 4096;

pub struct Kv {
    /// `None`: in memory (mock mode and tests).
    path: Option<PathBuf>,
    conn: Option<Connection>,
    writes: u32,
    /// Plugins known to have no persisted decorations: replacing their
    /// decorations then needs no write (most plugins never persist).
    no_decorations: HashSet<String>,
}

impl Kv {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            conn: None,
            writes: 0,
            no_decorations: HashSet::new(),
        }
    }

    fn conn(&mut self) -> Result<&Connection, i32> {
        if self.conn.is_none() {
            let c = match &self.path {
                Some(p) => {
                    if let Some(d) = p.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    Connection::open(p)
                }
                None => Connection::open_in_memory(),
            }
            .map_err(|e| {
                tracing::warn!(error = %e, "plugin store unavailable");
                err::UNAVAILABLE
            })?;
            c.execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA synchronous=NORMAL;
                 PRAGMA busy_timeout=2000;
                 CREATE TABLE IF NOT EXISTS kv (
                     plugin TEXT NOT NULL,
                     key TEXT NOT NULL,
                     value BLOB NOT NULL,
                     PRIMARY KEY (plugin, key)
                 ) WITHOUT ROWID;
                 CREATE TABLE IF NOT EXISTS decorations (
                     plugin TEXT NOT NULL,
                     message INTEGER NOT NULL,
                     data BLOB NOT NULL,
                     seq INTEGER NOT NULL,
                     PRIMARY KEY (plugin, message)
                 ) WITHOUT ROWID;
                 CREATE INDEX IF NOT EXISTS decorations_seq ON decorations (plugin, seq);",
            )
            .map_err(|_| err::UNAVAILABLE)?;
            self.conn = Some(c);
        }
        self.conn.as_ref().ok_or(err::UNAVAILABLE)
    }

    fn check_key(key: &str) -> Result<(), i32> {
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            return Err(err::BAD_INPUT);
        }
        Ok(())
    }

    pub fn get(&mut self, plugin: &str, key: &str) -> Result<Option<Vec<u8>>, i32> {
        Self::check_key(key)?;
        self.conn()?
            .query_row(
                "SELECT value FROM kv WHERE plugin = ?1 AND key = ?2",
                params![plugin, key],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| err::UNAVAILABLE)
    }

    pub fn set(&mut self, plugin: &str, key: &str, value: &[u8]) -> Result<(), i32> {
        Self::check_key(key)?;
        if value.len() > MAX_VALUE_BYTES {
            return Err(err::LIMIT);
        }
        let c = self.conn()?;
        // Usage without the key being replaced.
        let (keys, bytes): (i64, i64) = c
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(LENGTH(key) + LENGTH(value)), 0)
                 FROM kv WHERE plugin = ?1 AND key != ?2",
                params![plugin, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|_| err::UNAVAILABLE)?;
        if keys + 1 > MAX_PLUGIN_KEYS || bytes + (key.len() + value.len()) as i64 > MAX_PLUGIN_BYTES
        {
            return Err(err::LIMIT);
        }
        c.execute(
            "INSERT OR REPLACE INTO kv (plugin, key, value) VALUES (?1, ?2, ?3)",
            params![plugin, key, value],
        )
        .map(drop)
        .map_err(|_| err::UNAVAILABLE)
    }

    pub fn delete(&mut self, plugin: &str, key: &str) -> Result<(), i32> {
        Self::check_key(key)?;
        self.conn()?
            .execute(
                "DELETE FROM kv WHERE plugin = ?1 AND key = ?2",
                params![plugin, key],
            )
            .map(drop)
            .map_err(|_| err::UNAVAILABLE)
    }

    /// Removes everything `plugin` stored (uninstall), persisted
    /// decorations included.
    pub fn clear(&mut self, plugin: &str) -> Result<(), i32> {
        self.conn()?
            .execute("DELETE FROM kv WHERE plugin = ?1", params![plugin])
            .map(drop)
            .map_err(|_| err::UNAVAILABLE)?;
        self.clear_decorations(plugin)
    }

    /// Stores `plugin`'s encoded decorations of `message` (replacing them),
    /// keeping at most [`MAX_PERSISTED_DECORATIONS`] messages per plugin.
    pub fn put_decorations(&mut self, plugin: &str, message: u64, data: &[u8]) -> Result<(), i32> {
        if data.len() > MAX_DECORATION_BYTES {
            return Err(err::LIMIT);
        }
        let message = i64::try_from(message).map_err(|_| err::BAD_INPUT)?;
        self.no_decorations.remove(plugin);
        let c = self.conn()?;
        c.execute(
            "INSERT OR REPLACE INTO decorations (plugin, message, data, seq)
             VALUES (?1, ?2, ?3,
                     (SELECT COALESCE(MAX(seq), 0) + 1 FROM decorations WHERE plugin = ?1))",
            params![plugin, message, data],
        )
        .map_err(|_| err::UNAVAILABLE)?;
        self.writes += 1;
        if self.writes >= TRIM_EVERY {
            self.writes = 0;
            self.trim_decorations(plugin)?;
        }
        Ok(())
    }

    /// Drops all but the newest [`MAX_PERSISTED_DECORATIONS`] of `plugin`.
    pub fn trim_decorations(&mut self, plugin: &str) -> Result<(), i32> {
        self.conn()?
            .execute(
                "DELETE FROM decorations WHERE plugin = ?1 AND seq <= (
                     SELECT seq FROM decorations WHERE plugin = ?1
                     ORDER BY seq DESC LIMIT 1 OFFSET ?2)",
                params![plugin, MAX_PERSISTED_DECORATIONS],
            )
            .map(drop)
            .map_err(|_| err::UNAVAILABLE)
    }

    pub fn delete_decorations(&mut self, plugin: &str, message: u64) -> Result<(), i32> {
        let message = i64::try_from(message).map_err(|_| err::BAD_INPUT)?;
        if !self.has_decorations(plugin)? {
            self.no_decorations.insert(plugin.to_owned());
            return Ok(());
        }
        self.conn()?
            .execute(
                "DELETE FROM decorations WHERE plugin = ?1 AND message = ?2",
                params![plugin, message],
            )
            .map(drop)
            .map_err(|_| err::UNAVAILABLE)
    }

    /// The stored decorations of `plugin` among `messages` (and marks them
    /// recently used).
    pub fn load_decorations(
        &mut self,
        plugin: &str,
        messages: &[u64],
    ) -> Result<Vec<(u64, Vec<u8>)>, i32> {
        let c = self.conn()?;
        let mut get = c
            .prepare_cached("SELECT data FROM decorations WHERE plugin = ?1 AND message = ?2")
            .map_err(|_| err::UNAVAILABLE)?;
        let mut found = Vec::new();
        for &m in messages {
            let Ok(id) = i64::try_from(m) else { continue };
            if let Some(data) = get
                .query_row(params![plugin, id], |r| r.get::<_, Vec<u8>>(0))
                .optional()
                .map_err(|_| err::UNAVAILABLE)?
            {
                found.push((m, data));
            }
        }
        drop(get);
        if !found.is_empty() {
            let mut touch = c
                .prepare_cached(
                    "UPDATE decorations SET seq =
                         (SELECT MAX(seq) + 1 FROM decorations WHERE plugin = ?1)
                     WHERE plugin = ?1 AND message = ?2",
                )
                .map_err(|_| err::UNAVAILABLE)?;
            for (m, _) in &found {
                let _ = touch.execute(params![plugin, *m as i64]);
            }
        }
        Ok(found)
    }

    /// Whether `plugin` has any persisted decoration (cheap check before a
    /// restore).
    pub fn has_decorations(&mut self, plugin: &str) -> Result<bool, i32> {
        // No store file yet: nothing was ever persisted (and nothing is
        // created just to find that out).
        if self.conn.is_none() && self.path.as_ref().is_some_and(|p| !p.exists()) {
            return Ok(false);
        }
        if self.no_decorations.contains(plugin) {
            return Ok(false);
        }
        self.conn()?
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM decorations WHERE plugin = ?1)",
                params![plugin],
                |r| r.get(0),
            )
            .map_err(|_| err::UNAVAILABLE)
    }

    /// Forgets every persisted decoration of `plugin` (disabled, uninstalled
    /// or its own `clear_decorations`).
    pub fn clear_decorations(&mut self, plugin: &str) -> Result<(), i32> {
        self.conn()?
            .execute("DELETE FROM decorations WHERE plugin = ?1", params![plugin])
            .map(drop)
            .map_err(|_| err::UNAVAILABLE)?;
        self.no_decorations.insert(plugin.to_owned());
        Ok(())
    }

    /// Persisted decorations of `plugin` (tests).
    pub fn decoration_count(&mut self, plugin: &str) -> Result<i64, i32> {
        self.conn()?
            .query_row(
                "SELECT COUNT(*) FROM decorations WHERE plugin = ?1",
                params![plugin],
                |r| r.get(0),
            )
            .map_err(|_| err::UNAVAILABLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_and_quota_limited() {
        let mut kv = Kv::new(None);
        kv.set("a", "k", b"1").unwrap();
        assert_eq!(kv.get("a", "k").unwrap().as_deref(), Some(&b"1"[..]));
        // Another plugin cannot see it.
        assert_eq!(kv.get("b", "k").unwrap(), None);
        assert_eq!(kv.set("a", "", b"x"), Err(err::BAD_INPUT));
        assert_eq!(
            kv.set("a", "big", &vec![0; MAX_VALUE_BYTES + 1]),
            Err(err::LIMIT)
        );
        let chunk = vec![0u8; MAX_VALUE_BYTES];
        let mut n = 0;
        while kv.set("a", &format!("c{n}"), &chunk).is_ok() {
            n += 1;
        }
        assert_eq!(n, 15, "1 MiB budget");
        // Replacing an existing key does not count it twice.
        kv.set("a", "c0", &chunk).unwrap();
        kv.delete("a", "c0").unwrap();
        assert_eq!(kv.get("a", "c0").unwrap(), None);
    }

    #[test]
    fn persisted_decorations_are_bounded_and_per_plugin() {
        let mut kv = Kv::new(None);
        kv.put_decorations("a", 1, b"one").unwrap();
        kv.put_decorations("a", 2, b"two").unwrap();
        kv.put_decorations("b", 1, b"other").unwrap();
        kv.put_decorations("a", 1, b"uno").unwrap();
        assert_eq!(
            kv.load_decorations("a", &[1, 2, 3]).unwrap(),
            [(1, b"uno".to_vec()), (2, b"two".to_vec())]
        );
        assert!(kv.has_decorations("b").unwrap());
        kv.delete_decorations("a", 2).unwrap();
        assert_eq!(kv.decoration_count("a").unwrap(), 1);
        // A plugin that never persisted costs no write (and no file).
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.sqlite3");
        let mut fresh = Kv::new(Some(path.clone()));
        fresh.delete_decorations("c", 1).unwrap();
        assert!(!path.exists());
        assert_eq!(
            kv.put_decorations("a", 9, &vec![0; MAX_DECORATION_BYTES + 1]),
            Err(err::LIMIT)
        );
        // LRU bound: message 1 was used recently, so it survives the trim.
        for m in 100..(100 + MAX_PERSISTED_DECORATIONS as u64) {
            kv.put_decorations("a", m, b"x").unwrap();
            if m == 200 {
                kv.load_decorations("a", &[1]).unwrap();
            }
        }
        kv.trim_decorations("a").unwrap();
        assert_eq!(kv.decoration_count("a").unwrap(), MAX_PERSISTED_DECORATIONS);
        assert_eq!(kv.load_decorations("a", &[1]).unwrap().len(), 1);
        assert!(kv.load_decorations("a", &[100]).unwrap().is_empty());
        // Clearing (disable / uninstall) touches only that plugin.
        kv.clear("a").unwrap();
        assert!(!kv.has_decorations("a").unwrap());
        assert!(kv.has_decorations("b").unwrap());
    }
}
