//! Claude Code JSONL usage loader with a per-file byte-offset cache.
//! owned by card usage-claude
//!
//! Ports `load_claude_usage` and `_claude_token_cost` from
//! `dot_local/bin/executable_ai-pace`. Each `.jsonl` file under the projects
//! root contributes at most one event per assistant message id, deduplicated
//! across the whole tree in walk order, then sorted by timestamp.
//!
//! `claude-usage-cache.json` keeps the byte offset and parsed events per file,
//! so a warm refresh reads only appended bytes. Event records keep the Python
//! dedup key because deduplication spans files: replaying cached events must
//! apply the same first-wins rule, not just the timestamp and cost.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths::Paths;
use crate::types::{ClaudeUsage, Event};

/// Cache file name, inside `paths.state_dir`.
const CACHE_NAME: &str = "claude-usage-cache.json";
/// Cache schema version; any other value means a full rebuild.
const CACHE_SCHEMA: u32 = 1;

/// One parsed assistant message: Python dedup key, epoch seconds and USD.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedEvent {
    pub key: String,
    pub ts: f64,
    pub cost: f64,
}

/// One cached file: size and mtime guard, consumed byte offset and events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    pub size: u64,
    pub mtime_ns: u64,
    pub offset: u64,
    pub events: Vec<CachedEvent>,
}

/// On-disk cache document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cache {
    pub schema: u32,
    pub files: BTreeMap<String, FileEntry>,
    /// Directory mtimes from the last walk, so an unchanged tree skips `read_dir`.
    #[serde(default)]
    pub dirs: BTreeMap<String, u64>,
    /// JSONL paths in Python `os.walk` order from the last walk.
    #[serde(default)]
    pub order: Vec<String>,
}

impl Cache {
    fn empty() -> Self {
        Self {
            schema: CACHE_SCHEMA,
            files: BTreeMap::new(),
            dirs: BTreeMap::new(),
            order: Vec::new(),
        }
    }
}

/// Loads local Claude Code assistant usage through the offset cache.
///
/// `now` mirrors the Python signature; the loader itself does not filter by
/// time, and `claude_local_pace` applies the windows later.
pub fn load(paths: &Paths, now: f64) -> ClaudeUsage {
    let _ = now;
    if !paths.claude_projects.is_dir() {
        return ClaudeUsage {
            available: false,
            events: Vec::new(),
        };
    }

    let previous = read_cache(&paths.state_dir);
    let (files, dirs, order) = collect_jsonl(&paths.claude_projects, &previous);
    let (usage, mut cache, dirty) = load_files(&files, &previous);
    cache.dirs = dirs;
    cache.order = order
        .into_iter()
        .filter(|path| cache.files.contains_key(path))
        .collect();
    let dirty = dirty || cache.dirs != previous.dirs || cache.order != previous.order;
    if dirty {
        let _ = write_cache(&paths.state_dir, &cache);
    }
    usage
}

/// Parses the tree, reusing cached file entries where they still apply.
/// Returns whether the cache differs from `previous` and needs rewriting.
fn load_files(files: &[PathBuf], previous: &Cache) -> (ClaudeUsage, Cache, bool) {
    let mut seen = HashSet::new();
    let mut events: Vec<Event> = Vec::new();
    let mut next = Cache::empty();
    let mut dirty = false;

    for path in files {
        let Ok(meta) = fs::metadata(path) else {
            continue;
        };
        let size = meta.len();
        let mtime_ns = mtime_ns(&meta);
        let key = path.to_string_lossy().into_owned();
        let prev = previous.files.get(&key);
        let entry = match prev {
            Some(prev) if prev.size == size && prev.mtime_ns == mtime_ns => {
                (*prev).clone()
            }
            Some(prev) if size > prev.size && prev.offset <= size => {
                // Append: keep parsed events and read only the new tail.
                let Some(tail) = parse_range(path, prev.offset) else {
                    continue;
                };
                let mut entry = (*prev).clone();
                entry.events.extend(tail);
                entry.size = size;
                entry.mtime_ns = mtime_ns;
                entry.offset = size;
                entry
            }
            // New file, rewritten in place or truncated: parse from byte 0.
            _ => {
                let Some(all) = parse_range(path, 0) else {
                    continue;
                };
                FileEntry {
                    size,
                    mtime_ns,
                    offset: size,
                    events: all,
                }
            }
        };
        if prev != Some(&entry) {
            dirty = true;
        }
        for event in &entry.events {
            if seen.insert(event.key.clone()) {
                events.push([event.ts, event.cost]);
            }
        }
        next.files.insert(key, entry);
    }
    if next.files.len() != previous.files.len() {
        dirty = true;
    }

    events.sort_by(|left, right| {
        left[0]
            .partial_cmp(&right[0])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(
                left[1]
                    .partial_cmp(&right[1])
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
    });

    (
        ClaudeUsage {
            available: true,
            events,
        },
        next,
        dirty,
    )
}

/// Collects `.jsonl` files in Python `os.walk` top-down order with each
/// directory's files and subdirectories sorted by name. Reuses the cached
/// order when every recorded directory mtime is unchanged and old enough
/// that a same-tick child write cannot hide behind coarse timestamps.
fn collect_jsonl(
    root: &Path,
    previous: &Cache,
) -> (Vec<PathBuf>, BTreeMap<String, u64>, Vec<String>) {
    if !previous.dirs.is_empty() && !previous.order.is_empty() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos() as u64)
            .unwrap_or(0);
        let fresh_enough = now.saturating_sub(2_000_000_000);
        let unchanged = previous.dirs.iter().all(|(dir, recorded)| {
            *recorded <= fresh_enough
                && fs::metadata(dir)
                    .ok()
                    .is_some_and(|meta| mtime_ns(&meta) == *recorded)
        });
        if unchanged {
            let files = previous.order.iter().map(PathBuf::from).collect();
            return (files, previous.dirs.clone(), previous.order.clone());
        }
    }
    let mut files = Vec::new();
    let mut dirs = BTreeMap::new();
    let mut order = Vec::new();
    walk(root, &mut files, &mut dirs, &mut order);
    (files, dirs, order)
}

fn walk(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    dirs_seen: &mut BTreeMap<String, u64>,
    order: &mut Vec<String>,
) {
    if let Ok(meta) = fs::metadata(dir) {
        dirs_seen.insert(dir.to_string_lossy().into_owned(), mtime_ns(&meta));
    }
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            dirs.push(path);
        } else {
            files.push(path);
        }
    }
    files.sort();
    dirs.sort();
    for path in files {
        let is_jsonl = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".jsonl"));
        if is_jsonl {
            order.push(path.to_string_lossy().into_owned());
            out.push(path);
        }
    }
    for path in dirs {
        walk(&path, out, dirs_seen, order);
    }
}

/// Reads bytes from `offset` to EOF and parses each line.
///
/// `None` means the file could not be opened or read, which Python treats as
/// a skipped file.
fn parse_range(path: &Path, offset: u64) -> Option<Vec<CachedEvent>> {
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut events = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.trim().is_empty() {
            continue;
        }
        if let Some(event) = parse_line(path, line) {
            events.push(event);
        }
    }
    Some(events)
}

/// Parses one JSONL line into a cached event, or `None` when the line is not
/// a usable assistant message.
fn parse_line(path: &Path, line: &str) -> Option<CachedEvent> {
    let value: Value = serde_json::from_str(line).ok()?;
    let obj = value.as_object()?;
    if obj.get("type").and_then(Value::as_str) != Some("assistant") {
        return None;
    }
    let message = obj.get("message")?.as_object()?;
    let usage = message.get("usage")?;
    if !truthy(usage) {
        return None;
    }
    let model = message.get("model").and_then(Value::as_str).unwrap_or("");
    if model == "<synthetic>" {
        return None;
    }
    let ts = parse_ts(obj.get("timestamp")?)?;

    // Python: msg_id = msg.get("id") or (path, obj.get("uuid")), then a set
    // membership test. Prefixed keys keep an id from colliding with the tuple
    // fallback while still matching Python's first-wins dedup.
    let key = match message.get("id").filter(|id| truthy(id)) {
        Some(id) => format!("id:{id}"),
        None => format!(
            "fallback:{}\u{0}{}",
            path.display(),
            obj.get("uuid")
                .map(Value::to_string)
                .unwrap_or_else(|| "null".to_string())
        ),
    };
    Some(CachedEvent {
        key,
        ts,
        cost: token_cost(model, usage),
    })
}

/// `_claude_token_cost`: per-family USD per million tokens.
fn token_cost(model: &str, usage: &Value) -> f64 {
    let model = model.to_lowercase();
    let (input, cache_read, cache_write, output) = if model.contains("opus") {
        (15.0, 1.5, 18.75, 75.0)
    } else if model.contains("haiku") {
        (1.0, 0.1, 1.25, 5.0)
    } else {
        (3.0, 0.3, 3.75, 15.0)
    };
    let counter = |key: &str| usage.get(key).and_then(Value::as_f64).unwrap_or(0.0);
    (counter("input_tokens") * input
        + counter("cache_read_input_tokens") * cache_read
        + counter("cache_creation_input_tokens") * cache_write
        + counter("output_tokens") * output)
        / 1e6
}

/// `parse_ts`: ISO 8601 to epoch seconds, naive values read as UTC.
fn parse_ts(value: &Value) -> Option<f64> {
    let text = value.as_str()?;
    let text = text.replace('Z', "+00:00");
    if let Ok(ts) = chrono::DateTime::parse_from_rfc3339(&text) {
        return Some(seconds(&ts));
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(ts) = chrono::NaiveDateTime::parse_from_str(&text, format) {
            return Some(seconds(&ts.and_utc()));
        }
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(&text, "%Y-%m-%d") {
        return Some(seconds(&date.and_hms_opt(0, 0, 0)?.and_utc()));
    }
    None
}

fn seconds<Tz: chrono::TimeZone>(ts: &chrono::DateTime<Tz>) -> f64 {
    ts.timestamp() as f64 + f64::from(ts.timestamp_subsec_nanos()) / 1e9
}

/// Python truthiness for a JSON value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_none_or(|number| number != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(entries) => !entries.is_empty(),
    }
}

/// Reads the cache; a missing, unparsable or foreign document is empty.
fn read_cache(state_dir: &Path) -> Cache {
    let path = state_dir.join(CACHE_NAME);
    let Ok(text) = fs::read_to_string(&path) else {
        return Cache::empty();
    };
    match serde_json::from_str::<Cache>(&text) {
        Ok(cache) if cache.schema == CACHE_SCHEMA => cache,
        _ => Cache::empty(),
    }
}

/// Replaces the cache atomically; write failures are not fatal for a refresh.
fn write_cache(state_dir: &Path, cache: &Cache) -> std::io::Result<()> {
    fs::create_dir_all(state_dir)?;
    let path = state_dir.join(CACHE_NAME);
    let tmp = state_dir.join(format!("{CACHE_NAME}.tmp"));
    let text = serde_json::to_string(cache).map_err(std::io::Error::other)?;
    fs::write(&tmp, text)?;
    fs::rename(&tmp, &path)
}

fn mtime_ns(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| {
            time.duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|elapsed| elapsed.as_nanos() as u64)
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(timestamp: &str, message: &str) -> String {
        format!("{{\"type\":\"assistant\",\"timestamp\":\"{timestamp}\",\"message\":{message}}}")
    }

    #[test]
    fn timestamp_forms_match_python() {
        let utc = parse_ts(&Value::from("2026-12-15T14:00:00Z")).expect("Z form");
        assert_eq!(utc, 1797343200.0);
        let offset = parse_ts(&Value::from("2026-12-15T14:00:00+00:00")).expect("offset form");
        assert_eq!(offset, utc);
        let naive = parse_ts(&Value::from("2026-12-15T14:00:00")).expect("naive form");
        assert_eq!(naive, utc);
        let fraction = parse_ts(&Value::from("2026-12-15T14:00:00.500000Z")).expect("fraction");
        assert!((fraction - (utc + 0.5)).abs() < 1e-6);
        assert_eq!(parse_ts(&Value::from("not-a-timestamp")), None);
        assert_eq!(parse_ts(&Value::from(12)), None);
    }

    #[test]
    fn unusable_lines_are_skipped() {
        let path = Path::new("/tmp/x/project/one.jsonl");
        let usage = "\"usage\":{\"input_tokens\":1000}";
        let synthetic = line(
            "2026-12-15T14:00:00+00:00",
            &format!("{{\"id\":\"s\",\"model\":\"<synthetic>\",{usage}}}"),
        );
        assert_eq!(parse_line(path, &synthetic), None);
        let empty_usage = line(
            "2026-12-15T14:00:00+00:00",
            "{\"id\":\"e\",\"model\":\"claude-sonnet-5-5\",\"usage\":{}}",
        );
        assert_eq!(parse_line(path, &empty_usage), None);
        let no_message = "{\"type\":\"user\",\"timestamp\":\"2026-12-15T14:00:00+00:00\"}";
        assert_eq!(parse_line(path, no_message), None);
    }

    #[test]
    fn missing_id_falls_back_to_uuid_and_path() {
        let path = Path::new("/tmp/x/project/one.jsonl");
        let message = "{\"model\":\"claude-sonnet-5-5\",\"usage\":{\"input_tokens\":1000}}";
        let first = line("2026-12-15T14:00:00+00:00", message).replace(
            "\"type\":\"assistant\"",
            "\"type\":\"assistant\",\"uuid\":\"u-1\"",
        );
        let event = parse_line(path, &first).expect("uuid fallback parses");
        assert_eq!(event.key, "fallback:/tmp/x/project/one.jsonl\u{0}\"u-1\"");
        let other = Path::new("/tmp/x/project/two.jsonl");
        let same_uuid = line("2026-12-15T14:00:00+00:00", message).replace(
            "\"type\":\"assistant\"",
            "\"type\":\"assistant\",\"uuid\":\"u-1\"",
        );
        let other_event = parse_line(other, &same_uuid).expect("uuid fallback parses");
        assert_ne!(event.key, other_event.key, "fallback key includes the path");
        let same_path = parse_line(path, &same_uuid).expect("uuid fallback parses");
        assert_eq!(event.key, same_path.key, "same path and uuid dedup");
    }
}
