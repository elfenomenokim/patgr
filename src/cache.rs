use crate::error::{Error, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

pub const DAY: i64 = 86_400;
pub const WEEK: i64 = 7 * DAY;

fn cooldown_error(code: &'static str, until: i64) -> Error {
    let end = chrono::DateTime::from_timestamp_millis(until)
        .map(|time| time.to_rfc3339())
        .unwrap_or_else(|| until.to_string());
    Error::with_message(code, format!("Google Patents cooldown ends at {end}."))
}

fn failure() -> Error {
    Error::new(
        "cache_error",
        "Could not use patgr's local SQLite cache. Check the cache directory and permissions.",
    )
}

pub struct Cache(Connection, PathBuf);

impl Cache {
    pub fn open(path: &Path) -> Result<Self> {
        let dir = path.parent().ok_or_else(failure)?;
        let mut create = fs::DirBuilder::new();
        create.recursive(true);
        let mut file = fs::OpenOptions::new();
        file.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            create.mode(0o700);
            file.mode(0o600);
        }
        create.create(dir).map_err(|_| failure())?;
        match file.open(path) {
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(failure()),
        }
        let db = Connection::open(path).map_err(|_| failure())?;
        db.busy_timeout(Duration::from_secs(5))
            .map_err(|_| failure())?;
        db.execute_batch(
            "PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS responses (
                 provider TEXT NOT NULL, operation TEXT NOT NULL, args TEXT NOT NULL,
                 fetched_at INTEGER NOT NULL, expires_at INTEGER NOT NULL, xml TEXT NOT NULL,
                 PRIMARY KEY (provider, operation, args)
             );",
        )
        .map_err(|_| failure())?;
        Ok(Self(db, path.to_owned()))
    }

    pub fn get(&self, operation: &str, args: &str, now: i64) -> Result<Option<(i64, String)>> {
        self.0.query_row(
            "SELECT fetched_at, xml FROM responses
             WHERE provider = 'kipris' AND operation = ?1 AND args = ?2 AND expires_at > ?3 AND fetched_at <= ?3",
            params![operation, args, now],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(|_| failure())
    }

    pub fn put(&self, operation: &str, args: &str, now: i64, ttl: i64, xml: &str) -> Result<()> {
        self.0.execute(
            "INSERT INTO responses (provider, operation, args, fetched_at, expires_at, xml)
             VALUES ('kipris', ?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (provider, operation, args) DO UPDATE SET
               fetched_at = excluded.fetched_at, expires_at = excluded.expires_at, xml = excluded.xml
             WHERE excluded.fetched_at >= fetched_at",
            params![operation, args, now, now.saturating_add(ttl), xml],
        ).map_err(|_| failure())?;
        Ok(())
    }

    pub fn google_request<T>(&mut self, request: impl FnOnce() -> Result<T>) -> Result<T> {
        fn setting(name: &str, default: i64) -> Result<i64> {
            match std::env::var(name) {
                Ok(value) => value
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n > 0 && *n <= i64::MAX / 1000)
                    .map(|n| n * 1000)
                    .ok_or_else(|| {
                        Error::new(
                            "invalid_config",
                            "Google timing settings must be positive integer seconds.",
                        )
                    }),
                Err(std::env::VarError::NotPresent) => Ok(default * 1000),
                Err(_) => Err(Error::new(
                    "invalid_config",
                    "Google timing setting is not valid Unicode.",
                )),
            }
        }
        self.google_request_with(
            request,
            setting("PATGR_GOOGLE_MIN_INTERVAL_SECS", 8)?,
            setting("PATGR_GOOGLE_COOLDOWN_SECS", 21_600)?,
        )
    }

    fn google_request_with<T>(
        &mut self,
        request: impl FnOnce() -> Result<T>,
        interval_ms: i64,
        cooldown_ms: i64,
    ) -> Result<T> {
        let path = self.1.with_extension("google-throttle.db");
        let cooldown = self.1.with_extension("google-cooldown.json");
        let mut lock_options = fs::OpenOptions::new();
        lock_options
            .read(true)
            .write(true)
            .create(true)
            .truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            lock_options.mode(0o600);
        }
        let lock = lock_options
            .open(self.1.with_extension("google.lock"))
            .map_err(|_| failure())?;
        lock.lock().map_err(|_| failure())?;
        let mut file = fs::OpenOptions::new();
        file.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            file.mode(0o600);
        }
        match file.open(&path) {
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
            Err(_) => return Err(failure()),
        }
        let mut throttle = Connection::open(path).map_err(|_| failure())?;
        throttle
            .busy_timeout(Duration::from_secs(86_400))
            .map_err(|_| failure())?;
        throttle.execute_batch("CREATE TABLE IF NOT EXISTS google_pacing (id INTEGER PRIMARY KEY CHECK(id=1), last_ms INTEGER NOT NULL)").map_err(|_| failure())?;
        let tx = throttle
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| failure())?;
        let now = chrono::Utc::now().timestamp_millis();
        match fs::read_to_string(&cooldown) {
            Ok(raw) => {
                let saved: Value = serde_json::from_str(&raw).map_err(|_| failure())?;
                let until = saved["until_ms"].as_i64().ok_or_else(failure)?;
                let code = match saved["code"].as_str() {
                    Some("blocked") => "blocked",
                    Some("rate_limited") => "rate_limited",
                    _ => return Err(failure()),
                };
                if now < until {
                    return Err(cooldown_error(code, until));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) => return Err(failure()),
        }
        let last: i64 = tx
            .query_row("SELECT last_ms FROM google_pacing WHERE id=1", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|_| failure())?
            .unwrap_or(0);
        let next = last.saturating_add(interval_ms);
        if next > now {
            std::thread::sleep(Duration::from_millis(
                u64::try_from(next - now).map_err(|_| failure())?,
            ));
        }
        let started = chrono::Utc::now().timestamp_millis();
        // Persist the start before the request: a crash cannot allow an immediate burst.
        tx.execute("INSERT INTO google_pacing VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET last_ms=excluded.last_ms", [started]).map_err(|_| failure())?;
        tx.commit().map_err(|_| failure())?;

        let result = request();
        if let Err(error) = &result {
            if matches!(error.code, "blocked" | "rate_limited") {
                let until = chrono::Utc::now()
                    .timestamp_millis()
                    .saturating_add(cooldown_ms);
                fs::write(
                    &cooldown,
                    json!({"until_ms":until,"code":error.code}).to_string(),
                )
                .map_err(|_| failure())?;
                return Err(cooldown_error(error.code, until));
            }
        }
        result
    }

    pub fn get_google(
        &self,
        operation: &str,
        args: &str,
        _now: i64,
    ) -> Result<Option<(i64, String)>> {
        self.0.query_row(
            "SELECT fetched_at, xml FROM responses WHERE provider = 'google' AND operation = ?1 AND args = ?2",
            params![operation, args], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(|_| failure())
    }

    pub fn put_google(
        &self,
        operation: &str,
        args: &str,
        now: i64,
        ttl: i64,
        body: &str,
    ) -> Result<()> {
        self.0.execute(
            "INSERT INTO responses (provider, operation, args, fetched_at, expires_at, xml) VALUES ('google', ?1, ?2, ?3, ?4, ?5) ON CONFLICT (provider, operation, args) DO UPDATE SET fetched_at=excluded.fetched_at, expires_at=excluded.expires_at, xml=excluded.xml WHERE excluded.fetched_at >= fetched_at",
            params![operation, args, now, now.saturating_add(ttl), body],
        ).map_err(|_| failure())?;
        Ok(())
    }

    pub fn stats(&self, now: i64) -> Result<Value> {
        self.0.query_row(
            "SELECT COUNT(*), COUNT(CASE WHEN provider = 'google' OR (expires_at > ?1 AND fetched_at <= ?1) THEN 1 END) FROM responses",
            [now],
            |row| {
                let total: u64 = row.get(0)?;
                let current: u64 = row.get(1)?;
                Ok(json!({"entries": total, "unexpired": current, "expired": total - current}))
            },
        ).map_err(|_| failure())
    }

    pub fn clear(&self) -> Result<usize> {
        self.0
            .execute("DELETE FROM responses", [])
            .map_err(|_| failure())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_pacing_and_persisted_cooldown_short_circuit() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.db");
        let mut a = Cache::open(&path).unwrap();
        let mut b = Cache::open(&path).unwrap();
        let calls = AtomicUsize::new(0);
        a.google_request_with(
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            100,
            5000,
        )
        .unwrap();
        let before = std::time::Instant::now();
        b.google_request_with(
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
            100,
            5000,
        )
        .unwrap();
        assert!(before.elapsed() >= Duration::from_millis(70));
        let err = a
            .google_request_with::<()>(
                || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Err(Error::new("blocked", "403"))
                },
                1,
                5000,
            )
            .unwrap_err();
        assert_eq!(err.code, "blocked");
        assert!(err.message.contains("cooldown ends at"));
        assert!(path.with_extension("google-cooldown.json").exists());
        let before = std::time::Instant::now();
        let err = b
            .google_request_with::<()>(
                || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
                1000,
                5000,
            )
            .unwrap_err();
        assert_eq!(err.code, "blocked");
        assert!(before.elapsed() < Duration::from_millis(500));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn google_cache_ignores_expiry() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Cache::open(&tmp.path().join("cache.db")).unwrap();
        store
            .put_google("document", "US1", 100, 1, "fixture")
            .unwrap();
        assert_eq!(
            store.get_google("document", "US1", 999).unwrap(),
            Some((100, "fixture".into()))
        );
    }

    #[test]
    fn cache_expiry_scope_and_clear() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Cache::open(&tmp.path().join("patgr/cache.db")).unwrap();
        store.put("search", "query-1", 100, DAY, "first").unwrap();
        store.put("show", "query-1", 100, WEEK, "detail").unwrap();
        assert_eq!(
            store.get("search", "query-1", 101).unwrap(),
            Some((100, "first".into()))
        );
        assert!(store.get("search", "query-2", 101).unwrap().is_none());
        assert!(store.get("search", "query-1", 100 + DAY).unwrap().is_none());
        assert!(store.get("show", "query-1", 100 + DAY).unwrap().is_some());
        assert_eq!(
            store.stats(100 + DAY).unwrap(),
            json!({"entries":2,"unexpired":1,"expired":1})
        );
        assert_eq!(store.clear().unwrap(), 2);
        assert_eq!(store.stats(101).unwrap()["entries"], 0);
    }
}
