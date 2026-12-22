//! Free Flash guard: catalog probe, cache and session-DB quota detection.
//!
//! Ports Python `_is_free_limit_error`, `_row_tokens`, `_free_buffer_reset_until`,
//! `detect_free_quota`, `parse_free_flash_catalog`, `parse_free_flash_limits`,
//! `_read_free_flash_cache`, `_write_free_flash_cache` and `free_flash_guard`
//! from `dot_local/bin/executable_ai-pace`. The catalog fetch is injectable so
//! tests never touch the network; the default uses `ureq` with an 8 s timeout.
//! owned by card quota

use crate::backup::atomic_write;
use crate::paths::Paths;
use crate::types::{FlashLimits, FlashQuota, FreeFlash, LimitEstimate, UsageRow};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The free Flash model id the OpenCode session DB and catalog both name.
pub const FREE_FLASH_MODEL_ID: &str = "deepseek-v4.1-flash-free";
/// The OpenCode model catalog the guard probes.
pub const FREE_FLASH_CATALOG_URL: &str = "https://opencode.ai/zen/v1/models";
/// Catalog cache lifetime in seconds (Python `FREE_FLASH_CACHE_TTL`).
const FREE_FLASH_CACHE_TTL: f64 = 6.0 * 3600.0;
/// Finishes that count as a successful free Flash step.
const FREE_SUCCESS_FINISHES: [&str; 3] = ["stop", "tool-calls", "length"];
/// Promo note published with every free Flash limit block.
const FREE_FLASH_PROMO: &str = "limited-time promo; daily free quota resets when the service \
                                 retry window ends; no published rate cap";

/// Injectable catalog fetcher: receives the URL, returns raw JSON text.
pub type CatalogFetcher<'a> = &'a dyn Fn(&str) -> Result<String, String>;

/// Parsed catalog outcome, cached without the guard's `source` label.
#[derive(Debug, Clone, Serialize)]
struct CatalogStatus {
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    limits: Option<FlashLimits>,
}

impl CatalogStatus {
    fn into_free_flash(self, source: &str) -> FreeFlash {
        FreeFlash {
            enabled: self.enabled,
            source: source.to_string(),
            reason: self.reason,
            limits: self.limits,
            quota: None,
            catalog_source: None,
        }
    }
}

/// Python truthiness for JSON values (`if status.get("enabled")`).
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(entries)) => !entries.is_empty(),
    }
}

/// Python `str(value or "")`: falsy scalars become empty text.
fn truthy_text(value: Option<&Value>) -> String {
    if !truthy(value) {
        return String::new();
    }
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// Numbers Python would accept in `isinstance(v, (int, float))`.
fn numeric(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64(),
        Some(Value::Bool(flag)) => Some(if *flag { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Python `datetime.fromtimestamp(ts, timezone.utc).isoformat()`.
fn iso_ts(ts: f64) -> String {
    let micros = (ts * 1_000_000.0).round() as i64;
    let secs = micros.div_euclid(1_000_000);
    let sub_micros = micros.rem_euclid(1_000_000) as u32;
    let stamp = DateTime::<Utc>::from_timestamp(secs, sub_micros * 1_000)
        .unwrap_or_else(|| panic!("iso_ts: {ts} is out of range"));
    let precision = if sub_micros == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    stamp.to_rfc3339_opts(precision, false)
}

/// Python `_fmt_tokens_short`: `0`, `3k`, `1.5M`.
fn fmt_tokens_short(value: Option<i64>) -> String {
    let value = value.unwrap_or(0);
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1000 {
        format!("{}k", value / 1000)
    } else {
        value.to_string()
    }
}

/// Python `_is_free_limit_error`: a provider quota error, not quoted text.
fn is_free_limit_error(err: Option<&Value>) -> bool {
    let Some(err) = err.filter(|value| value.is_object()) else {
        return false;
    };
    let message = truthy_text(err.get("message")).to_lowercase();
    let response = err.get("response").filter(|value| value.is_object());
    let body = truthy_text(response.and_then(|value| value.get("body"))).to_lowercase();
    message.contains("free usage limit")
        || body.contains("freelimit")
        || body.contains("freeusagelimit")
}

/// Python `_row_tokens`: the numeric input/output/reasoning/cache sum.
fn row_tokens(obj: &Value) -> i64 {
    let tokens = obj.get("tokens").filter(|value| value.is_object());
    let cache = tokens
        .and_then(|value| value.get("cache"))
        .filter(|value| value.is_object());
    let values = [
        tokens.and_then(|value| value.get("input")),
        tokens.and_then(|value| value.get("output")),
        tokens.and_then(|value| value.get("reasoning")),
        cache.and_then(|value| value.get("read")),
        cache.and_then(|value| value.get("write")),
    ];
    let sum: f64 = values.iter().filter_map(|value| numeric(*value)).sum();
    sum as i64
}

/// Python `_free_buffer_reset_until`: earliest future ms when the 24 h usage
/// no longer trips the 30 m buffer, counting only rows that already exist.
fn free_buffer_reset_until(
    now_ms: i64,
    success_rows: &[(i64, i64)],
    limit_tokens: i64,
    limit_steps: i64,
) -> Option<i64> {
    const HORIZON_MS: i64 = 86_400_000;
    const BUFFER_MS: i64 = 30 * 60 * 1000;
    let rows: Vec<(i64, i64)> = success_rows
        .iter()
        .copied()
        .filter(|(created_ms, _)| *created_ms > now_ms - HORIZON_MS)
        .collect();
    let mut events = BTreeSet::new();
    for (created_ms, _) in &rows {
        for expiry in [*created_ms + HORIZON_MS, *created_ms + BUFFER_MS] {
            if expiry > now_ms {
                events.insert(expiry);
            }
        }
    }
    for event_ms in events {
        let mut usage_tokens = 0;
        let mut usage_steps = 0;
        let mut buffer_tokens = 0;
        let mut buffer_steps = 0;
        let usage_lo = event_ms - HORIZON_MS;
        let buffer_lo = event_ms - BUFFER_MS;
        for (created_ms, tokens) in &rows {
            if *created_ms > usage_lo {
                usage_tokens += tokens;
                usage_steps += 1;
            }
            if *created_ms > buffer_lo {
                buffer_tokens += tokens;
                buffer_steps += 1;
            }
        }
        let remaining_tokens = (limit_tokens - usage_tokens).max(0);
        let remaining_steps = (limit_steps - usage_steps).max(0);
        if remaining_tokens > buffer_tokens && remaining_steps > buffer_steps {
            return Some(event_ms);
        }
    }
    None
}

/// Empty quota block used by the unavailable/unreadable/missing-error paths.
fn base_quota(checked: bool, reason: String) -> FlashQuota {
    FlashQuota {
        steps_24h: 0,
        tokens_24h: 0,
        hits_24h: 0,
        exhausted: false,
        checked,
        track: "UNKNOWN".to_string(),
        reason,
        limit_estimate: None,
        buffer_tokens_30m: 0,
        buffer_steps_30m: 0,
        buffer_reached: false,
        buffer_until: None,
        buffer_until_iso: None,
        remaining_tokens: None,
        remaining_steps: None,
        last_hit_iso: None,
        until: None,
        until_iso: None,
        retry_after_s: None,
        source: None,
    }
}

/// Free-Flash usage counters from cached [`UsageRow`]s.
///
/// A row carries the parsed model, tokens and one bool per SQL `LIKE`, but not
/// the raw `finish` or `error` object, and [`crate::usage::read_rows`] drops
/// rows without a tokens object. So this reducer cannot equal
/// [`detect_free_quota`]: it counts every token-bearing free-Flash row instead
/// of only `stop`/`tool-calls`/`length` finishes, cannot see quota errors or
/// retry windows, and returns `checked: false` with an explicit reason instead
/// of claiming a clear. Counters only; the session database remains the only
/// authoritative quota source.
pub fn detect_free_quota_from_rows(now: f64, rows: &[UsageRow]) -> FlashQuota {
    let since_ms = ((now - 86_400.0) * 1000.0) as i64;
    let buffer_lo_ms = (now * 1000.0) as i64 - 30 * 60 * 1000;
    let mut quota = base_quota(
        false,
        "cached rows cannot see free Flash quota errors".to_string(),
    );
    let mut buffer_tokens = 0;
    let mut buffer_steps = 0;
    for row in rows {
        if !is_free_flash_row(row) {
            continue;
        }
        let tokens = row_tokens_total(row);
        if row.created_ms > since_ms {
            quota.steps_24h += 1;
            quota.tokens_24h += tokens;
        }
        if row.created_ms > buffer_lo_ms {
            buffer_steps += 1;
            buffer_tokens += tokens;
        }
    }
    quota.buffer_steps_30m = buffer_steps;
    quota.buffer_tokens_30m = buffer_tokens;
    quota
}

/// `true` when the row's parsed `model.id` is the free Flash model.
fn is_free_flash_row(row: &UsageRow) -> bool {
    row.model.rsplit_once('/').map(|(_, id)| id) == Some(FREE_FLASH_MODEL_ID)
}

/// Python `_row_tokens` over a parsed row.
fn row_tokens_total(row: &UsageRow) -> i64 {
    row.tokens.input
        + row.tokens.output
        + row.tokens.reasoning
        + row.tokens.cache_read
        + row.tokens.cache_write
}

/// Python `detect_free_quota`: scan `session_message` for the newest free
/// quota error and the successful free Flash steps around it.
pub fn detect_free_quota(now: f64, db_path: Option<&Path>) -> FlashQuota {
    let db_path = db_path
        .map(PathBuf::from)
        .unwrap_or_else(|| Paths::from_env().opencode_db);
    if !db_path.is_file() {
        return base_quota(
            false,
            "OpenCode session DB unavailable; assuming free quota available".to_string(),
        );
    }
    let mut quota = base_quota(false, String::new());
    match scan_database(now, &db_path, &mut quota) {
        Ok(()) => quota,
        Err(err) => {
            let mut failed = quota;
            failed.checked = false;
            failed.track = "UNKNOWN".to_string();
            failed.limit_estimate = None;
            failed.buffer_tokens_30m = 0;
            failed.buffer_steps_30m = 0;
            failed.buffer_reached = false;
            failed.buffer_until = None;
            failed.buffer_until_iso = None;
            failed.remaining_tokens = None;
            failed.remaining_steps = None;
            failed.last_hit_iso = None;
            failed.until = None;
            failed.until_iso = None;
            failed.retry_after_s = None;
            failed.source = None;
            failed.reason = format!(
                "OpenCode session DB unreadable ({}); assuming free quota available",
                sqlite_class(&err)
            );
            failed
        }
    }
}

/// Python `sqlite3` exception class name for a rusqlite failure.
fn sqlite_class(err: &rusqlite::Error) -> &'static str {
    match err {
        rusqlite::Error::SqliteFailure(inner, _) => match inner.code {
            ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase => "DatabaseError",
            ErrorCode::InternalMalfunction => "InternalError",
            ErrorCode::TypeMismatch => "DataError",
            _ => "OperationalError",
        },
        _ => "OperationalError",
    }
}

/// The two Python queries: newest matching quota errors, then successful free
/// Flash steps from `scan_from`; usage counters and the forecast land in
/// `quota`.
fn scan_database(now: f64, db_path: &Path, quota: &mut FlashQuota) -> rusqlite::Result<()> {
    let since_ms = ((now - 86_400.0) * 1000.0) as i64;
    let now_ms = (now * 1000.0) as i64;
    let buffer_lo_ms = now_ms - 30 * 60 * 1000;
    let conn = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_secs(5))?;

    let mut latest_error: Option<(i64, f64)> = None;
    let mut search = conn.prepare(
        "select time_created, data from session_message \
         where data like '%free usage limit%' \
         or data like '%FreeLimit%' or data like '%FreeUsageLimit%' \
         order by time_created desc",
    )?;
    let mut rows = search.query([])?;
    while let Some(row) = rows.next()? {
        let created_ms: i64 = row.get(0)?;
        let Some(text) = row.get::<_, Option<String>>(1)? else {
            continue;
        };
        let Ok(obj) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if !is_free_limit_error(obj.get("error")) {
            continue;
        }
        if latest_error.is_none() {
            let retry_ms = numeric(obj.get("error").and_then(|err| err.get("retryAfterMs")))
                .filter(|value| *value > 0.0)
                .unwrap_or(86_400_000.0);
            latest_error = Some((created_ms, retry_ms));
        }
        if created_ms < since_ms {
            break;
        }
        if obj.get("model").is_some_and(|model| model.is_object()) {
            quota.hits_24h += 1;
        }
    }

    let err_ms = latest_error.map(|(created_ms, _)| created_ms);
    let limit_lo_ms = err_ms.map(|created_ms| created_ms - 86_400_000);
    let mut scan_from = match err_ms {
        Some(created_ms) => since_ms.min(created_ms),
        None => since_ms,
    };
    if let Some(limit_lo_ms) = limit_lo_ms {
        scan_from = scan_from.min(limit_lo_ms);
    }

    let mut last_success_ms: Option<i64> = None;
    let mut limit_tokens = 0;
    let mut limit_steps = 0;
    let mut buffer_tokens = 0;
    let mut buffer_steps = 0;
    let mut success_rows = Vec::new();
    let mut steps = conn.prepare(
        "select time_created, data from session_message \
         where time_created > ?1 and data like ?2 order by time_created",
    )?;
    let pattern = format!("%{FREE_FLASH_MODEL_ID}%");
    let mut rows = steps.query(rusqlite::params![scan_from, pattern])?;
    while let Some(row) = rows.next()? {
        let created_ms: i64 = row.get(0)?;
        let Some(text) = row.get::<_, Option<String>>(1)? else {
            continue;
        };
        let Ok(obj) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(model) = obj.get("model").filter(|model| model.is_object()) else {
            continue;
        };
        if model.get("id").and_then(Value::as_str) != Some(FREE_FLASH_MODEL_ID) {
            continue;
        }
        if !FREE_SUCCESS_FINISHES.contains(&obj.get("finish").and_then(Value::as_str).unwrap_or(""))
        {
            continue;
        }
        last_success_ms = Some(created_ms);
        let tokens = row_tokens(&obj);
        success_rows.push((created_ms, tokens));
        if created_ms > since_ms {
            quota.steps_24h += 1;
            quota.tokens_24h += tokens;
        }
        if let Some(err_ms) = err_ms {
            if created_ms > limit_lo_ms.unwrap_or(i64::MIN) && created_ms <= err_ms {
                limit_steps += 1;
                limit_tokens += tokens;
            }
        }
        if created_ms > buffer_lo_ms {
            buffer_steps += 1;
            buffer_tokens += tokens;
        }
    }

    quota.buffer_tokens_30m = buffer_tokens;
    quota.buffer_steps_30m = buffer_steps;
    if err_ms.is_some() && (limit_steps > 0 || limit_tokens > 0) {
        let remaining_tokens = (limit_tokens - quota.tokens_24h).max(0);
        let remaining_steps = (limit_steps - quota.steps_24h).max(0);
        quota.limit_estimate = Some(LimitEstimate {
            tokens_24h: limit_tokens,
            steps_24h: limit_steps,
        });
        quota.remaining_tokens = Some(remaining_tokens);
        quota.remaining_steps = Some(remaining_steps);
        quota.buffer_reached = remaining_tokens <= buffer_tokens || remaining_steps <= buffer_steps;
        quota.track = if quota.buffer_reached {
            "BUFFER".to_string()
        } else {
            "ON_TRACK".to_string()
        };
        if quota.buffer_reached {
            if let Some(reset_ms) =
                free_buffer_reset_until(now_ms, &success_rows, limit_tokens, limit_steps)
            {
                quota.buffer_until = Some(reset_ms as f64 / 1000.0);
                quota.buffer_until_iso = Some(iso_ts(reset_ms as f64 / 1000.0));
            }
        }
    }

    let Some((created_ms, retry_ms)) = latest_error else {
        quota.checked = true;
        quota.reason = "no free Flash quota errors found".to_string();
        return Ok(());
    };
    quota.checked = true;
    quota.last_hit_iso = Some(iso_ts(created_ms as f64 / 1000.0));
    if last_success_ms.is_some_and(|success_ms| success_ms > created_ms) {
        quota.reason =
            "later successful free Flash message cleared earlier quota error".to_string();
        return Ok(());
    }
    let until = (created_ms as f64 + retry_ms) / 1000.0;
    if now >= until {
        quota.reason = format!("free Flash quota retry window elapsed at {}", iso_ts(until));
        return Ok(());
    }
    quota.exhausted = true;
    quota.until = Some(until);
    quota.until_iso = Some(iso_ts(until));
    quota.retry_after_s = Some(retry_ms / 1000.0);
    quota.source = Some("opencode-session-db".to_string());
    quota.reason = format!("free Flash quota exhausted until {}", iso_ts(until));
    Ok(())
}

/// Python `parse_free_flash_limits`: published context/output limits and promo.
fn parse_free_flash_limits(row: &Value) -> FlashLimits {
    let limit = row.get("limit").filter(|value| value.is_object());
    FlashLimits {
        context: limit
            .and_then(|value| value.get("context"))
            .and_then(Value::as_i64),
        output: limit
            .and_then(|value| value.get("output"))
            .and_then(Value::as_i64),
        rate_limit: None,
        promo: FREE_FLASH_PROMO.to_string(),
    }
}

/// Python `parse_free_flash_catalog`: is the model still listed at $0?
fn parse_free_flash_catalog(payload: &Value) -> CatalogStatus {
    let rows = match payload {
        Value::Object(entries) => entries
            .get("data")
            .cloned()
            .unwrap_or(Value::Array(Vec::new())),
        other => other.clone(),
    };
    let rows = match rows {
        Value::Object(entries) => entries
            .get("data")
            .cloned()
            .unwrap_or(Value::Array(Vec::new())),
        other => other,
    };
    let row = rows.as_array().and_then(|items| {
        items
            .iter()
            .find(|item| item.get("id").and_then(Value::as_str) == Some(FREE_FLASH_MODEL_ID))
    });
    let Some(row) = row else {
        return CatalogStatus {
            enabled: false,
            reason: Some("model missing from OpenCode catalog".to_string()),
            limits: None,
        };
    };
    let Some(cost) = row.get("cost").filter(|value| value.is_object()) else {
        return CatalogStatus {
            enabled: false,
            reason: Some("cost metadata missing for free Flash".to_string()),
            limits: None,
        };
    };
    let text = cost.get("text").filter(|value| value.is_object());
    let input = text
        .and_then(|value| value.get("input"))
        .filter(|value| value.is_object());
    let output = text
        .and_then(|value| value.get("output"))
        .filter(|value| value.is_object());
    let cache = input
        .and_then(|value| value.get("cache"))
        .filter(|value| value.is_object());
    let prices = [
        input.and_then(|value| value.get("price")),
        cache.and_then(|value| value.get("read")),
        output.and_then(|value| value.get("price")),
    ];
    if prices.iter().any(|price| numeric(*price).is_none()) {
        return CatalogStatus {
            enabled: false,
            reason: Some("cost metadata missing for free Flash".to_string()),
            limits: None,
        };
    }
    if prices
        .iter()
        .any(|price| numeric(*price).is_some_and(|value| value != 0.0))
    {
        let mut shown = Vec::new();
        for price in prices {
            shown.push(match price {
                Some(Value::Number(number)) => number.to_string(),
                Some(other) => other.to_string(),
                None => "None".to_string(),
            });
        }
        return CatalogStatus {
            enabled: false,
            reason: Some(format!(
                "free Flash is not free anymore (input={} cache={} output={})",
                shown[0], shown[1], shown[2]
            )),
            limits: None,
        };
    }
    CatalogStatus {
        enabled: true,
        reason: Some("free Flash catalog entry is zero-cost".to_string()),
        limits: Some(parse_free_flash_limits(row)),
    }
}

/// Parses a cached `status` object, tolerating Python-written caches.
fn catalog_status_from_value(value: &Value) -> CatalogStatus {
    let limits = value
        .get("limits")
        .filter(|limits| limits.is_object())
        .map(|limits| FlashLimits {
            context: limits.get("context").and_then(Value::as_i64),
            output: limits.get("output").and_then(Value::as_i64),
            rate_limit: limits
                .get("rate_limit")
                .and_then(Value::as_str)
                .map(str::to_string),
            promo: limits
                .get("promo")
                .and_then(Value::as_str)
                .unwrap_or(FREE_FLASH_PROMO)
                .to_string(),
        });
    CatalogStatus {
        enabled: truthy(value.get("enabled")),
        reason: value
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_string),
        limits,
    }
}

/// Python `_read_free_flash_cache`: a dict with a numeric `checked_at`.
fn read_free_flash_cache(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let data: Value = serde_json::from_str(&text).ok()?;
    if data.is_object() && numeric(data.get("checked_at")).is_some() {
        Some(data)
    } else {
        None
    }
}

/// Python `_write_free_flash_cache`: pretty JSON, atomic, best effort.
fn write_free_flash_cache(path: &Path, checked_at: f64, status: &CatalogStatus) {
    let payload = json!({"checked_at": checked_at, "status": status});
    let Ok(text) = serde_json::to_string_pretty(&payload) else {
        return;
    };
    let _ = atomic_write(path, &(text + "\n"));
}

/// Python `_fetch_free_flash_catalog`: GET the catalog with an 8 s timeout.
fn fetch_free_flash_catalog(url: &str) -> Result<String, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut response = agent
        .get(url)
        .header("Accept", "application/json")
        .header("User-Agent", "ai-pace/1")
        .call()
        .map_err(|err| err.to_string())?;
    response
        .body_mut()
        .read_to_string()
        .map_err(|err| err.to_string())
}

/// Python `free_flash_guard`: override, cached/live catalog probe, then the
/// independent free-quota check. `read_only` never writes the cache.
pub fn free_flash_guard(
    now: f64,
    cache_path: Option<&Path>,
    fetcher: Option<CatalogFetcher<'_>>,
    read_only: bool,
    db_path: Option<&Path>,
) -> FreeFlash {
    let cache_path = cache_path
        .map(PathBuf::from)
        .unwrap_or_else(|| Paths::from_env().state_dir.join("free-flash.json"));
    let override_value = env::var("AI_PACE_FREE_FLASH")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if ["off", "0", "false", "no", "paid"].contains(&override_value.as_str()) {
        return FreeFlash {
            enabled: false,
            source: "override".to_string(),
            reason: Some("AI_PACE_FREE_FLASH=off manual override to paid Go Flash".to_string()),
            limits: None,
            quota: None,
            catalog_source: None,
        };
    }
    if ["on", "1", "true", "yes", "free"].contains(&override_value.as_str()) {
        return FreeFlash {
            enabled: true,
            source: "override".to_string(),
            reason: Some("AI_PACE_FREE_FLASH=on manual override to free Flash".to_string()),
            limits: None,
            quota: None,
            catalog_source: None,
        };
    }

    let cached = read_free_flash_cache(&cache_path);
    let cached_status = cached
        .as_ref()
        .and_then(|cache| cache.get("status"))
        .map(catalog_status_from_value);
    let cached_at = cached
        .as_ref()
        .and_then(|cache| numeric(cache.get("checked_at")));
    let fresh = cached_status.clone().filter(|_| {
        cached_at
            .is_some_and(|checked_at| (0.0..=FREE_FLASH_CACHE_TTL).contains(&(now - checked_at)))
    });

    let mut status = if let Some(status) = fresh {
        status.into_free_flash("cache")
    } else {
        let fetch: &dyn Fn(&str) -> Result<String, String> = match fetcher {
            Some(fetcher) => fetcher,
            None => &fetch_free_flash_catalog,
        };
        let parsed = fetch(FREE_FLASH_CATALOG_URL)
            .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|err| err.to_string()))
            .map(|payload| parse_free_flash_catalog(&payload));
        match parsed {
            Ok(parsed) => {
                if !read_only {
                    write_free_flash_cache(&cache_path, now, &parsed);
                }
                parsed.into_free_flash("live")
            }
            Err(err) => match cached_status {
                Some(cached_status) => {
                    let reason = format!(
                        "{} (stale cache; probe failed: {})",
                        cached_status
                            .reason
                            .unwrap_or_else(|| "catalog unavailable".to_string()),
                        err
                    );
                    FreeFlash {
                        enabled: cached_status.enabled,
                        source: "stale-cache".to_string(),
                        reason: Some(reason),
                        limits: cached_status.limits,
                        quota: None,
                        catalog_source: None,
                    }
                }
                None => FreeFlash {
                    enabled: true,
                    source: "probe-failed".to_string(),
                    reason: Some(format!(
                        "catalog probe failed with no cache: {err}; assuming free"
                    )),
                    limits: Some(parse_free_flash_limits(&Value::Object(Default::default()))),
                    quota: None,
                    catalog_source: None,
                },
            },
        }
    };

    if status.enabled {
        let quota = detect_free_quota(now, db_path);
        if quota.exhausted {
            status.enabled = false;
            status.catalog_source = Some(status.source.clone());
            status.source = "quota".to_string();
            let mut reason = quota.reason.clone();
            if let Some(parent) = status.reason.as_deref().filter(|parent| !parent.is_empty()) {
                reason = format!("{reason} ({parent})");
            }
            status.reason = Some(reason);
        } else if quota.buffer_reached {
            status.enabled = false;
            status.catalog_source = Some(status.source.clone());
            status.source = "buffer".to_string();
            let mut reason = format!(
                "free Flash 24h track buffer reached ({} tok / {} steps remaining, \
                 30m buffer {} tok / {} steps); routing to paid Go Flash",
                fmt_tokens_short(quota.remaining_tokens),
                quota.remaining_steps.unwrap_or(0),
                fmt_tokens_short(Some(quota.buffer_tokens_30m)),
                quota.buffer_steps_30m
            );
            if let Some(parent) = status.reason.as_deref().filter(|parent| !parent.is_empty()) {
                reason = format!("{reason} ({parent})");
            }
            status.reason = Some(reason);
        }
        status.quota = Some(quota);
    }
    status
}
