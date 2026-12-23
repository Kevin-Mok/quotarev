//! Incremental OpenCode usage cache.
//!
//! Python re-reads the whole 32-day window on every frame. The Rust port keeps
//! the parsed [`UsageRow`]s in `usage-cache.json` and reads only rows newer
//! than the watermark, with a 15-minute lookback for late writes, a recurring
//! reconcile pass for updated rows, and a daily all-time Kimi recount.
//!
//! A compact `usage-cache.bin` mirror, keyed by the JSON file's length and
//! mtime, speeds warm reads; a stale or missing mirror falls back to the JSON
//! document.
//!
//! `refresh` is safe across processes: it takes `flock(LOCK_EX)` on
//! `usage-cache.json.lock`, waits at most two seconds, and then works on the
//! cache it can read. The cache is replaced atomically through `.tmp` plus
//! rename, so a reader never sees a partial file. An unchanged refresh skips
//! rewriting both files.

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
pub const SCHEMA: u32 = 3;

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

/// Compact binary mirror of the JSON cache, keyed by the JSON file's length
/// and mtime so a stale or externally edited JSON always wins.
fn binary_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join("usage-cache.bin")
}

fn binary_tmp_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join("usage-cache.bin.tmp")
}

fn mtime_ns(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| {
            time.duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|elapsed| elapsed.as_nanos() as u64)
        })
        .unwrap_or(0)
}

/// Reads the cache, returning `None` for a missing, malformed, or foreign
/// file so callers rebuild from scratch.
pub fn read_cache(paths: &Paths) -> Option<CacheFile> {
    if let Some(cache) = read_binary(paths) {
        return Some(cache);
    }
    let text = std::fs::read_to_string(cache_path(paths)).ok()?;
    let cache: CacheFile = serde_json::from_str(&text).ok()?;
    if cache.schema != SCHEMA {
        return None;
    }
    Some(cache)
}

/// Writes `cache` through `usage-cache.json.tmp` and renames it into place;
/// the binary mirror is refreshed beside it for fast warm reads.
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
    let target = cache_path(paths);
    std::fs::rename(&tmp, &target)?;
    if let Ok(meta) = std::fs::metadata(&target) {
        let _ = write_binary(paths, cache, meta.len(), mtime_ns(&meta));
    }
    Ok(())
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_f64(out: &mut Vec<u8>, value: f64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, text: &str) -> Option<()> {
    let len = u32::try_from(text.len()).ok()?;
    put_u32(out, len);
    out.extend_from_slice(text.as_bytes());
    Some(())
}

fn put_option_str(out: &mut Vec<u8>, text: Option<&str>) -> Option<()> {
    match text {
        Some(text) => {
            out.push(1);
            put_str(out, text)
        }
        None => {
            out.push(0);
            Some(())
        }
    }
}

fn put_tokens(out: &mut Vec<u8>, tokens: &Tokens) {
    for value in [
        tokens.input,
        tokens.cache_read,
        tokens.cache_write,
        tokens.output,
        tokens.reasoning,
    ] {
        put_i64(out, value);
    }
}

fn write_binary(
    paths: &Paths,
    cache: &CacheFile,
    json_len: u64,
    json_mtime_ns: u64,
) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(1024 + cache.rows.len() * 96);
    out.extend_from_slice(b"AIPRSCB1");
    put_u64(&mut out, json_len);
    put_u64(&mut out, json_mtime_ns);
    put_u32(&mut out, cache.schema);
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "cache too large");
    put_str(&mut out, &cache.db_path).ok_or_else(invalid)?;
    put_i64(&mut out, cache.watermark_ms);
    put_i64(&mut out, cache.reconciled_ms);
    put_i64(&mut out, cache.kimi_checked_ms);
    put_u64(&mut out, cache.rows.len() as u64);
    for row in &cache.rows {
        put_str(&mut out, &row.id).ok_or_else(invalid)?;
        put_i64(&mut out, row.created_ms);
        put_i64(&mut out, row.updated_ms);
        put_str(&mut out, &row.model).ok_or_else(invalid)?;
        put_tokens(&mut out, &row.tokens);
        out.push(u8::from(row.tokens_present));
        put_f64(&mut out, row.cost);
        put_option_str(&mut out, row.finish.as_deref()).ok_or_else(invalid)?;
        put_str(&mut out, &row.error).ok_or_else(invalid)?;
        let flags = &row.raw_flags;
        let bits = u8::from(flags.free_usage_limit)
            | (u8::from(flags.free_limit) << 1)
            | (u8::from(flags.free_usage_limit_marker) << 2)
            | (u8::from(flags.kimi_k3_1_pro) << 3)
            | (u8::from(flags.deepseek_v4_1_flash) << 4)
            | (u8::from(flags.opendesign) << 5)
            | (u8::from(flags.deepseek_v4_1_flash_free) << 6);
        out.push(bits);
    }
    put_u64(&mut out, cache.kimi_all_time.len() as u64);
    for (id, entry) in &cache.kimi_all_time {
        put_str(&mut out, id).ok_or_else(invalid)?;
        put_tokens(&mut out, &entry.tokens);
        put_f64(&mut out, entry.db_cost);
    }
    let tmp = binary_tmp_path(paths);
    {
        let mut file = File::create(&tmp)?;
        file.write_all(&out)?;
    }
    std::fs::rename(&tmp, binary_path(paths))?;
    Ok(())
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(len)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn string(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        Some(String::from_utf8(bytes.to_vec()).ok()?)
    }

    fn option_string(&mut self) -> Option<Option<String>> {
        match self.u8()? {
            0 => Some(None),
            1 => Some(Some(self.string()?)),
            _ => None,
        }
    }

    fn tokens(&mut self) -> Option<Tokens> {
        Some(Tokens {
            input: self.i64()?,
            cache_read: self.i64()?,
            cache_write: self.i64()?,
            output: self.i64()?,
            reasoning: self.i64()?,
        })
    }
}

fn read_binary(paths: &Paths) -> Option<CacheFile> {
    let json_meta = std::fs::metadata(cache_path(paths)).ok()?;
    let bytes = std::fs::read(binary_path(paths)).ok()?;
    let mut cursor = Cursor { bytes: &bytes, at: 0 };
    if cursor.take(8)? != b"AIPRSCB1" {
        return None;
    }
    if cursor.u64()? != json_meta.len() || cursor.u64()? != mtime_ns(&json_meta) {
        return None;
    }
    let schema = cursor.u32()?;
    if schema != SCHEMA {
        return None;
    }
    let db_path = cursor.string()?;
    let watermark_ms = cursor.i64()?;
    let reconciled_ms = cursor.i64()?;
    let kimi_checked_ms = cursor.i64()?;
    let row_count = usize::try_from(cursor.u64()?).ok()?;
    if row_count > bytes.len() / 16 {
        return None;
    }
    let mut rows = Vec::with_capacity(row_count);
    for _ in 0..row_count {
        let id = cursor.string()?;
        let created_ms = cursor.i64()?;
        let updated_ms = cursor.i64()?;
        let model = cursor.string()?;
        let tokens = cursor.tokens()?;
        let tokens_present = match cursor.u8()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let cost = cursor.f64()?;
        let finish = cursor.option_string()?;
        let error = cursor.string()?;
        let bits = cursor.u8()?;
        if bits & 0x80 != 0 {
            return None;
        }
        let raw_flags = crate::types::RawFlags {
            free_usage_limit: bits & 1 != 0,
            free_limit: bits & 2 != 0,
            free_usage_limit_marker: bits & 4 != 0,
            kimi_k3_1_pro: bits & 8 != 0,
            deepseek_v4_1_flash: bits & 16 != 0,
            opendesign: bits & 32 != 0,
            deepseek_v4_1_flash_free: bits & 64 != 0,
        };
        rows.push(UsageRow {
            id,
            created_ms,
            updated_ms,
            model,
            tokens,
            tokens_present,
            cost,
            finish,
            error,
            raw_flags,
        });
    }
    let kimi_count = usize::try_from(cursor.u64()?).ok()?;
    if kimi_count > bytes.len() / 16 {
        return None;
    }
    let mut kimi_all_time = BTreeMap::new();
    for _ in 0..kimi_count {
        let id = cursor.string()?;
        let tokens = cursor.tokens()?;
        let db_cost = cursor.f64()?;
        kimi_all_time.insert(id, KimiEntry { tokens, db_cost });
    }
    if cursor.at != bytes.len() {
        return None;
    }
    Some(CacheFile {
        schema,
        db_path,
        watermark_ms,
        reconciled_ms,
        rows,
        kimi_all_time,
        kimi_checked_ms,
    })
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
/// `time_created` like the SQL the loaders use. Returns whether anything
/// changed, so an unchanged refresh can skip rewriting the cache.
fn upsert(rows: &mut Vec<UsageRow>, incoming: Vec<UsageRow>) -> bool {
    if incoming.is_empty() {
        return false;
    }
    let mut replacements: std::collections::HashMap<String, UsageRow> =
        std::collections::HashMap::with_capacity(incoming.len());
    for row in incoming {
        replacements.insert(row.id.clone(), row);
    }
    let mut changed = false;
    let mut needs_sort = false;
    let mut kept = Vec::with_capacity(rows.len() + replacements.len());
    for existing in rows.drain(..) {
        match replacements.remove(&existing.id) {
            Some(row) => {
                if row != existing {
                    if row.created_ms != existing.created_ms || row.id != existing.id {
                        needs_sort = true;
                    }
                    changed = true;
                }
                kept.push(row);
            }
            None => kept.push(existing),
        }
    }
    if !replacements.is_empty() {
        changed = true;
        needs_sort = true;
        kept.extend(replacements.into_values());
    }
    if needs_sort {
        kept.sort_by(|left, right| {
            left.created_ms
                .cmp(&right.created_ms)
                .then_with(|| left.id.cmp(&right.id))
        });
    }
    *rows = kept;
    changed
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
    let (mut cache, mut dirty) = match existing {
        None => (
            CacheFile {
                schema: SCHEMA,
                db_path,
                watermark_ms: 0,
                reconciled_ms: now_ms,
                rows: full_rows(db, cutoff_ms),
                kimi_all_time: kimi_map(db),
                kimi_checked_ms: now_ms,
            },
            true,
        ),
        Some(mut cache) => {
            let mut dirty = false;
            let since_ms = (cache.watermark_ms - LOOKBACK_MS).max(cutoff_ms);
            dirty |= upsert(&mut cache.rows, full_rows(db, since_ms));
            if now_ms - cache.reconciled_ms >= RECONCILE_MS {
                let updated =
                    usage::read_rows(db, cutoff_ms, RowPred::UpdatedAfter(cache.reconciled_ms));
                upsert(&mut cache.rows, updated);
                cache.reconciled_ms = now_ms;
                dirty = true;
            }
            if now_ms - cache.kimi_checked_ms >= KIMI_RECOUNT_MS {
                cache.kimi_all_time = kimi_map(db);
                cache.kimi_checked_ms = now_ms;
                dirty = true;
            }
            (cache, dirty)
        }
    };

    let before = cache.rows.len();
    cache.rows.retain(|row| row.created_ms > cutoff_ms);
    if cache.rows.len() != before {
        dirty = true;
    }
    if let Some(newest) = cache.rows.iter().map(|row| row.created_ms).max() {
        if newest > cache.watermark_ms {
            cache.watermark_ms = newest;
            dirty = true;
        }
    }
    if dirty {
        let _ = write_cache(paths, &cache);
    }
    cache
}
