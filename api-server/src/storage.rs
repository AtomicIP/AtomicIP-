//! Durable key-value storage for state that must survive a restart (#1415, #1416).
//!
//! Records are JSON strings grouped into namespaces. Two backends exist:
//!
//! * **Redis** (`REDIS_URL` set): shared by every replica. Durability depends on
//!   the server, which should have persistence (AOF or RDB) enabled and a
//!   `noeviction` memory policy.
//! * **Files** (otherwise): one JSON file per namespace under `DATA_STORE_DIR`
//!   (default `./data`), replaced atomically. Suitable for a single instance.
//!
//! A configured backend that fails returns an error. There is no fallback to
//! memory, which would silently lose data.

use once_cell::sync::Lazy;
use r2d2::Pool;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

const REDIS_KEY_PREFIX: &str = "atomicip:store:";
const REDIS_TIMEOUT: Duration = Duration::from_secs(2);
/// Attempts before an update gives up on a record other writers keep changing.
const MAX_UPDATE_ATTEMPTS: usize = 32;

/// Sets (or deletes) a hash field only if it still holds the value that was read.
const COMPARE_AND_SWAP: &str = r#"
local current = redis.call('HGET', KEYS[1], ARGV[1])
if ARGV[2] == '1' then
  if current ~= ARGV[3] then return 0 end
elseif current then
  return 0
end
if ARGV[4] == '1' then
  redis.call('HSET', KEYS[1], ARGV[1], ARGV[5])
else
  redis.call('HDEL', KEYS[1], ARGV[1])
end
return 1
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "storage error: {}", self.0)
    }
}

impl std::error::Error for StoreError {}

fn err(context: &str, error: impl std::fmt::Display) -> StoreError {
    StoreError(format!("{context}: {error}"))
}

type Records = BTreeMap<String, String>;

pub struct DurableStore {
    backend: Backend,
}

enum Backend {
    Files { dir: PathBuf, lock: Mutex<()> },
    Redis { pool: Pool<redis::Client>, prefix: String },
}

impl DurableStore {
    /// Store namespaces as JSON files under `dir`.
    pub fn files(dir: impl Into<PathBuf>) -> Self {
        Self {
            backend: Backend::Files {
                dir: dir.into(),
                lock: Mutex::new(()),
            },
        }
    }

    /// Store namespaces as Redis hashes whose keys start with `prefix`.
    /// Connections are opened on first use.
    pub fn redis(url: &str, prefix: &str) -> Result<Self, StoreError> {
        let client = redis::Client::open(url).map_err(|e| err("invalid REDIS_URL", e))?;
        let pool = Pool::builder()
            .connection_timeout(REDIS_TIMEOUT)
            .min_idle(Some(0))
            .build_unchecked(client);
        Ok(Self {
            backend: Backend::Redis {
                pool,
                prefix: prefix.to_string(),
            },
        })
    }

    fn from_env() -> Result<Self, StoreError> {
        match std::env::var("REDIS_URL") {
            Ok(url) if !url.trim().is_empty() => Self::redis(url.trim(), REDIS_KEY_PREFIX),
            _ => {
                let dir = std::env::var("DATA_STORE_DIR").unwrap_or_else(|_| "./data".to_string());
                Ok(Self::files(dir))
            }
        }
    }

    pub fn get(&self, namespace: &str, key: &str) -> Result<Option<String>, StoreError> {
        match &self.backend {
            Backend::Files { dir, .. } => Ok(read_file(dir, namespace)?.remove(key)),
            Backend::Redis { .. } => redis::cmd("HGET")
                .arg(self.redis_key(namespace))
                .arg(key)
                .query(&mut *self.connection()?)
                .map_err(|e| err("redis read failed", e)),
        }
    }

    /// Every record in `namespace`.
    pub fn all(&self, namespace: &str) -> Result<Records, StoreError> {
        match &self.backend {
            Backend::Files { dir, .. } => read_file(dir, namespace),
            Backend::Redis { .. } => redis::cmd("HGETALL")
                .arg(self.redis_key(namespace))
                .query(&mut *self.connection()?)
                .map_err(|e| err("redis read failed", e)),
        }
    }

    /// Atomically replace one record. `change` receives the current value and
    /// returns the new one (`None` deletes) along with a result for the caller.
    /// Nothing is written if it fails. It may run again if another writer got
    /// there first.
    pub fn update<T, E: From<StoreError>>(
        &self,
        namespace: &str,
        key: &str,
        change: impl Fn(Option<&str>) -> Result<(Option<String>, T), E>,
    ) -> Result<T, E> {
        match &self.backend {
            Backend::Files { dir, lock } => {
                let _guard = crate::lock_or_recover(lock);
                let mut records = read_file(dir, namespace)?;
                let current = records.get(key).cloned();
                let (next, out) = change(current.as_deref())?;
                if next != current {
                    match next {
                        Some(value) => records.insert(key.to_string(), value),
                        None => records.remove(key),
                    };
                    write_file(dir, namespace, &records)?;
                }
                Ok(out)
            }
            Backend::Redis { .. } => {
                let script = redis::Script::new(COMPARE_AND_SWAP);
                for _ in 0..MAX_UPDATE_ATTEMPTS {
                    let current = self.get(namespace, key)?;
                    let (next, out) = change(current.as_deref())?;
                    if next == current {
                        return Ok(out);
                    }
                    let swapped: i32 = script
                        .key(self.redis_key(namespace))
                        .arg(key)
                        .arg(u8::from(current.is_some()))
                        .arg(current.unwrap_or_default())
                        .arg(u8::from(next.is_some()))
                        .arg(next.unwrap_or_default())
                        .invoke(&mut *self.connection()?)
                        .map_err(|e| err("redis write failed", e))?;
                    if swapped == 1 {
                        return Ok(out);
                    }
                }
                Err(E::from(StoreError(
                    "record kept changing; update abandoned".to_string(),
                )))
            }
        }
    }

    pub fn put(&self, namespace: &str, key: &str, value: String) -> Result<(), StoreError> {
        self.update(namespace, key, |_| Ok((Some(value.clone()), ())))
    }

    /// Delete a record, returning whether it existed.
    pub fn remove(&self, namespace: &str, key: &str) -> Result<bool, StoreError> {
        self.update(namespace, key, |current| Ok((None, current.is_some())))
    }

    /// Delete every record in `namespace`.
    pub fn clear(&self, namespace: &str) -> Result<(), StoreError> {
        match &self.backend {
            Backend::Files { dir, lock } => {
                let _guard = crate::lock_or_recover(lock);
                write_file(dir, namespace, &Records::new())
            }
            Backend::Redis { .. } => redis::cmd("DEL")
                .arg(self.redis_key(namespace))
                .query(&mut *self.connection()?)
                .map_err(|e| err("redis delete failed", e)),
        }
    }

    fn redis_key(&self, namespace: &str) -> String {
        match &self.backend {
            Backend::Redis { prefix, .. } => format!("{prefix}{namespace}"),
            Backend::Files { .. } => namespace.to_string(),
        }
    }

    fn connection(&self) -> Result<r2d2::PooledConnection<redis::Client>, StoreError> {
        let Backend::Redis { pool, .. } = &self.backend else {
            return Err(StoreError("not a redis store".to_string()));
        };
        let connection = pool.get().map_err(|e| err("redis unavailable", e))?;
        connection
            .set_read_timeout(Some(REDIS_TIMEOUT))
            .and_then(|()| connection.set_write_timeout(Some(REDIS_TIMEOUT)))
            .map_err(|e| err("redis unavailable", e))?;
        Ok(connection)
    }
}

fn file_path(dir: &std::path::Path, namespace: &str) -> PathBuf {
    dir.join(format!("{namespace}.json"))
}

/// A missing file is an empty namespace. An unreadable or corrupt one is an
/// error, so that it is never overwritten with partial data.
fn read_file(dir: &std::path::Path, namespace: &str) -> Result<Records, StoreError> {
    match fs::read(file_path(dir, namespace)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| err("corrupt store file", e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Records::new()),
        Err(e) => Err(err("failed reading store file", e)),
    }
}

fn write_file(dir: &std::path::Path, namespace: &str, records: &Records) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec(records).map_err(|e| err("failed encoding records", e))?;
    fs::create_dir_all(dir).map_err(|e| err("failed creating store directory", e))?;
    let temp = dir.join(format!(".{namespace}-{}.tmp", uuid::Uuid::new_v4()));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    // Records include webhook signing secrets: owner access only.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&temp)
        .and_then(|mut file| file.write_all(&bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&temp, file_path(dir, namespace)))
        .map_err(|e| {
            let _ = fs::remove_file(&temp);
            err("failed writing store file", e)
        })
}

#[cfg(not(test))]
static GLOBAL: Lazy<Result<DurableStore, StoreError>> = Lazy::new(DurableStore::from_env);

/// Unit tests use a throwaway directory, whatever the environment says.
#[cfg(test)]
static GLOBAL: Lazy<Result<DurableStore, StoreError>> = Lazy::new(|| {
    Ok(DurableStore::files(std::env::temp_dir().join(format!(
        "atomicip-test-{}",
        uuid::Uuid::new_v4()
    ))))
});

/// The process-wide store, configured from the environment on first use.
pub fn global() -> Result<&'static DurableStore, StoreError> {
    GLOBAL.as_ref().map_err(Clone::clone)
}

/// A fresh directory for tests that reopen a store to simulate a restart.
#[cfg(test)]
pub(crate) fn test_dir() -> PathBuf {
    std::env::temp_dir().join(format!("atomicip-restart-{}", uuid::Uuid::new_v4()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Increment a counter from several threads through two store handles.
    fn concurrent_increments(a: &DurableStore, b: &DurableStore) {
        std::thread::scope(|scope| {
            for store in [a, b, a, b] {
                scope.spawn(move || {
                    for _ in 0..5 {
                        store
                            .update::<_, StoreError>("counters", "n", |current| {
                                let n: u32 = current.map_or(0, |v| v.parse().unwrap());
                                Ok((Some((n + 1).to_string()), ()))
                            })
                            .unwrap();
                    }
                });
            }
        });
        assert_eq!(a.get("counters", "n").unwrap().as_deref(), Some("20"));
    }

    fn exercise(store: &DurableStore) {
        store.put("things", "a", "1".to_string()).unwrap();
        store.put("things", "b", "2".to_string()).unwrap();
        assert_eq!(store.all("things").unwrap().len(), 2);
        assert!(store.remove("things", "a").unwrap());
        assert!(!store.remove("things", "a").unwrap());
        assert_eq!(store.get("things", "a").unwrap(), None);
        assert_eq!(store.get("things", "b").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn file_records_survive_reopening() {
        let dir = test_dir();
        exercise(&DurableStore::files(&dir));
        let reopened = DurableStore::files(&dir);
        assert_eq!(reopened.get("things", "b").unwrap().as_deref(), Some("2"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_updates_are_not_lost_between_threads() {
        let dir = test_dir();
        let store = DurableStore::files(&dir);
        concurrent_increments(&store, &store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn corrupt_file_is_an_error_and_is_left_alone() {
        let dir = test_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(file_path(&dir, "things"), b"not json").unwrap();
        let store = DurableStore::files(&dir);
        assert!(store.put("things", "a", "1".to_string()).is_err());
        assert_eq!(fs::read(file_path(&dir, "things")).unwrap(), b"not json");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Runs where a Redis server is configured, as in CI. Two handles stand in
    /// for two replicas.
    #[test]
    fn redis_records_are_shared_between_replicas() {
        let Ok(url) = std::env::var("REDIS_URL") else {
            eprintln!("REDIS_URL not set: skipping");
            return;
        };
        let prefix = format!("atomicip:test:{}:", uuid::Uuid::new_v4());
        let a = DurableStore::redis(&url, &prefix).unwrap();
        let b = DurableStore::redis(&url, &prefix).unwrap();

        exercise(&a);
        assert_eq!(b.get("things", "b").unwrap().as_deref(), Some("2"));
        concurrent_increments(&a, &b);

        a.clear("things").unwrap();
        a.clear("counters").unwrap();
        assert!(b.all("things").unwrap().is_empty());
    }
}
