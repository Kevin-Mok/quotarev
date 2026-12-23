//! OpenCode SQLite usage loaders, ported from `load_opencode_workload` in
//! `dot_local/bin/ai_pace_benchmark.py` and `load_go_flash_spend` /
//! `load_opendesign_spend` in `dot_local/bin/ai_pace_history.py`.
//!
//! Every query is read-only and every SQL `LIKE` is evaluated on the raw
//! `data` text with ASCII case-insensitive matching, exactly like SQLite's
//! `LIKE`, so a match cannot depend on how the row parsed.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Timelike, Utc};
use chrono_tz::America::Toronto;
use rusqlite::{Connection, ErrorCode, OpenFlags};

use crate::cache::KimiEntry;
use crate::types::{
    GoFlashUsage, OpenDesignUsage, RawFlags, Spend, Tokens, UsageRow, UsageWindow, Workload,
};

/// USD per 1M tokens: Go DeepSeek Flash allowance rates.
pub const DEEPSEEK_FLASH_RATES: Rates = Rates {
    input: 0.15,
    cache_read: 0.003,
    cache_write: 0.15,
    output: 0.60,
};

/// USD per 1M tokens: Kimi K3.1 Pro list rates.
pub const KIMI_RATES: Rates = Rates {
    input: 2.00,
    cache_read: 0.20,
    cache_write: 2.00,
    output: 10.00,
};

/// USD per 1M tokens: MiniMax M4 list rates.
pub const MINIMAX_RATES: Rates = Rates {
    input: 0.80,
    cache_read: 0.05,
    cache_write: 0.80,
    output: 3.10,
};

/// Model ids the loaders filter on.
pub const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
/// Free-tier model id.
pub const FREE_FLASH: &str = "opencode/deepseek-v4.1-flash-free";
/// Kimi plan model id.
pub const KIMI_MODEL: &str = "opencode-go/kimi-k3.1-pro";
/// MiniMax plan model id.
pub const MINIMAX_M4: &str = "opencode-go/minimax-m4";

/// Price list for one model, USD per 1M tokens.
///
/// `cache_write` is priced as uncached input unless a provider supplies a
/// distinct write rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rates {
    pub input: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub output: f64,
}

/// The SQL filter a caller wants: a plain time window, a reconcile scan, or
/// the all-time Kimi `LIKE` scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowPred {
    /// `WHERE time_created > ?`
    All,
    /// `WHERE time_created > ? AND time_updated > ?`
    UpdatedAfter(i64),
    /// `WHERE data LIKE '%kimi-k3.1-pro%'` with no time window.
    KimiLike,
}

/// A 32-day and a 24-hour window both start before "now" by this many hours.
const DAY_SECONDS: f64 = 86_400.0;

/// Arithmetic shared by the loaders: Python `token_cost`.
pub fn token_cost(tokens: &Tokens, rates: &Rates) -> f64 {
    (tokens.input as f64 * rates.input
        + tokens.cache_read as f64 * rates.cache_read
        + tokens.cache_write as f64 * rates.cache_write
        + (tokens.output + tokens.reasoning) as f64 * rates.output)
        / 1_000_000.0
}

/// Python `total_tokens`.
pub fn total_tokens(tokens: &Tokens) -> i64 {
    tokens.input + tokens.cache_read + tokens.cache_write + tokens.output + tokens.reasoning
}

/// Python `round(value, 6)`: `format!` with six decimals rounds half to even on
/// the exact binary value, like Python's `round`.
pub fn round_6(value: f64) -> f64 {
    format!("{value:.6}")
        .parse::<f64>()
        .unwrap_or_else(|_| panic!("round_6: {value} is not a finite decimal"))
}

/// Python `benchmark._model_id`: `providerID/id`, `?` when a part is missing.
pub fn model_id(data: &serde_json::Value) -> String {
    let model = data.get("model").and_then(|value| value.as_object());
    let provider = model
        .and_then(|entry| entry.get("providerID"))
        .and_then(|value| value.as_str())
        .unwrap_or("?");
    let id = model
        .and_then(|entry| entry.get("id"))
        .and_then(|value| value.as_str())
        .unwrap_or("?");
    format!("{provider}/{id}")
}

/// Python `ai_pace_history._model_key`: the `providerID/id` key, but `None`
/// unless it matches `^[A-Za-z0-9][A-Za-z0-9._-]*/[A-Za-z0-9][A-Za-z0-9._-]*$`.
pub fn model_key(model: &str) -> Option<String> {
    let (provider, id) = model.split_once('/')?;
    if valid_model_part(provider) && valid_model_part(id) {
        Some(model.to_string())
    } else {
        None
    }
}

/// One half of the `MODEL_ID_RE` character rule.
fn valid_model_part(part: &str) -> bool {
    let mut chars = part.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Python `benchmark._raw_db_cost`: top-level `cost`, else `tokens.cost`, else
/// 0.0. A non-numeric value is 0.0, never an error.
pub fn raw_db_cost(data: &serde_json::Value) -> f64 {
    let tokens = data.get("tokens").and_then(|value| value.as_object());
    let cost = data
        .get("cost")
        .or_else(|| tokens.and_then(|entry| entry.get("cost")));
    cost.and_then(numberish).unwrap_or(0.0)
}

/// Python `float(value or 0)` for the value types rows carry.
fn numberish(value: &serde_json::Value) -> Option<f64> {
    match value {
        serde_json::Value::Number(number) => number.as_f64(),
        serde_json::Value::String(text) => text.trim().parse().ok(),
        serde_json::Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Python `int(value or 0)` for the value types rows carry.
fn intish(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.trunc() as i64)),
        serde_json::Value::String(text) => text.trim().parse::<i64>().ok().or_else(|| {
            text.trim()
                .parse::<f64>()
                .ok()
                .map(|value| value.trunc() as i64)
        }),
        serde_json::Value::Bool(flag) => Some(i64::from(*flag)),
        _ => None,
    }
}

/// Python `int(value or 0)`: an absent or `null` field is zero, an empty
/// string is zero, and a value Python cannot convert skips the whole row.
fn int_or_zero(value: Option<&serde_json::Value>) -> Option<i64> {
    match value {
        None | Some(serde_json::Value::Null) => Some(0),
        Some(serde_json::Value::String(text)) if text.is_empty() => Some(0),
        Some(other) => intish(other),
    }
}

/// Errors that Python raises are swallowed: a row is skipped, never fatal.
fn tokens_from_data(data: &serde_json::Value) -> Option<Tokens> {
    let tokens = data.get("tokens")?.as_object()?;
    let cache = tokens.get("cache").and_then(|value| value.as_object());
    let field = |key: &str| int_or_zero(tokens.get(key));
    let cache_field = |key: &str| int_or_zero(cache.and_then(|entry| entry.get(key)));
    Some(Tokens {
        input: field("input")?,
        cache_read: cache_field("read")?,
        cache_write: cache_field("write")?,
        output: field("output")?,
        reasoning: field("reasoning")?,
    })
}

/// SQLite `LIKE '%needle%'` with ASCII case folding, on the raw text.
fn ascii_contains(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Every `LIKE` probe of the Python sources, evaluated on `data`.
fn raw_flags(data: &str) -> RawFlags {
    RawFlags {
        free_usage_limit: ascii_contains(data, "free usage limit"),
        free_limit: ascii_contains(data, "FreeLimit"),
        free_usage_limit_marker: ascii_contains(data, "FreeUsageLimit"),
        kimi_k3_1_pro: ascii_contains(data, "kimi-k3.1-pro"),
        deepseek_v4_1_flash: ascii_contains(data, "deepseek-v4.1-flash"),
        opendesign: ascii_contains(data, "opendesign"),
        deepseek_v4_1_flash_free: ascii_contains(data, "deepseek-v4.1-flash-free"),
    }
}

/// Reads `session_message` rows, newest-created last.
///
/// Rows whose `data` is not a JSON object are skipped. A row without a `tokens`
/// object is kept with zero tokens and `tokens_present = false`: quota
/// detection still sees its `finish`/`error`, while the three loaders use the
/// marker to skip it exactly as Python's `isinstance(tokens, dict)` checks do.
/// A `tokens` object whose counters do not parse is dropped, matching the
/// loaders' `int()` failure. The database is opened read-only with a 5 s busy
/// timeout, like Python's `mode=ro` URI.
///
/// A database that cannot be read yields no rows, mirroring Python's
/// degrade-to-empty behaviour on the dashboard path.
pub fn read_rows(db: &Path, since_ms: i64, pred: RowPred) -> Vec<UsageRow> {
    query_rows(db, since_ms, pred).unwrap_or_default()
}

/// A failed `session_message` query: the loader-facing message plus the Python
/// exception class name `detect_free_quota` reports.
pub(crate) struct QueryError {
    message: String,
    class: &'static str,
}

impl QueryError {
    fn new(err: &rusqlite::Error, stage: &str) -> Self {
        Self {
            message: format!("{stage}: {err}"),
            class: sqlite_class(err),
        }
    }

    /// Python `exc.__class__.__name__` for this failure.
    pub(crate) fn class(&self) -> &'static str {
        self.class
    }
}

impl std::fmt::Display for QueryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl From<QueryError> for String {
    fn from(err: QueryError) -> Self {
        err.message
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

/// The fallible form of [`read_rows`], so a loader can report why it saw zero
/// rows and quota detection can keep Python's exception-class wording.
pub(crate) fn query_rows(
    db: &Path,
    since_ms: i64,
    pred: RowPred,
) -> Result<Vec<UsageRow>, QueryError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
    let connection = Connection::open_with_flags(db, flags)
        .map_err(|err| QueryError::new(&err, "unable to open database file"))?;
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|err| QueryError::new(&err, "unable to set busy timeout"))?;

    let columns = "SELECT id, time_created, time_updated, data FROM session_message";
    let mut sql = String::from(columns);
    let mut params: Vec<i64> = Vec::new();
    match pred {
        RowPred::All => {
            sql.push_str(" WHERE time_created > ? ORDER BY time_created");
            params.push(since_ms);
        }
        RowPred::UpdatedAfter(updated_ms) => {
            sql.push_str(" WHERE time_created > ? AND time_updated > ? ORDER BY time_created");
            params.push(since_ms);
            params.push(updated_ms);
        }
        RowPred::KimiLike => {
            sql.push_str(" WHERE data LIKE '%kimi-k3.1-pro%' ORDER BY time_created");
        }
    }

    let mut statement = connection
        .prepare(&sql)
        .map_err(|err| QueryError::new(&err, "unable to prepare query"))?;
    let rows = statement
        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
            let id: Option<String> = row.get(0)?;
            let created: Option<i64> = row.get(1)?;
            let updated: Option<i64> = row.get(2)?;
            let data: Option<String> = row.get(3)?;
            Ok((
                id.unwrap_or_default(),
                created.unwrap_or(0),
                updated.unwrap_or(0),
                data.unwrap_or_default(),
            ))
        })
        .map_err(|err| QueryError::new(&err, "unable to run query"))?;

    let mut out = Vec::new();
    for row in rows {
        let (id, created_ms, updated_ms, text) =
            row.map_err(|err| QueryError::new(&err, "unable to read row"))?;
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        if !data.is_object() {
            continue;
        }
        let tokens_present = data.get("tokens").is_some_and(serde_json::Value::is_object);
        let tokens = if tokens_present {
            let Some(tokens) = tokens_from_data(&data) else {
                continue;
            };
            tokens
        } else {
            zero_tokens()
        };
        out.push(UsageRow {
            id,
            created_ms,
            updated_ms,
            model: model_id(&data),
            tokens,
            tokens_present,
            cost: raw_db_cost(&data),
            finish: data
                .get("finish")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string),
            error: data
                .get("error")
                .map(ToString::to_string)
                .unwrap_or_default(),
            raw_flags: raw_flags(&text),
        });
    }
    Ok(out)
}

/// Accumulator behind Python `_new_spend`.
#[derive(Debug, Clone, PartialEq)]
struct SpendAcc {
    tokens: Tokens,
    steps: i64,
    db_cost: f64,
}

impl SpendAcc {
    fn new() -> Self {
        Self {
            tokens: zero_tokens(),
            steps: 0,
            db_cost: 0.0,
        }
    }

    fn add(&mut self, tokens: &Tokens, cost: f64) {
        add_tokens(&mut self.tokens, tokens);
        self.steps += 1;
        self.db_cost += cost;
    }

    fn finish(&self, rates: &Rates) -> Spend {
        Spend {
            tokens: self.tokens.clone(),
            steps: self.steps,
            db_cost: self.db_cost,
            total_tokens: total_tokens(&self.tokens),
            cost_usd: token_cost(&self.tokens, rates),
        }
    }
}

/// Python `_empty_tokens`.
fn zero_tokens() -> Tokens {
    Tokens {
        input: 0,
        cache_read: 0,
        cache_write: 0,
        output: 0,
        reasoning: 0,
    }
}

/// Python `_add_tokens`.
fn add_tokens(dst: &mut Tokens, src: &Tokens) {
    dst.input += src.input;
    dst.cache_read += src.cache_read;
    dst.cache_write += src.cache_write;
    dst.output += src.output;
    dst.reasoning += src.reasoning;
}

/// True when a row falls in the Toronto overnight window Python models at 20
/// local hours or later, or before 8.
fn overnight(created_ms: i64) -> bool {
    let Some(utc) = DateTime::<Utc>::from_timestamp_millis(created_ms) else {
        return false;
    };
    let hour = utc.with_timezone(&Toronto).hour();
    !(8..20).contains(&hour)
}

/// Python `load_opencode_workload`: rate-adjusted model spend plus replay
/// tokens for the `24h` and `3d` windows.
///
/// `db_label` is echoed as `db_path`, so a caller that resolved the database
/// through a seam keeps the exact string Python would print.
pub fn workload(now: f64, db: &Path, db_label: &str) -> Workload {
    let mut result = empty_workload(db_label);
    if db_label.is_empty() || !db.is_file() {
        result.error = Some("opencode.db not found".to_string());
        return result;
    }
    let since_3d = ((now - 3.0 * DAY_SECONDS) * 1000.0) as i64;
    let rows = match query_rows(db, since_3d, RowPred::All) {
        Ok(rows) => rows,
        Err(err) => {
            result.error = Some(err.to_string());
            return result;
        }
    };
    let kimi = match kimi_all_time(db) {
        Ok(kimi) => kimi,
        Err(err) => {
            result.error = Some(err.to_string());
            return result;
        }
    };
    let mut reduced = workload_from_rows(now, &rows, db_label);
    reduced.kimi_spend = Some(kimi);
    reduced
}

/// Empty `load_opencode_workload` result carrying the echoed database label.
fn empty_workload(db_label: &str) -> Workload {
    Workload {
        db_path: db_label.to_string(),
        available: false,
        windows: BTreeMap::new(),
        model_spend_24h: BTreeMap::new(),
        kimi_spend: None,
        error: None,
    }
}

/// Reduces already-read rows into `load_opencode_workload`'s result.
///
/// The `24h`/`3d` windows and the hybrid day/night split ignore rows older than
/// three days, exactly as the database-direct time filter does. Every Kimi row
/// present is summed into `kimi_spend`: a caller holding the all-time Kimi map
/// replaces that field with [`kimi_all_time_from_map`] so rows aged out of the
/// cache still count.
pub fn workload_from_rows(now: f64, rows: &[UsageRow], db_label: &str) -> Workload {
    let since_3d = ((now - 3.0 * DAY_SECONDS) * 1000.0) as i64;
    let since_24h = ((now - DAY_SECONDS) * 1000.0) as i64;

    let mut acc_24h = WindowAcc::new();
    let mut acc_3d = WindowAcc::new();
    let mut hybrid_day = zero_tokens();
    let mut hybrid_night = zero_tokens();
    let mut rolling: BTreeMap<String, SpendAcc> = BTreeMap::new();
    rolling.insert(KIMI_MODEL.to_string(), SpendAcc::new());
    rolling.insert(MINIMAX_M4.to_string(), SpendAcc::new());

    for row in rows {
        if !row.tokens_present {
            continue;
        }
        if row.created_ms > since_3d {
            acc_3d.add(row);
            if overnight(row.created_ms) {
                add_tokens(&mut hybrid_night, &row.tokens);
            } else {
                add_tokens(&mut hybrid_day, &row.tokens);
            }
        }
        if row.created_ms > since_24h {
            acc_24h.add(row);
            if let Some(spend) = rolling.get_mut(&row.model) {
                spend.add(&row.tokens, row.cost);
            }
        }
    }

    let mut windows = BTreeMap::new();
    windows.insert("24h".to_string(), acc_24h.finish());
    let total_3d = acc_3d.total_tokens();
    let day_tokens = total_tokens(&hybrid_day);
    let night_tokens = total_tokens(&hybrid_night);
    let hybrid_modeled = total_3d != 0 && night_tokens == 0;
    let mut window_3d = acc_3d.finish();
    let hybrid_cost = if hybrid_modeled {
        0.30 * window_3d.minimax_cost_usd + 0.70 * window_3d.deepseek_cost_usd
    } else {
        token_cost(&hybrid_day, &MINIMAX_RATES) + token_cost(&hybrid_night, &DEEPSEEK_FLASH_RATES)
    };
    window_3d.hybrid_cost_usd = Some(hybrid_cost);
    window_3d.hybrid_modeled = Some(hybrid_modeled);
    window_3d.hybrid_day_tokens = Some(day_tokens);
    window_3d.hybrid_night_tokens = Some(night_tokens);
    windows.insert("3d".to_string(), window_3d);

    let mut model_spend = BTreeMap::new();
    for (model, spend) in &rolling {
        let rates = if model == KIMI_MODEL {
            &KIMI_RATES
        } else {
            &MINIMAX_RATES
        };
        model_spend.insert(model.clone(), spend.finish(rates));
    }

    Workload {
        db_path: db_label.to_string(),
        available: true,
        windows,
        model_spend_24h: model_spend,
        kimi_spend: Some(kimi_spend_from_rows(rows)),
        error: None,
    }
}

/// One `24h` or `3d` bucket of Python `acc`.
struct WindowAcc {
    tokens: Tokens,
    steps: i64,
    models: BTreeMap<String, i64>,
}

impl WindowAcc {
    fn new() -> Self {
        Self {
            tokens: zero_tokens(),
            steps: 0,
            models: BTreeMap::new(),
        }
    }

    fn add(&mut self, row: &UsageRow) {
        add_tokens(&mut self.tokens, &row.tokens);
        self.steps += 1;
        *self.models.entry(row.model.clone()).or_insert(0) += 1;
    }

    fn total_tokens(&self) -> i64 {
        total_tokens(&self.tokens)
    }

    fn finish(&self) -> UsageWindow {
        UsageWindow {
            tokens: self.tokens.clone(),
            steps: self.steps,
            models: self.models.clone(),
            total_tokens: total_tokens(&self.tokens),
            kimi_cost_usd: token_cost(&self.tokens, &KIMI_RATES),
            minimax_cost_usd: token_cost(&self.tokens, &MINIMAX_RATES),
            deepseek_cost_usd: token_cost(&self.tokens, &DEEPSEEK_FLASH_RATES),
            hybrid_cost_usd: None,
            hybrid_modeled: None,
            hybrid_day_tokens: None,
            hybrid_night_tokens: None,
        }
    }
}

/// The all-time Kimi total: no time window, so it is never aged out.
pub fn kimi_all_time(db: &Path) -> Result<Spend, String> {
    Ok(kimi_spend_from_rows(&query_rows(
        db,
        i64::MIN,
        RowPred::KimiLike,
    )?))
}

/// Reduces Kimi rows to the all-time total; rows may come from any window.
fn kimi_spend_from_rows(rows: &[UsageRow]) -> Spend {
    let mut acc = SpendAcc::new();
    for row in rows {
        if !row.tokens_present {
            continue;
        }
        if !row.raw_flags.kimi_k3_1_pro || row.model != KIMI_MODEL {
            continue;
        }
        add_tokens(&mut acc.tokens, &row.tokens);
        acc.steps += 1;
        acc.db_cost += row.cost;
    }
    acc.finish(&KIMI_RATES)
}

/// The all-time Kimi total from the cache's id-to-entry map.
///
/// The cache keeps one entry per Kimi row id so a row aged out of the 32-day
/// window still counts. Each entry carries the tokens and the database's own
/// `cost`, so `db_cost` and `cost_usd` match [`kimi_all_time`] rather than
/// dropping the recorded cost.
pub fn kimi_all_time_from_map(map: &BTreeMap<String, KimiEntry>) -> Spend {
    let mut tokens = zero_tokens();
    let mut db_cost = 0.0;
    for entry in map.values() {
        add_tokens(&mut tokens, &entry.tokens);
        db_cost += entry.db_cost;
    }
    Spend {
        cost_usd: token_cost(&tokens, &KIMI_RATES),
        total_tokens: total_tokens(&tokens),
        steps: map.len() as i64,
        db_cost,
        tokens,
    }
}

/// Python `load_go_flash_spend`: paid `opencode-go` DeepSeek Flash events from
/// the last 32 days.
pub fn go_flash_spend(now: f64, db: &Path, db_label: &str) -> GoFlashUsage {
    let mut result = empty_go_flash_spend();
    if db_label.is_empty() || !db.is_file() {
        result.error = Some("opencode.db not found".to_string());
        return result;
    }
    let since_ms = ((now - 32.0 * DAY_SECONDS) * 1000.0) as i64;
    match query_rows(db, since_ms, RowPred::All) {
        Ok(rows) => go_flash_spend_from_rows(now, &rows, db_label),
        Err(err) => {
            result.error = Some(err.to_string());
            result
        }
    }
}

/// Empty `load_go_flash_spend` result.
fn empty_go_flash_spend() -> GoFlashUsage {
    GoFlashUsage {
        available: false,
        events: Vec::new(),
        error: None,
    }
}

/// Reduces already-read rows into `load_go_flash_spend`'s result.
///
/// Rows are filtered on the `deepseek-v4.1-flash` LIKE flag carried by
/// [`UsageRow`], the parsed model key, and the 32-day window.
pub fn go_flash_spend_from_rows(now: f64, rows: &[UsageRow], db_label: &str) -> GoFlashUsage {
    let mut result = empty_go_flash_spend();
    if db_label.is_empty() {
        result.error = Some("opencode.db not found".to_string());
        return result;
    }
    let since_ms = ((now - 32.0 * DAY_SECONDS) * 1000.0) as i64;
    for row in rows {
        if row.created_ms <= since_ms {
            continue;
        }
        if !row.tokens_present {
            continue;
        }
        if !row.raw_flags.deepseek_v4_1_flash {
            continue;
        }
        if model_key(&row.model).as_deref() != Some(GO_FLASH) {
            continue;
        }
        let cost = token_cost(&row.tokens, &DEEPSEEK_FLASH_RATES);
        if cost > 0.0 {
            result.events.push([row.created_ms as f64 / 1000.0, cost]);
        }
    }
    result.available = true;
    result
}

/// Python `load_opendesign_spend`: local `opendesign/*` spend events from
/// the last 7 days, with the recorded total rounded to six decimals.
pub fn opendesign_spend(now: f64, db: &Path, db_label: &str) -> OpenDesignUsage {
    let mut result = empty_opendesign_spend();
    if db_label.is_empty() || !db.is_file() {
        result.error = Some("opencode.db not found".to_string());
        return result;
    }
    let since_ms = ((now - 7.0 * DAY_SECONDS) * 1000.0) as i64;
    match query_rows(db, since_ms, RowPred::All) {
        Ok(rows) => opendesign_spend_from_rows(now, &rows, db_label),
        Err(err) => {
            result.error = Some(err.to_string());
            result
        }
    }
}

/// Empty `load_opendesign_spend` result.
fn empty_opendesign_spend() -> OpenDesignUsage {
    OpenDesignUsage {
        available: false,
        events: Vec::new(),
        spend_7d: 0.0,
        spend_7d_usd: 0.0,
        error: None,
    }
}

/// Reduces already-read rows into `load_opendesign_spend`'s result.
///
/// Rows are filtered on the `opendesign` LIKE flag, the `opendesign/` model
/// prefix, and the 7-day window; a row without a recorded cost falls back to
/// its list-rate cost, exactly as the database-direct loader does.
pub fn opendesign_spend_from_rows(now: f64, rows: &[UsageRow], db_label: &str) -> OpenDesignUsage {
    let mut result = empty_opendesign_spend();
    if db_label.is_empty() {
        result.error = Some("opencode.db not found".to_string());
        return result;
    }
    let since_ms = ((now - 7.0 * DAY_SECONDS) * 1000.0) as i64;
    let mut spend = 0.0;
    for row in rows {
        if row.created_ms <= since_ms {
            continue;
        }
        if !row.raw_flags.opendesign {
            continue;
        }
        let Some(key) = model_key(&row.model) else {
            continue;
        };
        if !key.starts_with("opendesign/") {
            continue;
        }
        let mut cost = row.cost;
        if cost <= 0.0 {
            cost = token_cost(&row.tokens, &DEEPSEEK_FLASH_RATES);
        }
        if cost > 0.0 {
            result.events.push([row.created_ms as f64 / 1000.0, cost]);
            spend += cost;
        }
    }
    result.spend_7d = round_6(spend);
    result.spend_7d_usd = result.spend_7d;
    result.available = true;
    result
}
