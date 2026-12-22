//! History listing, revert and usage-history export.
//!
//! Ports Python `show_history`, `revert_last`, `_read_existing`,
//! `build_usage_history`, `export_usage_history` and `load_quota_payload`
//! from `dot_local/bin/executable_ai-pace` and `dot_local/bin/ai_pace_history.py`.
//!
//! Python's module constants become `paths.state_dir`, so a test home never
//! touches `~/.cache/ai-pace`. `build_usage_history` takes the quota payload as
//! an argument; `export_usage_history` can also take the existing ledger and
//! the database path so the golden cases inject every input.
//!
//! The private `abbrev_ds` copy mirrors `crate::context`'s contract; card
//! `wire` should switch `show_history` to `crate::context::abbrev_ds` once
//! card `context` merges. `token_cost` and the rate tables are local copies of
//! `ai_pace_benchmark` until card `build` ports `bench`. Ledger writes go
//! through `crate::backup::atomic_write`, and `revert_last` only reads the
//! `<state_dir>/backups/<stamp>/manifest.json` that `crate::backup::backup_file`
//! writes, so the backup format keeps one owner.
//! owned by card revert-history

use crate::backup::atomic_write;
use crate::paths::Paths;
use crate::types::Tokens;
use chrono::{LocalResult, NaiveDate, SecondsFormat, TimeZone, Utc};
use chrono_tz::America::Toronto;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const SCHEMA_VERSION: i64 = 1;
const FREE_MODEL: &str = "opencode/deepseek-v4.1-flash-free";
const FREE_SUCCESS_FINISHES: [&str; 3] = ["stop", "tool-calls", "length"];
const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
const KIMI_MODEL: &str = "opencode-go/kimi-k3.1-pro";
const MINIMAX_M4: &str = "opencode-go/minimax-m4";
const QUOTA_FIELDS: [&str; 7] = [
    "go_5h_pct",
    "go_7d_pct",
    "go_30d_pct",
    "claude_5h_pct",
    "claude_7d_pct",
    "zai_7d_pct",
    "codex_30d_pct",
];
const QUOTA_WINDOWS: [(&str, &str, &[&str]); 7] = [
    ("go_5h_pct", "opencode-go", &["rolling", "five_hour"]),
    ("go_7d_pct", "opencode-go", &["weekly", "seven_day"]),
    ("go_30d_pct", "opencode-go", &["monthly", "thirty_day"]),
    ("claude_5h_pct", "claude", &["five_hour"]),
    ("claude_7d_pct", "claude", &["seven_day"]),
    ("zai_7d_pct", "zai", &["weekly", "seven_day"]),
    (
        "codex_30d_pct",
        "codex",
        &[
            "weekly",
            "window:720h",
            "monthly",
            "thirty_day",
            "seven_day",
        ],
    ),
];
/// USD per 1M tokens, copied from `ai_pace_benchmark`. The constructor keeps
/// Python's dict order: input, cache_read, output, cache_write.
const KIMI_RATES: Rates = Rates::new(2.00, 0.20, 10.00, 2.00);
const MINIMAX_RATES: Rates = Rates::new(0.80, 0.05, 3.10, 0.80);
const DEEPSEEK_FLASH_RATES: Rates = Rates::new(0.15, 0.003, 0.60, 0.15);
const ZERO_RATES: Rates = Rates::new(0.0, 0.0, 0.0, 0.0);
const GLM_53_RATES: Rates = Rates::new(0.56, 0.104, 1.76, 0.56);
const GLM_53_FLASH_RATES: Rates = Rates::new(0.15, 0.03, 0.50, 0.15);
const GEMINI_4_ARGON_RATES: Rates = Rates::new(4.0, 0.2, 20.0, 4.0);

/// USD rates per million tokens for one model.
#[derive(Clone, Copy)]
struct Rates {
    input: f64,
    cache_read: f64,
    output: f64,
    cache_write: f64,
}

impl Rates {
    const fn new(input: f64, cache_read: f64, output: f64, cache_write: f64) -> Self {
        Self {
            input,
            cache_read,
            output,
            cache_write,
        }
    }
}

/// Python `GO_MODEL_RATES`; every other model bills at `ZERO_RATES`.
fn go_model_rates(model: &str) -> Rates {
    match model {
        GO_FLASH => DEEPSEEK_FLASH_RATES,
        KIMI_MODEL => KIMI_RATES,
        MINIMAX_M4 => MINIMAX_RATES,
        "opencode-go/glm-5.3" => GLM_53_RATES,
        "opencode-go/glm-5.3-flash" => GLM_53_FLASH_RATES,
        "opencode-go/gemini-4-argon" => GEMINI_4_ARGON_RATES,
        _ => ZERO_RATES,
    }
}

/// Python `ai_pace_benchmark.token_cost`.
fn token_cost(tokens: &Tokens, rates: Rates) -> f64 {
    (tokens.input as f64 * rates.input
        + tokens.cache_read as f64 * rates.cache_read
        + tokens.cache_write as f64 * rates.cache_write
        + (tokens.output + tokens.reasoning) as f64 * rates.output)
        / 1_000_000.0
}

/// Python `round(x, places)`: formatting to the decimal is the faithful port.
fn py_round(value: f64, places: usize) -> f64 {
    format!("{value:.places$}").parse::<f64>().unwrap_or(value)
}

/// `history.jsonl` under the state dir.
fn history_file(paths: &Paths) -> PathBuf {
    paths.state_dir.join("history.jsonl")
}

/// `backups/` under the state dir.
fn backup_dir(paths: &Paths) -> PathBuf {
    paths.state_dir.join("backups")
}

// ---------- history ----------

/// Python `show_history`: list every recorded change, or the empty message.
pub fn show_history(paths: &Paths) -> io::Result<u32> {
    let mut out = io::stdout();
    show_history_to(paths, &mut out)
}

/// `show_history` into an arbitrary writer, for golden tests.
pub fn show_history_to(paths: &Paths, out: &mut dyn Write) -> io::Result<u32> {
    let path = history_file(paths);
    if !path.is_file() {
        writeln!(out, "No ai-pace changes recorded.")?;
        return Ok(0);
    }
    let text = fs::read_to_string(&path)?;
    for line in text.lines() {
        let record: Value = match serde_json::from_str(line) {
            Ok(record) => record,
            Err(_) => continue,
        };
        let rendered = format!(
            "{}  {:<16} {}  {}",
            py_str(record.get("ts").unwrap_or(&Value::Null)),
            py_str(record.get("knob").unwrap_or(&Value::Null)),
            py_str(record.get("path").unwrap_or(&Value::Null)),
            py_json_unquote(record.get("detail").unwrap_or(&Value::Null)),
        );
        writeln!(out, "{}", abbrev_ds(&rendered))?;
    }
    Ok(0)
}

// ---------- revert ----------

/// Python `revert_last`: restore the newest backup batch's files.
pub fn revert_last(paths: &Paths) -> io::Result<u32> {
    let mut out = io::stdout();
    revert_last_to(paths, &mut out)
}

/// `revert_last` into an arbitrary writer, for golden tests.
pub fn revert_last_to(paths: &Paths, out: &mut dyn Write) -> io::Result<u32> {
    let root = backup_dir(paths);
    if !root.is_dir() {
        writeln!(out, "No backups to revert.")?;
        return Ok(1);
    }
    let mut batches: Vec<String> = Vec::new();
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if entry.path().is_dir() {
            batches.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    batches.sort();
    let latest = match batches.last() {
        Some(latest) => latest.clone(),
        None => {
            writeln!(out, "No backups to revert.")?;
            return Ok(1);
        }
    };
    let batch = root.join(&latest);
    let manifest_path = batch.join("manifest.json");
    let manifest: Value = match fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
    {
        Some(manifest) => manifest,
        None => {
            writeln!(
                out,
                "Latest backup manifest unreadable: {}",
                manifest_path.display()
            )?;
            return Ok(1);
        }
    };
    let mut restored = 0;
    let entries = manifest
        .get("files")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for entry in &entries {
        let path = py_str(entry.get("path").unwrap_or(&Value::Null));
        let src = batch.join(py_str(entry.get("backup").unwrap_or(&Value::Null)));
        let existed = entry.get("existed").map(truthy).unwrap_or(true);
        if existed {
            if !src.is_file() {
                writeln!(out, "Missing backup payload: {}", src.display())?;
                return Ok(1);
            }
            let target = Path::new(&path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&src, target)?;
            copy_mtime(&src, target)?;
            restored += 1;
        } else if Path::new(&path).exists() {
            fs::remove_file(&path)?;
            restored += 1;
        }
    }
    writeln!(
        out,
        "Restored {} file(s) from latest backup {}.",
        restored, latest
    )?;
    Ok(if restored > 0 { 0 } else { 1 })
}

/// `shutil.copy2`'s second half: `fs::copy` already copies permission bits,
/// so carry the source mtime across too.
fn copy_mtime(src: &Path, dst: &Path) -> io::Result<()> {
    let modified = match src.metadata().and_then(|meta| meta.modified()) {
        Ok(modified) => modified,
        Err(_) => return Ok(()),
    };
    fs::OpenOptions::new()
        .write(true)
        .open(dst)?
        .set_modified(modified)
}

// ---------- usage history ----------

/// `existing` daily buckets: day -> `quota_eod`.
fn existing_daily(existing: Option<&Value>) -> Map<String, Value> {
    existing
        .and_then(|value| value.get("daily"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// One `models` bucket.
#[derive(Clone, Default)]
struct ModelBucket {
    steps: i64,
    uncached_in: i64,
    cached_in: i64,
    out: i64,
    est_allowance_usd: f64,
}

/// One `free_pool` bucket.
#[derive(Clone, Default)]
struct PoolBucket {
    steps: i64,
    tokens: i64,
    exhaustion_hits: i64,
}

/// One free-limit event, in the order Python emits it.
#[derive(Clone, Debug)]
struct Event {
    timestamp_utc: String,
    retry_after_ms: i64,
    free_steps_before_hit: i64,
    free_tokens_before_hit: i64,
}

impl Event {
    fn key(&self) -> (String, i64) {
        (self.timestamp_utc.clone(), self.retry_after_ms)
    }

    fn value(&self) -> Value {
        obj([
            (
                "free_steps_before_hit",
                Value::from(self.free_steps_before_hit),
            ),
            (
                "free_tokens_before_hit",
                Value::from(self.free_tokens_before_hit),
            ),
            ("retry_after_ms", Value::from(self.retry_after_ms)),
            ("timestamp_utc", Value::String(self.timestamp_utc.clone())),
        ])
    }
}

/// Python `round`-safe Toronto date string `"%Y-%m-%d"`.
fn local_date(ts: f64) -> String {
    let micros = (ts * 1_000_000.0) as i64;
    match Utc.timestamp_micros(micros) {
        LocalResult::Single(dt) => dt.with_timezone(&Toronto).format("%Y-%m-%d").to_string(),
        _ => String::new(),
    }
}

/// Python `datetime.fromtimestamp(ts, timezone.utc).isoformat()`.
fn iso_ts(ts: f64) -> String {
    let micros = (ts * 1_000_000.0) as i64;
    let dt = match Utc.timestamp_micros(micros) {
        LocalResult::Single(dt) => dt,
        _ => return String::new(),
    };
    let spec = if dt.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    dt.to_rfc3339_opts(spec, false)
}

/// Python `.timestamp()` on the ISO 8601 timestamps the ledger stores.
fn parse_iso_ts(text: &str) -> Option<f64> {
    let owned;
    let normalized = match text.strip_suffix('Z') {
        Some(rest) => {
            owned = format!("{rest}+00:00");
            owned.as_str()
        }
        None => text,
    };
    chrono::DateTime::parse_from_rfc3339(normalized)
        .ok()
        .map(|dt| dt.timestamp_micros() as f64 / 1_000_000.0)
}

/// Python `_tokens`: ints for the five counters, tolerant of bad values.
fn tokens_of(object: &Value) -> Tokens {
    let tokens = object.get("tokens").filter(|value| value.is_object());
    let cache = tokens
        .and_then(|value| value.get("cache"))
        .filter(|value| value.is_object());
    Tokens {
        input: int_field(tokens, "input"),
        cache_read: int_field(cache, "read"),
        cache_write: int_field(cache, "write"),
        output: int_field(tokens, "output"),
        reasoning: int_field(tokens, "reasoning"),
    }
}

fn int_field(object: Option<&Value>, key: &str) -> i64 {
    object
        .and_then(|value| value.get(key))
        .and_then(as_int)
        .unwrap_or(0)
}

fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|float| float as i64)),
        Value::String(text) => text.trim().parse().ok(),
        Value::Bool(flag) => Some(i64::from(*flag)),
        _ => None,
    }
}

fn as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Python `_model_key`: `provider/id`, or `None` when it fails the id regex.
fn model_key(object: &Value) -> Option<String> {
    let model = object.get("model").filter(|value| value.is_object());
    let provider = str_or_empty(model.and_then(|value| value.get("providerID")));
    let id = str_or_empty(model.and_then(|value| value.get("id")));
    let key = format!("{provider}/{id}");
    if valid_model_id(&key) {
        Some(key)
    } else {
        None
    }
}

/// `^[A-Za-z0-9][A-Za-z0-9._-]*/[A-Za-z0-9][A-Za-z0-9._-]*$`.
fn valid_model_id(key: &str) -> bool {
    let mut parts = key.split('/');
    let provider = parts.next().unwrap_or("");
    let id = match parts.next() {
        Some(id) => id,
        None => return false,
    };
    if parts.next().is_some() {
        return false;
    }
    valid_id_part(provider) && valid_id_part(id)
}

fn valid_id_part(part: &str) -> bool {
    let mut chars = part.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

/// Python `_is_free_limit_error`.
fn is_free_limit_error(err: &Value) -> bool {
    if !err.is_object() {
        return false;
    }
    let message = str_or_empty(err.get("message")).to_lowercase();
    let body = err
        .get("response")
        .filter(|value| value.is_object())
        .map(|response| str_or_empty(response.get("body")).to_lowercase())
        .unwrap_or_default();
    message.contains("free usage limit")
        || body.contains("freelimit")
        || body.contains("freeusagelimit")
}

/// Python `str(value or "")`.
fn str_or_empty(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => py_str(other),
    }
}

/// Python truthiness for a decoded JSON value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().map(|float| float != 0.0).unwrap_or(true),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(entries) => !entries.is_empty(),
    }
}

/// Python `str(value)`.
fn py_str(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "None".to_string(),
        Value::Bool(flag) => {
            if *flag {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        Value::Number(number) => number.to_string(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Python `_est_cost`.
fn est_cost(model: &str, tokens: &Tokens) -> f64 {
    py_round(token_cost(tokens, go_model_rates(model)), 6)
}

/// Python `_iso_ts` for an event timestamp.
fn event_timestamp(ts: f64) -> String {
    iso_ts(ts)
}

/// Python `quota_snapshot`: end-of-day percentages from a quota payload.
fn quota_snapshot(quota: Option<&Value>) -> BTreeMap<String, Value> {
    let mut snapshot: BTreeMap<String, Value> = QUOTA_FIELDS
        .iter()
        .map(|field| ((*field).to_string(), Value::Null))
        .collect();
    let providers = match quota.and_then(|value| value.get("providers")) {
        Some(Value::Array(providers)) => providers.clone(),
        _ => return snapshot,
    };
    let by_name: BTreeMap<String, &Value> = providers
        .iter()
        .filter_map(|provider| {
            provider
                .get("provider")
                .and_then(Value::as_str)
                .map(|name| (name.to_string(), provider))
        })
        .collect();
    for (field, provider, window_ids) in QUOTA_WINDOWS {
        let windows = by_name
            .get(provider)
            .and_then(|value| value.get("windows"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for window_id in window_ids {
            let window = windows
                .iter()
                .find(|window| window.get("id").and_then(Value::as_str) == Some(*window_id));
            if let Some(window) = window {
                if let Some(percent) = window.get("percentRemaining").and_then(as_f64) {
                    snapshot.insert(field.to_string(), Value::from(percent));
                    break;
                }
            }
        }
    }
    snapshot
}

/// Python `_empty_quota_eod`.
fn empty_quota_eod() -> BTreeMap<String, Value> {
    QUOTA_FIELDS
        .iter()
        .map(|field| ((*field).to_string(), Value::Null))
        .collect()
}

/// Python `_cooldown_intervals`.
fn cooldown_intervals(events: &[Event], free_successes: &[f64]) -> Vec<(f64, f64)> {
    let mut intervals = Vec::new();
    for event in events {
        let start = match parse_iso_ts(&event.timestamp_utc) {
            Some(start) => start,
            None => continue,
        };
        let retry_s = event.retry_after_ms as f64 / 1000.0;
        let mut end = start + retry_s;
        for success in free_successes {
            if start < *success && *success < end {
                end = *success;
                break;
            }
        }
        if end > start {
            intervals.push((start, end));
        }
    }
    intervals.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in intervals {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

/// Python `_fallback_minutes_for_day`.
fn fallback_minutes_for_day(day: &str, intervals: &[(f64, f64)]) -> f64 {
    let mut total = 0.0;
    for (start, end) in intervals {
        let day_start = match day_boundary(day, 0, 0, 0, 0) {
            Some(value) => value,
            None => continue,
        };
        let day_end = match day_boundary(day, 23, 59, 59, 999_999) {
            Some(value) => value + 1.0,
            None => continue,
        };
        let overlap = 0.0_f64.max(end.min(day_end) - start.max(day_start));
        total += overlap;
    }
    py_round(total / 60.0, 2)
}

/// A Toronto wall-clock timestamp for one time of day.
fn day_boundary(day: &str, hour: u32, minute: u32, second: u32, micro: u32) -> Option<f64> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let naive = date.and_hms_micro_opt(hour, minute, second, micro)?;
    match Toronto.from_local_datetime(&naive) {
        LocalResult::Single(dt) => Some(dt.timestamp_micros() as f64 / 1_000_000.0),
        _ => None,
    }
}

/// Python `_existing_events`.
fn existing_events(existing: Option<&Value>) -> Vec<Event> {
    let mut events = Vec::new();
    let list = match existing.and_then(|value| value.get("free_limit_events")) {
        Some(Value::Array(list)) => list,
        _ => return events,
    };
    for event in list {
        if !event.is_object() {
            continue;
        }
        let timestamp = match event.get("timestamp_utc").and_then(Value::as_str) {
            Some(timestamp) => timestamp.to_string(),
            None => continue,
        };
        let retry = match event.get("retry_after_ms") {
            Some(value) if value.is_number() => as_int(value).unwrap_or(0),
            _ => continue,
        };
        events.push(Event {
            timestamp_utc: timestamp,
            retry_after_ms: retry,
            free_steps_before_hit: event
                .get("free_steps_before_hit")
                .and_then(as_int)
                .unwrap_or(0),
            free_tokens_before_hit: event
                .get("free_tokens_before_hit")
                .and_then(as_int)
                .unwrap_or(0),
        });
    }
    events
}

/// Python `build_usage_history`: deterministic ledger data from SQLite plus quota.
pub fn build_usage_history(
    now: f64,
    db_path: Option<&Path>,
    quota: Option<&Value>,
    existing: Option<&Value>,
) -> Result<Value, String> {
    let today = local_date(now);
    let mut models: BTreeMap<String, BTreeMap<String, ModelBucket>> = BTreeMap::new();
    let mut free_pool: BTreeMap<String, PoolBucket> = BTreeMap::new();
    let mut day_steps: BTreeMap<String, i64> = BTreeMap::new();
    let mut day_tokens: BTreeMap<String, i64> = BTreeMap::new();
    let mut free_successes: Vec<f64> = Vec::new();
    let mut scanned_events: Vec<(String, Event)> = Vec::new();
    let mut scanned_keys: HashSet<(String, i64)> = HashSet::new();

    let default_db;
    let db_path = match db_path {
        Some(path) => Some(path.to_path_buf()),
        None => {
            default_db = std::env::var_os("AI_PACE_OPENCODE_DB")
                .map(PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(|home| PathBuf::from(home).join(".local/share/opencode/opencode.db"))
                });
            default_db
        }
    };
    if let Some(db_path) = db_path.as_deref() {
        if db_path.is_file() {
            let connection = Connection::open_with_flags(
                db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|err| format!("{}: {err}", db_path.display()))?;
            connection
                .busy_timeout(Duration::from_secs(5))
                .map_err(|err| err.to_string())?;
            let mut statement = connection
                .prepare("select time_created, data from session_message order by time_created")
                .map_err(|err| err.to_string())?;
            let rows = statement
                .query_map([], |row| {
                    let created: Option<i64> = row.get(0)?;
                    let data: Option<String> = row.get(1)?;
                    Ok((created, data))
                })
                .map_err(|err| err.to_string())?;
            for row in rows {
                let (created, data) = match row {
                    Ok(pair) => pair,
                    Err(_) => continue,
                };
                let raw = match data {
                    Some(raw) => raw,
                    None => continue,
                };
                let object: Value = match serde_json::from_str(&raw) {
                    Ok(object) => object,
                    Err(_) => continue,
                };
                if !object.is_object() {
                    continue;
                }
                let created_ms = created.unwrap_or(0);
                let ts = created_ms as f64 / 1000.0;
                let day = local_date(ts);
                let model = model_key(&object);
                let tokens_obj = object.get("tokens").filter(|value| value.is_object());
                if let Some(model) = &model {
                    if tokens_obj.is_some() {
                        let tokens = tokens_of(&object);
                        let bucket = models
                            .entry(day.clone())
                            .or_default()
                            .entry(model.clone())
                            .or_default();
                        bucket.steps += 1;
                        bucket.uncached_in += tokens.input + tokens.cache_write;
                        bucket.cached_in += tokens.cache_read;
                        bucket.out += tokens.output + tokens.reasoning;
                        bucket.est_allowance_usd =
                            py_round(bucket.est_allowance_usd + est_cost(model, &tokens), 6);
                        let finished = object
                            .get("finish")
                            .and_then(Value::as_str)
                            .is_some_and(|finish| FREE_SUCCESS_FINISHES.contains(&finish));
                        if model == FREE_MODEL && finished {
                            let total = tokens.input
                                + tokens.cache_read
                                + tokens.cache_write
                                + tokens.output
                                + tokens.reasoning;
                            let pool = free_pool.entry(day.clone()).or_default();
                            pool.steps += 1;
                            pool.tokens += total;
                            *day_steps.entry(day.clone()).or_default() += 1;
                            *day_tokens.entry(day.clone()).or_default() += total;
                            free_successes.push(ts);
                        }
                    }
                }
                let err = object.get("error").unwrap_or(&Value::Null);
                if model.is_some() && is_free_limit_error(err) {
                    let retry = match err.get("retryAfterMs") {
                        Some(value) if value.is_number() => as_int(value).unwrap_or(0),
                        _ => 0,
                    };
                    let retry = if retry <= 0 { 86_400_000 } else { retry };
                    let stamp = event_timestamp(ts);
                    let key = (stamp.clone(), retry);
                    if !scanned_keys.insert(key) {
                        continue;
                    }
                    scanned_events.push((
                        day.clone(),
                        Event {
                            timestamp_utc: stamp,
                            retry_after_ms: retry,
                            free_steps_before_hit: day_steps.get(&day).copied().unwrap_or(0),
                            free_tokens_before_hit: day_tokens.get(&day).copied().unwrap_or(0),
                        },
                    ));
                }
            }
        }
    }

    // Merge existing events first so reruns stay stable when the DB is pruned.
    let mut events = existing_events(existing);
    let mut seen: HashSet<(String, i64)> = events.iter().map(Event::key).collect();
    for (_day, event) in &scanned_events {
        if seen.insert(event.key()) {
            events.push(event.clone());
        }
    }
    events.sort_by_key(Event::key);

    // Ensure every event day exists, then recompute exhaustion hits.
    for event in &events {
        if let Some(ts) = parse_iso_ts(&event.timestamp_utc) {
            free_pool.entry(local_date(ts)).or_default();
        }
    }
    for pool in free_pool.values_mut() {
        pool.exhaustion_hits = 0;
    }
    for event in &events {
        if let Some(ts) = parse_iso_ts(&event.timestamp_utc) {
            free_pool.entry(local_date(ts)).or_default().exhaustion_hits += 1;
        }
    }

    let intervals = cooldown_intervals(&events, &free_successes);
    let mut all_days: BTreeSet<String> = BTreeSet::new();
    all_days.extend(models.keys().cloned());
    all_days.extend(free_pool.keys().cloned());
    all_days.extend(existing_daily(existing).keys().cloned());

    let snapshot = quota_snapshot(quota);
    let empty_quota = empty_quota_eod();
    let old_daily = existing_daily(existing);
    let mut daily: BTreeMap<String, Value> = BTreeMap::new();
    for day in &all_days {
        let pool = free_pool.get(day).cloned().unwrap_or_default();
        let fallback = fallback_minutes_for_day(day, &intervals);
        let pool_value = obj([
            ("exhaustion_hits", Value::from(pool.exhaustion_hits)),
            ("fallback_minutes", Value::from(py_round(fallback, 2))),
            ("steps", Value::from(pool.steps)),
            ("tokens", Value::from(pool.tokens)),
        ]);
        let mut by_model: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(entries) = models.get(day) {
            for (model, bucket) in entries {
                by_model.insert(
                    model.clone(),
                    obj([
                        ("cached_in", Value::from(bucket.cached_in)),
                        (
                            "est_allowance_usd",
                            Value::from(py_round(bucket.est_allowance_usd, 6)),
                        ),
                        ("out", Value::from(bucket.out)),
                        ("steps", Value::from(bucket.steps)),
                        ("uncached_in", Value::from(bucket.uncached_in)),
                    ]),
                );
            }
        }
        let mut quota_eod = if day == &today {
            snapshot.clone()
        } else {
            empty_quota.clone()
        };
        if day != &today {
            let old_quota = old_daily
                .get(day)
                .and_then(|value| value.get("quota_eod"))
                .filter(|value| value.is_object());
            if let Some(old_quota) = old_quota {
                for field in QUOTA_FIELDS {
                    if let Some(percent) = old_quota.get(field).and_then(as_f64) {
                        quota_eod.insert(field.to_string(), Value::from(percent));
                    }
                }
            }
        }
        daily.insert(
            day.clone(),
            obj([
                ("by_model", Value::Object(by_model.into_iter().collect())),
                ("free_pool", pool_value),
                ("quota_eod", Value::Object(quota_eod.into_iter().collect())),
            ]),
        );
    }

    let mut meta = BTreeMap::new();
    meta.insert(
        "currency_note".to_string(),
        Value::String(
            "USD allowance estimates: uncached_in includes input+cache_write, cached_in is \
             cache_read, out includes output+reasoning; free/non-Go models are $0."
                .to_string(),
        ),
    );
    meta.insert(
        "earliest_date".to_string(),
        all_days
            .iter()
            .next()
            .map(|day| Value::String(day.clone()))
            .unwrap_or(Value::Null),
    );
    meta.insert("last_updated_utc".to_string(), Value::String(iso_ts(now)));
    meta.insert(
        "latest_date".to_string(),
        all_days
            .iter()
            .next_back()
            .map(|day| Value::String(day.clone()))
            .unwrap_or(Value::Null),
    );
    meta.insert("schema_version".to_string(), Value::from(SCHEMA_VERSION));
    meta.insert(
        "total_days_recorded".to_string(),
        Value::from(all_days.len() as i64),
    );
    let mut data = obj([
        ("daily", Value::Object(daily.into_iter().collect())),
        (
            "free_limit_events",
            Value::Array(events.iter().map(Event::value).collect()),
        ),
        ("meta", Value::Object(meta.into_iter().collect())),
    ]);

    // Keep the old timestamp when nothing else changed.
    if let Some(existing) = existing {
        if without_last_updated(existing) == without_last_updated(&data) {
            if let Some(stamp) = existing
                .get("meta")
                .and_then(|meta| meta.get("last_updated_utc"))
                .filter(|stamp| truthy(stamp))
            {
                if let Some(meta) = data.get_mut("meta").and_then(Value::as_object_mut) {
                    meta.insert("last_updated_utc".to_string(), stamp.clone());
                }
            }
        }
    }
    privacy_check(&data)?;
    Ok(data)
}

/// Python `_without_timestamp`: drop `meta.last_updated_utc` from a deep copy.
fn without_last_updated(value: &Value) -> Value {
    let mut clone = value.clone();
    if let Some(meta) = clone.get_mut("meta").and_then(Value::as_object_mut) {
        meta.remove("last_updated_utc");
    }
    clone
}

/// Python `_privacy_check`.
fn privacy_check(data: &Value) -> Result<(), String> {
    let text = serde_json::to_string(data).map_err(|err| err.to_string())?;
    let checks: [(&str, Weather); 8] = [
        ("sk-[A-Za-z0-9_-]{8,}", secret_key),
        ("wrk_[A-Za-z0-9]", worker_key),
        ("org_[A-Za-z0-9]{6,}", org_key),
        ("/home/", contains_home),
        ("/tmp/", contains_tmp),
        ("/Users/", contains_users),
        ("[A-Za-z]:\\\\", contains_windows_drive),
        ("(?i)bearer\\s+[A-Za-z0-9._-]{8,}", contains_bearer),
    ];
    for (pattern, check) in checks {
        if check(&text) {
            return Err(format!("usage history privacy check failed: {pattern}"));
        }
    }
    Ok(())
}

type Weather = fn(&str) -> bool;

fn run_length_after(text: &str, prefix: &str, allowed: impl Fn(char) -> bool) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find(prefix) {
        let after = &rest[index + prefix.len()..];
        let count = after.chars().take_while(|ch| allowed(*ch)).count();
        if count >= 1 {
            return true;
        }
        rest = &after[count.min(after.chars().count())..];
    }
    false
}

fn secret_key(text: &str) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find("sk-") {
        let after = &rest[index + 3..];
        let count = after
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
            .count();
        if count >= 8 {
            return true;
        }
        rest = &after[count..];
    }
    false
}

fn worker_key(text: &str) -> bool {
    run_length_after(text, "wrk_", |ch| ch.is_ascii_alphanumeric())
}

fn org_key(text: &str) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find("org_") {
        let after = &rest[index + 4..];
        let count = after
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .count();
        if count >= 6 {
            return true;
        }
        rest = &after[count..];
    }
    false
}

fn contains_home(text: &str) -> bool {
    text.contains("/home/")
}

fn contains_tmp(text: &str) -> bool {
    text.contains("/tmp/")
}

fn contains_users(text: &str) -> bool {
    text.contains("/Users/")
}

fn contains_windows_drive(text: &str) -> bool {
    text.as_bytes().windows(4).any(|window| {
        window[0].is_ascii_alphabetic()
            && window[1] == b':'
            && window[2] == b'\\'
            && window[3] == b'\\'
    })
}

fn contains_bearer(text: &str) -> bool {
    let lowered = text.to_lowercase();
    let mut rest = lowered.as_str();
    while let Some(index) = rest.find("bearer") {
        let after = &rest[index + 6..];
        let trimmed = after.trim_start();
        if trimmed.len() != after.len() {
            let count = trimmed
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
                .count();
            if count >= 8 {
                return true;
            }
        }
        rest = after;
    }
    false
}

/// Python `_read_existing`.
pub fn read_existing(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.is_object().then_some(value)
}

/// Python `export_usage_history`: write the ledger unless it is unchanged.
pub fn export_usage_history(
    path: &Path,
    now: f64,
    db_path: Option<&Path>,
    quota: Option<&Value>,
    existing: Option<&Value>,
) -> Result<u32, String> {
    let mut out = io::stdout();
    export_usage_history_to(&mut out, path, now, db_path, quota, existing)
}

/// `export_usage_history` into an arbitrary writer, for golden tests.
pub fn export_usage_history_to(
    out: &mut dyn Write,
    path: &Path,
    now: f64,
    db_path: Option<&Path>,
    quota: Option<&Value>,
    existing: Option<&Value>,
) -> Result<u32, String> {
    let existing_value = existing.cloned().or_else(|| read_existing(path));
    let data = build_usage_history(now, db_path, quota, existing_value.as_ref())?;
    let text = serde_json::to_string_pretty(&data).map_err(|err| err.to_string())? + "\n";
    if let Ok(current) = fs::read_to_string(path) {
        if current == text {
            let days = data["meta"]["total_days_recorded"]
                .as_i64()
                .unwrap_or_default();
            writeln!(
                out,
                "ai-pace: usage-history unchanged at {} ({} days)",
                path.display(),
                days
            )
            .map_err(|err| err.to_string())?;
            return Ok(0);
        }
    }
    atomic_write(path, &text).map_err(|err| err.to_string())?;
    let days = data["meta"]["total_days_recorded"]
        .as_i64()
        .unwrap_or_default();
    writeln!(
        out,
        "ai-pace: usage-history wrote {} ({} days)",
        path.display(),
        days
    )
    .map_err(|err| err.to_string())?;
    Ok(0)
}

/// Python `load_quota_payload`: live `quota-axi --json`, else cached routing state.
///
/// The 60 s Python timeout is not enforced: `Command::output` blocks until the
/// child exits. Card `wire` can swap in `snapshot::fetch_snapshot`'s timeout.
pub fn load_quota_payload(paths: &Paths) -> Option<Value> {
    if let Ok(output) = Command::new(&paths.quota_bin).arg("--json").output() {
        if output.status.success() {
            if let Ok(text) = String::from_utf8(output.stdout) {
                if !text.trim().is_empty() {
                    if let Ok(data) = serde_json::from_str::<Value>(&text) {
                        if data.is_object() && data.get("providers").is_some_and(Value::is_array) {
                            return Some(data);
                        }
                    }
                }
            }
        }
    }
    let state_dir = std::env::var_os("AI_PACE_STATE")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.state_dir.clone());
    let text = fs::read_to_string(state_dir.join("routing-state.json")).ok()?;
    let data: Value = serde_json::from_str(&text).ok()?;
    if data.is_object() && data.get("providers").is_some_and(Value::is_array) {
        Some(data)
    } else {
        None
    }
}

// ---------- helpers ----------

/// Builds a sorted-key JSON object, matching `json.dumps(sort_keys=True)`.
fn obj<const N: usize>(entries: [(&str, Value); N]) -> Value {
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        map.insert(key.to_string(), value);
    }
    Value::Object(map.into_iter().collect())
}

/// Python `json.dumps(value)`: `", "` and `": "` separators, ASCII-only.
fn py_json_unquote(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => {
            if *flag {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        Value::Number(number) => number.to_string(),
        Value::String(text) => py_quote(text),
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(py_json_unquote)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(entries) => format!(
            "{{{}}}",
            entries
                .iter()
                .map(|(key, entry)| format!("{}: {}", py_quote(key), py_json_unquote(entry)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Python `json.dumps` string encoding: escape control chars and non-ASCII.
fn py_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch if (ch as u32) < 0x7f => out.push(ch),
            ch => {
                let code = ch as u32;
                if code <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", code));
                } else {
                    let offset = code - 0x1_0000;
                    let high = 0xd800 + (offset >> 10);
                    let low = 0xdc00 + (offset & 0x3ff);
                    out.push_str(&format!("\\u{high:04x}\\u{low:04x}"));
                }
            }
        }
    }
    out.push('"');
    out
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Case-insensitive index of `needle` at or after `from`, with byte slicing.
fn find_ci(haystack: &str, needle: &str, from: usize) -> Option<usize> {
    let lower = haystack.to_lowercase();
    let needle = needle.to_lowercase();
    let mut index = from;
    while index <= lower.len() {
        let found = lower[index..].find(&needle)?;
        let at = index + found;
        // The lowercase mapping can change offsets for non-ASCII text; this
        // port only abbreviates ASCII model names, so the offsets line up.
        if at + needle.len() <= lower.len() && haystack.is_char_boundary(at) {
            return Some(at);
        }
        index = at + needle.len().max(1);
    }
    None
}

/// `[-\s]+` starting at `from`, returning the end offset.
fn skip_separators(text: &str, from: usize) -> Option<usize> {
    let mut end = from;
    let mut count = 0;
    for (offset, ch) in text[from..].char_indices() {
        if ch.is_whitespace() || ch == '-' {
            end = from + offset + ch.len_utf8();
            count += 1;
        } else {
            break;
        }
    }
    (count > 0).then_some(end)
}

/// Replace a case-insensitive two-part pattern with `ds-1214`.
fn abbrev_variant(text: &str, first: &str, second: &str, third: Option<&str>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(at) = find_ci(text, first, index) {
        out.push_str(&text[index..at]);
        let before = at + first.len();
        match skip_separators(text, before).and_then(|sep_end| {
            find_ci(text, second, sep_end).map(|second_at| (sep_end, second_at))
        }) {
            Some((sep_end, second_at)) if second_at == sep_end => {
                let after = second_at + second.len();
                let mut end = after;
                if let Some(third) = third {
                    if let Some(sep_end) = skip_separators(text, after) {
                        if let Some(third_at) = find_ci(text, third, sep_end) {
                            if third_at == sep_end {
                                end = third_at + third.len();
                            }
                        }
                    }
                }
                out.push_str("ds-1214");
                index = end;
            }
            _ => {
                out.push_str(&text[at..before]);
                index = before;
            }
        }
    }
    out.push_str(&text[index..]);
    out
}

/// Python `abbrev_ds`: human-facing shorthand for the DeepSeek model names.
///
/// A private copy of `crate::context`'s contract until card `context` merges.
fn abbrev_ds(text: &str) -> String {
    let mut out = abbrev_variant(text, "deepseek", "v4.1", Some("flash"));
    out = abbrev_pairs(&out, "deepseek", "flash", "1214");
    out = abbrev_flash(&out);
    out = replace_ci(&out, "deepseek", "ds");
    out = replace_worded(&out, "ds-1214-free", "1214-free");
    out = replace_worded(&out, "ds-1214-eco", "1214-eco");
    replace_gemini_helium(&out)
}

/// `deepseek[-\s]+flash(?:[-\s]+1214)?` -> `ds-1214`.
fn abbrev_pairs(text: &str, first: &str, second: &str, optional: &str) -> String {
    abbrev_variant(text, first, second, Some(optional))
}

/// `flash(?:[-\s]+1214)?` -> `ds-1214`.
fn abbrev_flash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(at) = find_ci(text, "flash", index) {
        out.push_str(&text[index..at]);
        let after = at + "flash".len();
        let mut end = after;
        if let Some(sep_end) = skip_separators(text, after) {
            if let Some(number_at) = find_ci(text, "1214", sep_end) {
                if number_at == sep_end {
                    end = number_at + 4;
                }
            }
        }
        out.push_str("ds-1214");
        index = end;
    }
    out.push_str(&text[index..]);
    out
}

/// `re.sub(pattern, replacement, text)` for one literal, case-insensitively.
fn replace_ci(text: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(at) = find_ci(text, needle, index) {
        out.push_str(&text[index..at]);
        out.push_str(replacement);
        index = at + needle.len();
    }
    out.push_str(&text[index..]);
    out
}

/// `\b<needle>\b` -> replacement.
fn replace_worded(text: &str, needle: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(at) = find_ci(text, needle, index) {
        let before = text[..at].chars().next_back();
        let after = text[at + needle.len()..].chars().next();
        let left_ok = before.map(|ch| !is_word_char(ch)).unwrap_or(true);
        let right_ok = after.map(|ch| !is_word_char(ch)).unwrap_or(true);
        if left_ok && right_ok {
            out.push_str(&text[index..at]);
            out.push_str(replacement);
            index = at + needle.len();
        } else {
            out.push_str(&text[index..at + needle.len()]);
            index = at + needle.len();
        }
    }
    out.push_str(&text[index..]);
    out
}

/// `\bgemini-helium-([a-z]+)\b` -> the captured suffix.
fn replace_gemini_helium(text: &str) -> String {
    const PREFIX: &str = "gemini-helium-";
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(at) = text[index..].find(PREFIX) {
        let start = index + at;
        let left_ok = text[..start]
            .chars()
            .next_back()
            .map(|ch| !is_word_char(ch))
            .unwrap_or(true);
        let after = start + PREFIX.len();
        let suffix_len = text[after..]
            .chars()
            .take_while(|ch| ch.is_ascii_lowercase())
            .count();
        let end = after + suffix_len;
        let right_ok = text[end..]
            .chars()
            .next()
            .map(|ch| !is_word_char(ch))
            .unwrap_or(true);
        if left_ok && suffix_len > 0 && right_ok {
            out.push_str(&text[index..start]);
            out.push_str(&text[after..end]);
            index = end;
        } else {
            out.push_str(&text[index..after]);
            index = after;
        }
    }
    out.push_str(&text[index..]);
    out
}
