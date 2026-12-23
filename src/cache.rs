//! Incremental OpenCode usage cache.
//!
//! Python re-reads the whole 32-day window on every frame. The Rust port keeps
//! the parsed [`UsageRow`]s in `usage-cache.json` and reads only rows newer
//! than the watermark, with a 15-minute lookback for late writes, a recurring
//! reconcile pass for updated rows, and a daily all-time Kimi recount.
//!
//! `refresh` is safe across processes: it takes `flock(LOCK_EX)` on
//! `usage-cache.json.lock`, waits at most two seconds, and then works on the
//! cache it can read. The cache is replaced atomically through `.tmp` plus
//! rename, so a reader never sees a partial file.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::paths::Paths;
use crate::types::{Tokens, UsageRow};
use crate::usage::{self, RowPred};

/// Bumped whenever the on-disk cache shape changes; a mismatch forces a
/// full rebuild.
pub const SCHEMA: u32 = 2;

/// Rows older than this are dropped; the loaders only look back 32 days.
const WINDOW_MS: i64 = 32 * 86_400_000;
/// Late writes are caught by re-reading this much before the watermark.
const LOOKBACK_MS: i64 = 900_000;
/// `time_updated` can rise on an already-cached row; reconcile this often.
const RECONCILE_MS: i64 = 15_000;
/// The all-time Kimi map has no window, so it is rebuilt daily.
const KIMI_RECOUNT_MS: i64 = 86_400_000;
/// Longest a writer waits for another process before continuing unlocked.
const LOCK_TIMEOUT: Duration = Duration::from_secs(2);

/// One all-time Kimi row: the tokens and the database's own recorded cost.
///
/// The map has no time window, so a row that aged out of the 32-day cache still
/// contributes both. `db_cost` is what the `session_message` row recorded, kept
/// so [`crate::usage::kimi_all_time_from_map`] can reproduce the database-direct
/// total instead of reporting zero.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KimiEntry {
    /// Token counters recorded on the row.
    pub tokens: Tokens,
    /// Database `cost`, from the top-level field or `tokens.cost`.
    pub db_cost: f64,
}

/// One `usage-cache.json` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CacheFile {
    /// [`SCHEMA`] when the file was written.
    pub schema: u32,
    /// Absolute database path this cache was built from.
    pub db_path: String,
    /// Newest `time_created` already parsed.
    pub watermark_ms: i64,
    /// When the last full-or-reconcile scan of updated rows ran.
    pub reconciled_ms: i64,
    /// Parsed rows inside the 32-day window.
    pub rows: Vec<UsageRow>,
    /// All-time Kimi tokens and cost by row id, so the total has no time window.
    pub kimi_all_time: BTreeMap<String, KimiEntry>,
    /// When the Kimi map was last rebuilt.
    pub kimi_checked_ms: i64,
}

/// Absolute path of `usage-cache.json` under the resolved state directory.
pub fn cache_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join("usage-cache.json")
}

/// Path of the cache that is written before the atomic rename.
fn tmp_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join("usage-cache.json.tmp")
}

/// Path of the cross-process lock file.
fn lock_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join("usage-cache.json.lock")
}

/// Reads the cache, returning `None` for a missing, malformed, or foreign
/// file so callers rebuild from scratch.
pub fn read_cache(paths: &Paths) -> Option<CacheFile> {
    let text = std::fs::read_to_string(cache_path(paths)).ok()?;
    let cache: CacheFile = serde_json::from_str(&text).ok()?;
    if cache.schema != SCHEMA {
        return None;
    }
    Some(cache)
}

/// Writes `cache` through `usage-cache.json.tmp` and renames it into place.
pub fn write_cache(paths: &Paths, cache: &CacheFile) -> std::io::Result<()> {
    std::fs::create_dir_all(&paths.state_dir)?;
    let tmp = tmp_path(paths);
    let text = serde_json::to_string(cache)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    {
        let mut file = File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, cache_path(paths))?;
    Ok(())
}

/// Holds an exclusive advisory lock until dropped.
struct CacheLock {
    file: File,
}

impl Drop for CacheLock {
    fn drop(&mut self) {
        // SAFETY: `file` owns a valid descriptor for this guard's lifetime.
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

/// Takes `flock(LOCK_EX)`, polling `LOCK_NB` for at most [`LOCK_TIMEOUT`].
///
/// Returns `None` when the lock file cannot be created or the wait elapses;
/// the caller then continues without the lock rather than blocking a frame.
fn take_lock(paths: &Paths) -> Option<CacheLock> {
    std::fs::create_dir_all(&paths.state_dir).ok()?;
    let file = File::create(lock_path(paths)).ok()?;
    let fd = file.as_raw_fd();
    let deadline = Instant::now() + LOCK_TIMEOUT;
    loop {
        // SAFETY: `fd` is valid and `flock` only touches kernel lock state.
        let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            return Some(CacheLock { file });
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Full parse of the 32-day window from `db`.
fn full_rows(db: &Path, cutoff_ms: i64) -> Vec<UsageRow> {
    usage::read_rows(db, cutoff_ms, RowPred::All)
}

/// Rebuilds the all-time Kimi map: one entry per Kimi row id, with the tokens
/// and the database cost the row recorded.
fn kimi_map(db: &Path) -> BTreeMap<String, KimiEntry> {
    let mut map = BTreeMap::new();
    for row in usage::read_rows(db, i64::MIN, RowPred::KimiLike) {
        if row.model != usage::KIMI_MODEL {
            continue;
        }
        map.insert(
            row.id.clone(),
            KimiEntry {
                tokens: row.tokens.clone(),
                db_cost: row.cost,
            },
        );
    }
    map
}

/// Inserts or replaces cached rows by id, keeping the cache ordered by
/// `time_created` like the SQL the loaders use.
fn upsert(rows: &mut Vec<UsageRow>, incoming: Vec<UsageRow>) {
    for row in incoming {
        match rows.iter_mut().find(|cached| cached.id == row.id) {
            Some(cached) => *cached = row,
            None => rows.push(row),
        }
    }
    rows.sort_by(|left, right| {
        left.created_ms
            .cmp(&right.created_ms)
            .then_with(|| left.id.cmp(&right.id))
    });
}

/// Refreshes the cache and returns the rows inside the 32-day window.
///
/// A missing, corrupt, or foreign-path cache triggers a full load. Otherwise
/// the read starts at `max(watermark_ms - 15 min, now_ms - 32 d)`; a reconcile
/// scan runs when the last one is at least 15 s old, and the Kimi map is
/// rebuilt when the last recount is at least a day old.
pub fn refresh(paths: &Paths, now_ms: i64) -> Vec<UsageRow> {
    refresh_all(paths, now_ms).rows
}

/// Refreshes the cache and returns it with both the windowed rows and the
/// all-time Kimi map, so a caller can build a frame without touching SQLite.
pub fn refresh_all(paths: &Paths, now_ms: i64) -> CacheFile {
    let _lock = take_lock(paths);
    let db = &paths.opencode_db;
    let db_path = db.to_string_lossy().to_string();
    let cutoff_ms = now_ms - WINDOW_MS;

    let existing = read_cache(paths).filter(|cache| cache.db_path == db_path);
    let mut cache = match existing {
        None => CacheFile {
            schema: SCHEMA,
            db_path,
            watermark_ms: 0,
            reconciled_ms: now_ms,
            rows: full_rows(db, cutoff_ms),
            kimi_all_time: kimi_map(db),
            kimi_checked_ms: now_ms,
        },
        Some(mut cache) => {
            let since_ms = (cache.watermark_ms - LOOKBACK_MS).max(cutoff_ms);
            upsert(&mut cache.rows, full_rows(db, since_ms));
            if now_ms - cache.reconciled_ms >= RECONCILE_MS {
                let updated =
                    usage::read_rows(db, cutoff_ms, RowPred::UpdatedAfter(cache.reconciled_ms));
                upsert(&mut cache.rows, updated);
                cache.reconciled_ms = now_ms;
            }
            if now_ms - cache.kimi_checked_ms >= KIMI_RECOUNT_MS {
                cache.kimi_all_time = kimi_map(db);
                cache.kimi_checked_ms = now_ms;
            }
            cache
        }
    };

    cache.rows.retain(|row| row.created_ms > cutoff_ms);
    if let Some(newest) = cache.rows.iter().map(|row| row.created_ms).max() {
        cache.watermark_ms = cache.watermark_ms.max(newest);
    }
    let _ = write_cache(paths, &cache);
    cache
}
