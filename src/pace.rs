//! Pure pacing helpers, ported from `dot_local/bin/executable_ai-pace`.
//!
//! Every helper mirrors the Python function of the same name (without its
//! leading underscore) so later cards can build, render and report lanes with
//! the same numbers and text. Python's `round(value, digits)`,
//! `//`/`%` and `%g` semantics are reproduced here: rounding goes through
//! decimal formatting, integer division through plain `i64` division on
//! non-negative values, and `%g` through [`py_g`].
//!
//! Dates use `chrono-tz` `America/Toronto`; `iso_ts` and the metric
//! `resets_at` text follow Python `datetime.isoformat()` (six fractional
//! digits only when the microseconds are non-zero, `±HH:MM` offset).

use crate::types::{Event, FlashLimits, FreeFlash, FreePool, LaneWindow};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Offset, Timelike, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Toronto local time, the zone every human-facing timestamp uses.
pub const TORONTO: Tz = chrono_tz::America::Toronto;

/// Python's em dash, used for "no reset" and "no data" cells.
const DASH: &str = "\u{2014}";

/// Model name of the free Flash pool.
const FREE_FLASH: &str = "opencode/deepseek-v4.1-flash-free";

/// Promo note attached to every parsed free-Flash limit row.
const FREE_FLASH_PROMO: &str = "limited-time promo; daily free quota resets when the service \
                                retry window ends; no published rate cap";

/// Per-million-token rates: input, cache read, cache write, output.
const CLAUDE_TOKEN_RATES: [(&str, [f64; 4]); 3] = [
    ("opus", [15.0, 1.5, 18.75, 75.0]),
    ("sonnet", [3.0, 0.3, 3.75, 15.0]),
    ("haiku", [1.0, 0.1, 1.25, 5.0]),
];

/// Python `SESSION_IDS`: windows whose sustained pace is measured in hours.
fn is_session_id(id: &str) -> bool {
    matches!(
        id,
        "five_hour" | "rolling" | "gemini_5h" | "claude_gpt_5h" | "gemini_argon_5h"
    )
}

/// Python `WINDOW_DAYS`: the fallback window length when a quota window
/// carries no `windowSeconds`.
fn window_days(id: &str) -> Option<f64> {
    match id {
        "seven_day" | "weekly" | "gemini_weekly" | "claude_gpt_weekly" | "gemini_argon_weekly" => {
            Some(7.0)
        }
        "monthly" | "window:720h" => Some(30.0),
        _ => None,
    }
}

/// Python `round(value, digits)` by way of decimal formatting.
fn round_to(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap_or(value)
}

/// Python `str.replace("Z", "+00:00")` plus `datetime.fromisoformat`.
///
/// Naive values are UTC, matching Python's `tzinfo=None` replacement. Values
/// without a time component are midnight UTC.
pub fn parse_ts(value: Option<&str>) -> Option<f64> {
    let value = value.filter(|text| !text.is_empty())?;
    let value = value.replace('Z', "+00:00");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&value) {
        return Some(timestamp_of(&dt));
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&value, format) {
            return Some(naive_utc_timestamp(naive));
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(&value, "%Y-%m-%d") {
        return Some(naive_utc_timestamp(
            date.and_hms_opt(0, 0, 0).expect("midnight is valid"),
        ));
    }
    None
}

/// `datetime.timestamp()` as a float, microseconds included.
fn timestamp_of<Tz2>(dt: &DateTime<Tz2>) -> f64
where
    Tz2: chrono::TimeZone,
{
    dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 / 1e9
}

/// `tzinfo=utc` for a naive value, as epoch seconds.
fn naive_utc_timestamp(naive: NaiveDateTime) -> f64 {
    timestamp_of(&naive.and_utc())
}

/// `datetime.fromtimestamp(ts, timezone.utc)`, rounded to microseconds like
/// Python does.
fn utc_datetime(ts: f64) -> DateTime<Utc> {
    let micros = (ts * 1_000_000.0).round() as i64;
    DateTime::<Utc>::from_timestamp_micros(micros)
        .unwrap_or_else(|| DateTime::<Utc>::from_timestamp(0, 0).expect("epoch is valid"))
}

/// Python `isoformat()`: seconds, optional six-digit microseconds, `±HH:MM`.
fn format_iso(naive: NaiveDateTime, offset_seconds: i32) -> String {
    let mut text = naive.format("%Y-%m-%dT%H:%M:%S").to_string();
    let micros = naive.nanosecond() / 1_000;
    if micros != 0 {
        text.push_str(&format!(".{micros:06}"));
    }
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let absolute = offset_seconds.abs();
    text.push_str(&format!(
        "{sign}{:02}:{:02}",
        absolute / 3600,
        (absolute % 3600) / 60
    ));
    text
}

/// `datetime.fromtimestamp(ts, timezone.utc).isoformat()`.
pub fn iso_ts(ts: f64) -> String {
    format_iso(utc_datetime(ts).naive_utc(), 0)
}

/// `datetime.fromtimestamp(ts, TORONTO).isoformat()`.
fn local_iso(ts: f64) -> String {
    let local = utc_datetime(ts).with_timezone(&TORONTO);
    format_iso(local.naive_local(), local.offset().fix().local_minus_utc())
}

/// Python `human_duration`: `0m`, `1h 0m`, `1d 0h`; `None` is an em dash.
pub fn human_duration(seconds: Option<f64>) -> String {
    let seconds = match seconds {
        Some(seconds) => (seconds as i64).max(0),
        None => return DASH.to_string(),
    };
    let days = seconds / 86_400;
    let hours = (seconds % 86_400) / 3_600;
    let minutes = (seconds % 3_600) / 60;
    if days != 0 {
        format!("{days}d {hours}h")
    } else if hours != 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

/// Python `reset_display`: strips the leading `in ` from a reset countdown.
pub fn reset_display(metric: &LaneWindow, _now: f64) -> String {
    let text = &metric.resets_in;
    if text == DASH {
        return text.clone();
    }
    match text.strip_prefix("in ") {
        Some(rest) => rest.to_string(),
        None => text.clone(),
    }
}

/// The `pace.burnMultiple` a quota window publishes, if any.
fn pace_burn_multiple(win: &Value) -> Option<f64> {
    win.get("pace")
        .filter(|pace| pace.as_object().is_some_and(|fields| !fields.is_empty()))
        .and_then(|pace| pace.get("burnMultiple"))
        .and_then(Value::as_f64)
}

/// Python `window_metric`: one quota window as a lane metric.
///
/// Returns `None` when the window publishes no `percentRemaining`.
pub fn window_metric(
    win: &Value,
    label: &str,
    pool: Option<f64>,
    unit: Option<&str>,
    now: f64,
) -> Option<LaneWindow> {
    let remaining = win.get("percentRemaining").and_then(Value::as_f64)?;
    let resets_ts = win
        .get("resetsAt")
        .and_then(Value::as_str)
        .and_then(|text| parse_ts(Some(text)))
        .filter(|ts| *ts != 0.0);
    let days_left = resets_ts.map(|ts| ((ts - now) / 86_400.0).max(0.05));
    let sustain = days_left.map(|days| remaining / days);
    let sustain_abs = match (pool, sustain) {
        (Some(pool), Some(sustain)) => Some(pool * sustain / 100.0),
        _ => None,
    };
    let (resets_in, resets_in_seconds, resets_at) = match resets_ts {
        Some(ts) => (
            format!("in {}", human_duration(Some(ts - now))),
            Some((ts - now).max(0.0) as i64),
            Some(local_iso(ts)),
        ),
        None => (DASH.to_string(), None, None),
    };
    Some(LaneWindow {
        id: win
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        label: label.to_string(),
        remaining_pct: remaining,
        resets_in,
        resets_in_seconds,
        resets_at,
        days_left,
        sustain_pct_day: sustain,
        sustain_abs_day: sustain_abs,
        unit: unit.map(str::to_string),
        burn_multiple: pace_burn_multiple(win),
        pool,
        resets_ts,
        status: String::new(),
        local_spend_usd: None,
        manual_check: None,
        pace_source: None,
        spent: None,
        projected_remaining_pct: None,
    })
}

/// Python `_calendar_month_before`: the same day and time one month earlier,
/// clamped to the previous month's last day.
pub fn calendar_month_before(ts: f64) -> f64 {
    let reset = utc_datetime(ts).naive_utc();
    let time = reset.time();
    let first_date = NaiveDate::from_ymd_opt(reset.year(), reset.month(), 1).expect("valid month");
    let first = first_date.and_time(time);
    let previous = first - Duration::days(1);
    let day = reset.day().min(previous.day());
    let target = NaiveDate::from_ymd_opt(previous.year(), previous.month(), day)
        .expect("previous month has the clamped day");
    naive_utc_timestamp(target.and_time(time))
}

/// Python `calendar_month_elapsed_days`: elapsed days of the current monthly
/// cycle, `None` once the reset has passed.
pub fn calendar_month_elapsed_days(metric: &LaneWindow, now: f64) -> Option<f64> {
    let reset_ts = metric.resets_ts.filter(|ts| *ts != 0.0)?;
    if reset_ts <= now {
        return None;
    }
    let start = calendar_month_before(reset_ts);
    let duration = (reset_ts - start).max(0.0);
    if duration <= 0.0 {
        return None;
    }
    let elapsed = (now - start).min(duration).max(0.0);
    Some(elapsed / 86_400.0)
}

/// Python `early_burn_multiple`: dampen an early projection with an
/// elapsed-time floor of up to one day or a quarter of the window.
pub fn early_burn_multiple(win: &Value, metric: &LaneWindow, now: f64) -> Option<f64> {
    let window_seconds = win
        .get("windowSeconds")
        .and_then(Value::as_f64)
        .filter(|seconds| *seconds != 0.0)
        .or_else(|| window_days(&metric.id).map(|days| days * 86_400.0));
    let window_seconds = match window_seconds {
        Some(seconds) if seconds > 0.0 => seconds,
        _ => return metric.burn_multiple,
    };
    let resets_ts = match metric.resets_ts.filter(|ts| *ts != 0.0) {
        Some(ts) => ts,
        None => return metric.burn_multiple,
    };
    let elapsed = (window_seconds - (resets_ts - now)).max(0.0);
    let basis = elapsed.max(86_400.0_f64.min(window_seconds * 0.25));
    let used = (100.0 - metric.remaining_pct).max(0.0);
    if used <= 0.0 {
        return Some(0.0);
    }
    Some(round_to((used / basis) / (100.0 / window_seconds), 4))
}

/// Python `go_flash_burn_multiple`: burn multiple of the 1214-only events
/// against the Go window pool.
pub fn go_flash_burn_multiple(metric: &LaneWindow, events: &[Event], now: f64) -> Option<f64> {
    let pool = metric.pool.filter(|pool| *pool != 0.0)?;
    let spent_between = |start: f64, end: f64| -> f64 {
        events
            .iter()
            .filter(|event| start <= event[0] && event[0] <= end)
            .map(|event| event[1])
            .sum()
    };
    if metric.id == "rolling" {
        return Some(spent_between(now - 5.0 * 3_600.0, now) / pool);
    }
    let reset_ts = metric.resets_ts.filter(|ts| *ts != 0.0 && *ts > now)?;
    let (start, duration) = match metric.id.as_str() {
        "weekly" => (reset_ts - 7.0 * 86_400.0, 7.0 * 86_400.0),
        "monthly" => {
            let start = calendar_month_before(reset_ts);
            (start, reset_ts - start)
        }
        _ => return None,
    };
    if duration <= 0.0 {
        return None;
    }
    let elapsed = (now - start).min(duration).max(0.0);
    let basis = elapsed.max(86_400.0_f64.min(duration));
    let spent = spent_between(start, now);
    if basis <= 0.0 {
        return if spent == 0.0 { Some(0.0) } else { None };
    }
    Some(spent / (pool * (basis / duration)))
}

/// One usage field of a Claude transcript message, defaulting to zero.
fn usage_tokens(usage: &Value, key: &str) -> f64 {
    usage.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Python `_claude_token_cost`: a message's USD cost at its model family's
/// per-million-token rates.
pub fn claude_token_cost(model: &str, usage: &Value) -> f64 {
    let model = model.to_lowercase();
    let family = if model.contains("opus") {
        "opus"
    } else if model.contains("haiku") {
        "haiku"
    } else {
        "sonnet"
    };
    let rates = CLAUDE_TOKEN_RATES
        .iter()
        .find(|(name, _)| *name == family)
        .map(|(_, rates)| rates)
        .expect("family is one of the three rates");
    (usage_tokens(usage, "input_tokens") * rates[0]
        + usage_tokens(usage, "cache_read_input_tokens") * rates[1]
        + usage_tokens(usage, "cache_creation_input_tokens") * rates[2]
        + usage_tokens(usage, "output_tokens") * rates[3])
        / 1e6
}

/// Local Claude burn projection for a session window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClaudeLocalPace {
    pub burn_multiple: f64,
    pub projected_remaining_pct: f64,
}

/// Python `claude_local_pace`: project local Claude spend against the reset.
pub fn claude_local_pace(
    metric: &LaneWindow,
    events: &[Event],
    now: f64,
) -> Option<ClaudeLocalPace> {
    let reset_ts = metric.resets_ts.filter(|ts| *ts != 0.0 && *ts > now)?;
    let remaining = metric.remaining_pct;
    let sustain = metric.sustain_pct_day.filter(|sustain| *sustain != 0.0)?;
    let duration = match metric.id.as_str() {
        "five_hour" => 5.0 * 3_600.0,
        "seven_day" => 7.0 * 86_400.0,
        _ => return None,
    };
    let start = reset_ts - duration;
    let elapsed = (now - start).min(duration).max(0.0);
    let used = 100.0 - remaining;
    if elapsed <= 0.0 || used <= 0.0 {
        return None;
    }
    let spent: f64 = events
        .iter()
        .filter(|event| start <= event[0] && event[0] <= now)
        .map(|event| event[1])
        .sum();
    if spent <= 0.0 {
        return None;
    }
    let recent_days = 1.0_f64.min(elapsed / 86_400.0);
    let recent_start = now - recent_days * 86_400.0;
    let recent: f64 = events
        .iter()
        .filter(|event| recent_start <= event[0] && event[0] <= now && event[0] >= start)
        .map(|event| event[1])
        .sum();
    let rate_pct_day = (recent / spent) * used / recent_days;
    let days_left = metric.days_left.unwrap_or(0.0);
    Some(ClaudeLocalPace {
        burn_multiple: rate_pct_day / sustain,
        projected_remaining_pct: remaining - rate_pct_day * days_left,
    })
}

/// Python `classify`: the status label a lane metric shows.
pub fn classify(metric: &LaneWindow, exhausted: bool) -> String {
    if exhausted {
        return "THROTTLE".to_string();
    }
    let remaining = metric.remaining_pct;
    let days_left = metric.days_left.unwrap_or(0.0);
    if !is_session_id(&metric.id) && days_left > 1.0 && days_left <= 3.0 && remaining >= 30.0 {
        return "USE NOW (EXPIRING)".to_string();
    }
    match metric.burn_multiple {
        None => "ON PACE".to_string(),
        Some(_) if remaining >= 95.0 => "ON PACE".to_string(),
        Some(burn) if burn > 1.25 => "THROTTLE".to_string(),
        Some(burn) if burn < 0.85 => "SURPLUS".to_string(),
        Some(_) => "ON PACE".to_string(),
    }
}

/// Python `is_zai_peak`: weekday 01:00–04:59 in Toronto.
pub fn is_zai_peak(local: &DateTime<Tz>) -> bool {
    local.weekday().num_days_from_monday() < 5 && (1..=4).contains(&local.hour())
}

/// Python `fmt_sustain`: the daily allowance text of a metric.
pub fn fmt_sustain(metric: &LaneWindow) -> String {
    if is_session_id(&metric.id) {
        return "-".to_string();
    }
    if let Some(absolute) = metric.sustain_abs_day {
        return if metric.unit.as_deref() == Some("$") {
            format!("${absolute:.2}/day")
        } else {
            format!("{} cr/day", group_thousands(absolute))
        };
    }
    match metric.sustain_pct_day {
        None => "-".to_string(),
        Some(percent) => format!("{percent:.1}%/day"),
    }
}

/// Python `"{:,.0f}"`: round to an integer and group thousands with commas.
fn group_thousands(value: f64) -> String {
    let formatted = format!("{value:.0}");
    let (sign, digits) = match formatted.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", formatted.as_str()),
    };
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    format!("{sign}{out}")
}

/// Python `parse_free_flash_limits`: the published limits of a catalog row.
pub fn parse_free_flash_limits(row: &Value) -> FlashLimits {
    let limit = row.get("limit").filter(|limit| limit.is_object());
    FlashLimits {
        context: limit
            .and_then(|limit| limit.get("context"))
            .and_then(Value::as_i64),
        output: limit
            .and_then(|limit| limit.get("output"))
            .and_then(Value::as_i64),
        rate_limit: None,
        promo: FREE_FLASH_PROMO.to_string(),
    }
}

/// Python `%g` at six significant digits: fixed form for exponents
/// `-4..=5`, `1.23457e+06` style otherwise, trailing zeros stripped.
fn py_g(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("scientific formatting always has an exponent");
    let exponent: i32 = exponent.parse().expect("exponent is an integer");
    if !(-4..6).contains(&exponent) {
        let mantissa = strip_trailing_zeros(mantissa);
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", exponent.abs());
    }
    let decimals = (5 - exponent).max(0) as usize;
    strip_trailing_zeros(&format!("{value:.decimals$}"))
}

/// Removes trailing fractional zeros, keeping at least one digit.
fn strip_trailing_zeros(value: &str) -> String {
    let trimmed = if value.contains('.') {
        value.trim_end_matches('0').trim_end_matches('.')
    } else {
        value
    };
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Python `_fmt_token_count`: `1M`, `1.5k`, `999999`, `None` for no value.
pub fn fmt_token_count(value: Option<i64>) -> Option<String> {
    let value = value?;
    if value >= 1_000_000 && value % 1_000_000 == 0 {
        return Some(format!("{}M", py_g(value as f64 / 1_000_000.0)));
    }
    if value >= 1_000 {
        return Some(format!("{}k", py_g(value as f64 / 1_000.0)));
    }
    Some(value.to_string())
}

/// Python `free_flash_limits_summary`: `200k ctx / 8.192k out; ...`.
pub fn free_flash_limits_summary(limits: Option<&FlashLimits>) -> Option<String> {
    let limits = limits?;
    let mut parts = Vec::new();
    if let Some(context) = fmt_token_count(limits.context) {
        parts.push(format!("{context} ctx"));
    }
    if let Some(output) = fmt_token_count(limits.output) {
        parts.push(format!("{output} out"));
    }
    Some(if parts.is_empty() {
        "no published rate cap".to_string()
    } else {
        format!("{}; no published rate cap", parts.join(" / "))
    })
}

/// Python `_fmt_tokens_short`: `1.0M`, `999k`, `123`.
pub fn fmt_tokens_short(value: i64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{}k", value / 1_000)
    } else {
        value.to_string()
    }
}

/// Python `free_pool_summary`: the free Flash pool state for the dashboard.
pub fn free_pool_summary(free_flash: &FreeFlash, now: f64) -> FreePool {
    let quota = free_flash.quota.as_ref();
    let exhausted = quota.is_some_and(|quota| quota.exhausted);
    let buffer_reached = quota.is_some_and(|quota| quota.buffer_reached);
    let status = if exhausted {
        "EXHAUSTED"
    } else if free_flash.enabled {
        "FREE"
    } else if buffer_reached || free_flash.source == "buffer" {
        "BUFFER"
    } else {
        "DISABLED"
    };
    let mut until = quota.and_then(|quota| quota.until);
    let mut until_iso = quota.and_then(|quota| quota.until_iso.clone());
    if until.is_none_or(|until| until == 0.0) && buffer_reached {
        until = quota.and_then(|quota| quota.buffer_until);
        until_iso = quota.and_then(|quota| quota.buffer_until_iso.clone());
    }
    FreePool {
        status: status.to_string(),
        model: FREE_FLASH.to_string(),
        track: quota
            .map(|quota| quota.track.clone())
            .unwrap_or_else(|| "UNKNOWN".to_string()),
        limit_estimate: quota.and_then(|quota| quota.limit_estimate.clone()),
        remaining_tokens: quota.and_then(|quota| quota.remaining_tokens),
        remaining_steps: quota.and_then(|quota| quota.remaining_steps),
        buffer_tokens_30m: quota.map(|quota| quota.buffer_tokens_30m).unwrap_or(0),
        buffer_steps_30m: quota.map(|quota| quota.buffer_steps_30m).unwrap_or(0),
        buffer_reached,
        until_iso,
        resets_in: until
            .filter(|until| *until != 0.0)
            .map(|until| human_duration(Some(until - now))),
        steps_24h: quota.map(|quota| quota.steps_24h).unwrap_or(0),
        tokens_24h: quota.map(|quota| quota.tokens_24h).unwrap_or(0),
        hits_24h: quota.map(|quota| quota.hits_24h).unwrap_or(0),
        checked: quota.is_some_and(|quota| quota.checked),
        last_hit_iso: quota.and_then(|quota| quota.last_hit_iso.clone()),
        reason: free_flash.reason.clone(),
    }
}

/// Python `TRACK_LABELS`, with the raw track id as its own fallback label.
fn track_label(track: &str) -> &str {
    match track {
        "ON_TRACK" => "on track",
        "BUFFER" => "buffer reached",
        "UNKNOWN" => "unknown (no limit history yet)",
        _ => track,
    }
}

/// Python `free_track_line`: the 24h track label plus its estimate detail.
pub fn free_track_line(pool: &FreePool) -> String {
    let mut text = track_label(&pool.track).to_string();
    if matches!(pool.track.as_str(), "ON_TRACK" | "BUFFER") {
        if let Some(estimate) = &pool.limit_estimate {
            text.push_str(&format!(
                " ({} / {} tok 24h used; 30m buffer {} tok / {} steps)",
                fmt_tokens_short(pool.tokens_24h),
                fmt_tokens_short(estimate.tokens_24h),
                fmt_tokens_short(pool.buffer_tokens_30m),
                pool.buffer_steps_30m
            ));
        }
    }
    text
}

/// Python `free_table_pace`: used/limit tokens, `used tok/24h`, or an em dash.
pub fn free_table_pace(pool: &FreePool) -> String {
    let used = fmt_tokens_short(pool.tokens_24h);
    if let Some(estimate) = &pool.limit_estimate {
        return format!("{used}/{}", fmt_tokens_short(estimate.tokens_24h));
    }
    if pool.tokens_24h == 0 && !pool.checked {
        return DASH.to_string();
    }
    format!("{used} tok/24h")
}

/// Python `free_pool_line`: one dashboard line for the free Flash pool.
pub fn free_pool_line(pool: &FreePool) -> String {
    let head = match pool.status.as_str() {
        "FREE" => "open".to_string(),
        "EXHAUSTED" => format!(
            "empty, resets in {}",
            pool.resets_in
                .as_deref()
                .filter(|text| !text.is_empty())
                .unwrap_or("?")
        ),
        "BUFFER" => "buffer reached, using paid Go".to_string(),
        _ => "disabled".to_string(),
    };
    let mut line = format!(
        "{head} ({} tok/24h, {} limit hits/24h)",
        fmt_tokens_short(pool.tokens_24h),
        pool.hits_24h
    );
    if !pool.track.is_empty() {
        line.push_str(&format!("; 24h track: {}", track_label(&pool.track)));
    }
    line
}
