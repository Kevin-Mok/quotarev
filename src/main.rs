//! CLI dispatch, ported from `main` in `dot_local/bin/executable_ai-pace`.
//! owned by card wire

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, IsTerminal};
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::{Map, Value};

use ai_pace_rust::apply;
use ai_pace_rust::args::{self, Args};
use ai_pace_rust::bench;
use ai_pace_rust::build::{build, BuildInputs};
use ai_pace_rust::cache;
use ai_pace_rust::claude;
use ai_pace_rust::context;
use ai_pace_rust::history;
use ai_pace_rust::mobile;
use ai_pace_rust::pace;
use ai_pace_rust::paths::Paths;
use ai_pace_rust::quota;
use ai_pace_rust::reload;
use ai_pace_rust::render;
use ai_pace_rust::snapshot;
use ai_pace_rust::term;
use ai_pace_rust::types::{FreeFlash, Roles, State, UsageData};
use ai_pace_rust::usage;
use ai_pace_rust::watch;

/// Exit code for a refused write flag when no Rust home is configured.
const WRITE_GUARD_EXIT: u32 = 2;

fn main() -> ExitCode {
    let argv: Vec<String> = env::args().skip(1).collect();
    if argv.iter().any(|flag| flag == "--help" || flag == "-h") {
        print!("{}", args::help());
        return ExitCode::SUCCESS;
    }
    if argv.iter().any(|flag| flag == "--version") {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let args = match args::parse(&argv) {
        Ok(args) => args,
        Err(err) => {
            eprint!("{}", err.report());
            return ExitCode::from(2);
        }
    };
    ExitCode::from(run(&args) as u8)
}

/// The parsed clock: unix seconds plus its wall time in Toronto.
struct Clock {
    now: f64,
    local: DateTime<Tz>,
}

impl Clock {
    fn live() -> Self {
        let now = now_seconds();
        Self {
            now,
            local: local_time(now),
        }
    }

    fn now_ms(&self) -> i64 {
        (self.now * 1000.0) as i64
    }
}

fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs_f64())
        .unwrap_or(0.0)
}

fn local_time(now: f64) -> DateTime<Tz> {
    let whole = now.floor() as i64;
    let nanos = ((now - now.floor()) * 1_000_000_000.0).max(0.0) as u32;
    DateTime::<Utc>::from_timestamp(whole, nanos.min(999_999_999))
        .unwrap_or_else(Utc::now)
        .with_timezone(&pace::TORONTO)
}

fn utc_time(now: f64) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(now as i64, 0).unwrap_or_else(Utc::now)
}

/// `datetime.fromisoformat(at).replace(tzinfo=TORONTO)`: relabel, never convert.
fn parse_at(text: &str) -> Option<Clock> {
    let naive = if let Ok(parsed) = DateTime::parse_from_rfc3339(text) {
        parsed.naive_local()
    } else if let Ok(parsed) = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f") {
        parsed
    } else {
        return None;
    };
    let local = pace::TORONTO.from_local_datetime(&naive).earliest()?;
    Some(Clock {
        now: local.timestamp() as f64,
        local,
    })
}

fn run(args: &Args) -> u32 {
    if needs_home(args) && !home_is_set() {
        eprintln!("ai-pace-rust: write flags need AI_PACE_RUST_HOME until switch-over");
        return WRITE_GUARD_EXIT;
    }

    let paths = Paths::from_env();
    let clock = match args.at.as_deref() {
        Some(text) => match parse_at(text) {
            Some(clock) => clock,
            None => {
                eprintln!("ai-pace: invalid --at value: {text}");
                return 2;
            }
        },
        None => Clock::live(),
    };

    if args.history {
        return match history::show_history(&paths) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("ai-pace: history failed: {err}");
                1
            }
        };
    }
    if args.revert {
        return match history::revert_last(&paths) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("ai-pace: revert failed: {err}");
                1
            }
        };
    }
    if let Some(path) = &args.export_history {
        let payload = load_quota_payload(&paths);
        return match history::export_usage_history(
            path,
            clock.now,
            Some(paths.opencode_db.as_path()),
            payload.as_ref(),
            None,
        ) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("ai-pace: export-history failed: {err}");
                1
            }
        };
    }
    if args.route_opencode {
        let free_flash =
            quota::free_flash_guard(clock.now, None, None, false, Some(&paths.opencode_db));
        let mut err = io::stderr();
        if let Err(error) = apply::route_opencode(
            &paths,
            utc_time(clock.now),
            Some(&free_flash),
            true,
            &mut err,
        ) {
            eprintln!("ai-pace: route failed: {error}");
        }
        return 0;
    }
    if args.sync_if_due && args.at.is_none() {
        let quota = match resolve_payload(&paths, clock.now) {
            Ok(payload) => payload,
            Err(err) => {
                eprintln!("ai-pace: quota-axi --json failed: {err}");
                return 1;
            }
        };
        let now = clock.now;
        let local = clock.local;
        let build_state = |payload: &Value| {
            let free_flash =
                quota::free_flash_guard(now, None, None, false, Some(&paths.opencode_db));
            direct_state(&paths, now, local, payload, free_flash)
        };
        let mut err = io::stderr();
        return match apply::sync_if_due(
            &paths,
            utc_time(now),
            &quota,
            false,
            &build_state,
            &mut err,
        ) {
            Ok(code) => code as u32,
            Err(error) => {
                eprintln!("ai-pace: sync failed: {error}");
                1
            }
        };
    }

    let is_tty = io::stdout().is_terminal();
    let mut watch_interval = args.watch;
    if watch_interval.is_none() && args.is_dashboard() && !args.once && is_tty && args.at.is_none()
    {
        watch_interval = Some(args::DEFAULT_WATCH_SECONDS);
    }
    if args.is_dashboard() {
        if let Some(interval) = watch_interval {
            return run_watch(&paths, args, &clock, interval, is_tty);
        }
    }

    let payload = match resolve_payload(&paths, clock.now) {
        Ok(payload) => payload,
        Err(err) => {
            eprintln!("ai-pace: quota-axi --json failed: {err}");
            return 1;
        }
    };
    let file = cache::refresh_all(&paths, clock.now_ms());
    let free_flash =
        quota::free_flash_guard_from_rows(clock.now, None, None, args.at.is_some(), &file.rows);
    let state = cached_state_from_file(&paths, &clock, &payload, free_flash, &file);

    if args.at.is_none() {
        if let Err(err) = write_state(&paths, &state, &payload) {
            eprintln!("ai-pace: quota-axi --json failed: {err}");
            return 1;
        }
        if !args.quiet && !(args.json && env::var("AI_PACE_USE_CACHE").as_deref() == Ok("1")) {
            if let Err(err) = apply::apply_context_file(&paths, &state) {
                eprintln!("ai-pace: quota-axi --json failed: {err}");
                return 1;
            }
        }
    }

    if args.quiet {
        return 0;
    }
    if args.model_bench {
        let color = !args.plain && env::var_os("NO_COLOR").is_none() && is_tty;
        let paint = |text: &str, style: Option<&str>| -> String {
            paint_bench(text, style, args.plain, color)
        };
        let lines = bench::render_kimi(&state, true, args.plain, color, &paint);
        println!("{}", context::abbrev_ds(&lines.join("\n")));
        return 0;
    }
    if args.json {
        println!(
            "{}",
            python_json_dumps(&python_state_value(&state, &payload))
        );
        return 0;
    }
    if args.context {
        println!("{}", context::context_block(&state));
        return 0;
    }
    if let Some(harness) = &args.harness {
        return match context::for_harness(&state, harness) {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(err) => {
                eprintln!("ai-pace: {err}");
                2
            }
        };
    }
    if let Some(role) = &args.model_role {
        return match role_value(&state.roles, role) {
            Some((model, _command)) => {
                println!("{model}");
                0
            }
            None => {
                eprintln!("ai-pace: unknown role {role}");
                2
            }
        };
    }
    if let Some(role) = &args.command_role {
        return match role_value(&state.roles, role) {
            Some((_model, command)) => {
                println!("{command}");
                0
            }
            None => {
                eprintln!("ai-pace: unknown role {role}");
                2
            }
        };
    }
    if args.apply {
        let mut out = io::stdout();
        return match apply::apply_all(&paths, &state, args.yes, utc_time(clock.now), &mut out) {
            Ok(code) => code as u32,
            Err(err) => {
                eprintln!("ai-pace: apply failed: {err}");
                1
            }
        };
    }

    let color = !args.plain && env::var_os("NO_COLOR").is_none() && is_tty;
    let width = if args.wide {
        None
    } else {
        Some(term::terminal_size().0)
    };
    let text = if args.mobile && !args.wide {
        mobile::render_mobile(
            &state,
            width.unwrap_or(44),
            args.plain,
            color,
            args.details,
            args.debug,
        )
    } else {
        render::render(&state, args.plain, color, args.details, args.debug, width)
    };
    println!("{text}");
    0
}

/// Write flags are refused until the Rust binary owns the live state.
fn needs_home(args: &Args) -> bool {
    args.apply || args.revert || args.route_opencode || (args.sync_if_due && args.at.is_none())
}

fn home_is_set() -> bool {
    env::var_os("AI_PACE_RUST_HOME").is_some_and(|value| !value.is_empty())
}

/// `quota-axi` payload for one-shot modes: fresh cache first, then a fetch.
fn resolve_payload(paths: &Paths, now: f64) -> Result<Value, String> {
    match snapshot::load_snapshot(paths, now) {
        snapshot::Snapshot::Fresh(payload) => Ok(payload),
        snapshot::Snapshot::Stale(_, _) | snapshot::Snapshot::Missing => {
            eprintln!("\u{23f3} ai-pace-rust: fetching quota\u{2026}");
            snapshot::fetch_snapshot(paths)
        }
    }
}

/// Python `_opencode_db_path` as the loaders echo it: the raw environment
/// string, so a relative fixture path stays relative.
fn db_label(paths: &Paths) -> String {
    for key in ["AI_PACE_RUST_OPENCODE_DB", "AI_PACE_OPENCODE_DB"] {
        if let Some(value) = env::var_os(key).filter(|value| !value.is_empty()) {
            return value.to_string_lossy().into_owned();
        }
    }
    paths.opencode_db.to_string_lossy().into_owned()
}

/// One-shot state: database-direct loaders, exactly like Python `build`.
fn direct_state(
    paths: &Paths,
    now: f64,
    local: DateTime<Tz>,
    quota: &Value,
    free_flash: FreeFlash,
) -> State {
    let label = db_label(paths);
    let usage = UsageData {
        claude: claude::load(paths, now),
        workload: usage::workload(now, &paths.opencode_db, &label),
        go_flash: usage::go_flash_spend(now, &paths.opencode_db, &label),
        opendesign: usage::opendesign_spend(now, &paths.opencode_db, &label),
    };
    let free_flash = serialized(&free_flash);
    build(&BuildInputs {
        now,
        local,
        quota: quota.clone(),
        free_flash: Some(free_flash),
        usage,
        codex_model: codex_model(paths),
    })
}

/// State from a refreshed usage cache file.
fn cached_state_from_file(
    paths: &Paths,
    clock: &Clock,
    quota: &Value,
    free_flash: FreeFlash,
    file: &cache::CacheFile,
) -> State {
    let label = db_label(paths);
    let mut workload = usage::workload_from_rows(clock.now, &file.rows, &label);
    workload.kimi_spend = Some(usage::kimi_all_time_from_map(&file.kimi_all_time));
    let usage = UsageData {
        claude: claude::load(paths, clock.now),
        workload,
        go_flash: usage::go_flash_spend_from_rows(clock.now, &file.rows, &label),
        opendesign: usage::opendesign_spend_from_rows(clock.now, &file.rows, &label),
    };
    let free_flash = serialized(&free_flash);
    build(&BuildInputs {
        now: clock.now,
        local: clock.local,
        quota: quota.clone(),
        free_flash: Some(free_flash),
        usage,
        codex_model: codex_model(paths),
    })
}

/// Python `codex_model`: the env override alone when set, else the live then
/// source config.
fn codex_model(paths: &Paths) -> Option<String> {
    let override_set = env::var_os("AI_PACE_RUST_CODEX_CONFIG")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("AI_PACE_CODEX_CONFIG").filter(|value| !value.is_empty()))
        .is_some();
    let candidates: Vec<&std::path::Path> = if override_set {
        vec![&paths.codex_config]
    } else {
        vec![&paths.codex_config, &paths.codex_config_src]
    };
    for path in candidates {
        let Ok(text) = fs::read_to_string(path) else {
            continue;
        };
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("model =") {
                let value = rest.trim().trim_matches(['"', '\'']);
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

/// `(model, command)` for a `roles` key, like `state["roles"].get(role)`.
fn role_value<'a>(roles: &'a Roles, role: &str) -> Option<(&'a str, &'a str)> {
    match role {
        "primary_swarm" => Some((
            roles.primary_swarm.model.as_str(),
            roles.primary_swarm.command.as_str(),
        )),
        "editor" => Some((roles.editor.model.as_str(), roles.editor.command.as_str())),
        "planning" => Some((
            roles.planning.model.as_str(),
            roles.planning.command.as_str(),
        )),
        "vision" => Some((roles.vision.model.as_str(), roles.vision.command.as_str())),
        "overflow" => Some((
            roles.overflow.model.as_str(),
            roles.overflow.command.as_str(),
        )),
        _ => None,
    }
}

/// Python `write_state`: `routing-state.json` with no trailing newline.
fn write_state(paths: &Paths, state: &State, quota: &Value) -> io::Result<()> {
    fs::create_dir_all(&paths.state_dir)?;
    let target = paths.state_dir.join("routing-state.json");
    let tmp = paths.state_dir.join("routing-state.json.tmp");
    fs::write(&tmp, python_json_dumps(&python_state_value(state, quota)))?;
    fs::rename(&tmp, &target)
}

fn serialized<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("state is serializable")
}

/// The state as Python would hold it: insertion-ordered maps, and numbers that
/// `build` copied from the quota payload keep their integer form.
fn python_state_value(state: &State, quota: &Value) -> Value {
    let mut value = serialized(state);
    restore_quota_integers(&mut value, quota);
    reorder_python_objects(&mut value);
    value
}

/// Python `window_metric` copies `pace.burnMultiple` verbatim, so a quota
/// integer stays an integer. Rust stores the metric as `f64`; put the original
/// JSON number back when the value is unchanged.
fn restore_quota_integers(state: &mut Value, quota: &Value) {
    let Some(providers) = quota.get("providers").and_then(Value::as_array) else {
        return;
    };
    let Some(lanes) = state.get_mut("lanes").and_then(Value::as_array_mut) else {
        return;
    };
    for lane in lanes.iter_mut() {
        let Some(provider) = lane
            .get("provider")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        let windows = lane.get_mut("windows").and_then(Value::as_array_mut);
        let Some(windows) = windows else {
            continue;
        };
        for window in windows.iter_mut() {
            let Some(id) = window.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(raw) = raw_burn_multiple(providers, &provider, id) else {
                continue;
            };
            if !raw.is_i64() && !raw.is_u64() {
                continue;
            }
            if window.get("burn_multiple").and_then(Value::as_f64) != raw.as_f64() {
                continue;
            }
            if let Some(field) = window.get_mut("burn_multiple") {
                *field = raw.clone();
            }
        }
    }
}

/// The quota payload's `pace.burnMultiple` for one provider window.
fn raw_burn_multiple<'a>(providers: &'a [Value], provider: &str, id: &str) -> Option<&'a Value> {
    providers
        .iter()
        .find(|entry| entry.get("provider").and_then(Value::as_str) == Some(provider))?
        .get("windows")?
        .as_array()?
        .iter()
        .find(|window| window.get("id").and_then(Value::as_str) == Some(id))?
        .get("pace")?
        .get("burnMultiple")
}

/// Python dictionaries keep their insertion order; `serde` keeps the struct's
/// field order. Rewrite the nested maps whose Python order differs.
fn reorder_python_objects(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if let Some(order) = python_key_order(map) {
                let mut old = std::mem::take(map);
                let mut keys: Vec<String> = old.keys().cloned().collect();
                keys.sort_by_key(|key| {
                    order
                        .iter()
                        .position(|known| known == key)
                        .unwrap_or(usize::MAX)
                });
                for key in keys {
                    if let Some(child) = old.remove(&key) {
                        map.insert(key, child);
                    }
                }
            }
            for (_, child) in value
                .as_object_mut()
                .expect("value is still an object")
                .iter_mut()
            {
                reorder_python_objects(child);
            }
        }
        Value::Array(items) => {
            for item in items {
                reorder_python_objects(item);
            }
        }
        _ => {}
    }
}

/// Python key orders for the state objects whose field order differs.
fn python_key_order(map: &Map<String, Value>) -> Option<&'static [&'static str]> {
    if map.len() == 4 && map.contains_key("cache_write") {
        return Some(&["input", "cache_read", "output", "cache_write"]);
    }
    if map.contains_key("monthly_requests") {
        return Some(&[
            "name",
            "monthly_usd",
            "cad_monthly",
            "monthly_pool_usd",
            "weekly_pool_usd",
            "five_hour_pool_usd",
            "daily_ceiling_usd",
            "monthly_requests",
            "weekly_requests",
            "five_hour_requests",
            "upgrade_cad",
            "windows",
            "replay",
        ]);
    }
    if map.contains_key("sessions") && map.contains_key("remaining_requests") {
        return Some(&[
            "pool_usd",
            "remaining_pct",
            "remaining_usd",
            "token_headroom_m",
            "remaining_requests",
            "sessions",
        ]);
    }
    if map.contains_key("copies_per_month_hybrid") {
        return if map.keys().any(|key| key.ends_with("_kimi")) {
            Some(&[
                "copies_per_month_100pct_kimi",
                "copies_per_month_hybrid",
                "usable_m_tokens_per_cad_kimi",
                "usable_m_tokens_per_cad_hybrid",
            ])
        } else {
            Some(&[
                "copies_per_month_100pct_minimax",
                "copies_per_month_hybrid",
                "usable_m_tokens_per_cad_minimax",
                "usable_m_tokens_per_cad_hybrid",
            ])
        };
    }
    if map.contains_key("buffer_until_iso") {
        return Some(&[
            "steps_24h",
            "tokens_24h",
            "hits_24h",
            "exhausted",
            "checked",
            "track",
            "limit_estimate",
            "buffer_tokens_30m",
            "buffer_steps_30m",
            "buffer_reached",
            "buffer_until",
            "buffer_until_iso",
            "reason",
        ]);
    }
    if map.contains_key("enabled") && map.contains_key("source") {
        return Some(&["enabled", "reason", "limits", "source", "quota"]);
    }
    if map.contains_key("sustain_pct_day") {
        return Some(&[
            "id",
            "label",
            "remaining_pct",
            "resets_in",
            "resets_in_seconds",
            "resets_at",
            "days_left",
            "sustain_pct_day",
            "sustain_abs_day",
            "unit",
            "burn_multiple",
            "pool",
            "resets_ts",
            "status",
            "pace_source",
            "local_spend_usd",
            "manual_check",
        ]);
    }
    None
}

/// `json.dumps(value, indent=2)` with its default `ensure_ascii=True`.
fn python_json_dumps(value: &Value) -> String {
    let json = serde_json::to_string_pretty(value).expect("value is serializable");
    escape_non_ascii(&json)
}

/// Escapes every non-ASCII code point as Python's `ensure_ascii` does.
fn escape_non_ascii(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        if code <= 0x7f {
            out.push(ch);
        } else if code > 0xffff {
            let value = code - 0x1_0000;
            let high = 0xd800 + (value >> 10);
            let low = 0xdc00 + (value & 0x3ff);
            out.push_str(&format!("\\u{high:04x}\\u{low:04x}"));
        } else {
            out.push_str(&format!("\\u{code:04x}"));
        }
    }
    out
}

/// The renderer's own `paint` for `render_kimi`'s callback.
fn paint_bench(text: &str, style: Option<&str>, plain: bool, color: bool) -> String {
    match style {
        Some(style) if !plain && color && !style.is_empty() => {
            let code = match style {
                "bold" => "1",
                "yellow" => "33",
                "red" => "31",
                other => other,
            };
            format!("\x1b[{code}m{text}\x1b[0m\x1b[38;2;230;237;243m")
        }
        _ => text.to_owned(),
    }
}

/// Python `_opencode_db_path` for the history export, with the 60 s timeout.
fn load_quota_payload(paths: &Paths) -> Option<Value> {
    if let Ok(payload) = snapshot::fetch_snapshot(paths) {
        if payload.get("providers").is_some_and(Value::is_array) {
            return Some(payload);
        }
    }
    let state_dir = env::var_os("AI_PACE_STATE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| paths.state_dir.clone());
    let text = fs::read_to_string(state_dir.join("routing-state.json")).ok()?;
    let data: Value = serde_json::from_str(&text).ok()?;
    if data.is_object() && data.get("providers").is_some_and(Value::is_array) {
        Some(data)
    } else {
        None
    }
}

// ---------- watch ----------

/// One refresher reading: quota payload, cached usage rows and free Flash
/// verdict, so a frame never touches the database or the network.
type RefresherReading = (Value, cache::CacheFile, FreeFlash);

fn run_watch(paths: &Paths, args: &Args, clock: &Clock, interval: f64, is_tty: bool) -> u32 {
    install_sigint();
    let at_mode = args.at.is_some();
    let reload_monitor = if at_mode {
        None
    } else {
        reload::ReloadPlan::from_paths(paths).map(|plan| {
            let trailing: Vec<OsString> = env::args_os().skip(1).collect();
            reload::ReloadMonitor::spawn(plan, Duration::from_secs(1), trailing)
        })
    };
    let color = !args.plain && env::var_os("NO_COLOR").is_none() && is_tty;
    let wide = args.wide;
    let mobile = args.mobile && !args.wide;
    let plain = args.plain;
    let details = args.details;
    let debug = args.debug;
    // A narrow launch (raw 27pt before font scaling) must not pin the dashboard
    // to the compact/mobile layout: the width is re-read per frame. The
    // alternate screen stays on so clear-frame paints never pile up in kitty's
    // scrollback while the window is still narrow.
    let alt_screen = true;

    let (latest, receiver) = if at_mode {
        let payload = snapshot::load_snapshot(paths, clock.now);
        let payload = match payload {
            snapshot::Snapshot::Fresh(payload) => payload,
            snapshot::Snapshot::Stale(payload, _) => payload,
            snapshot::Snapshot::Missing => match snapshot::fetch_snapshot(paths) {
                Ok(payload) => payload,
                Err(_) => Value::Null,
            },
        };
        let file = cache::refresh_all(paths, clock.now_ms());
        let free_flash = quota::free_flash_guard_from_rows(clock.now, None, None, true, &file.rows);
        (
            Some((payload, file, free_flash)),
            None::<mpsc::Receiver<RefresherReading>>,
        )
    } else {
        let (sender, receiver) = mpsc::channel();
        let refresher_paths = paths.clone();
        thread::spawn(move || {
            let mut payload: Option<Value> = None;
            let mut last_fetch: Option<Instant> = None;
            let tick = interval.max(0.2);
            loop {
                let now = now_seconds();
                let fetch_due = last_fetch.is_none_or(|at| at.elapsed() >= Duration::from_secs(30));
                if fetch_due {
                    payload = match snapshot::fetch_snapshot(&refresher_paths) {
                        Ok(payload) => Some(payload),
                        Err(_) => match snapshot::load_snapshot(&refresher_paths, now) {
                            snapshot::Snapshot::Fresh(payload)
                            | snapshot::Snapshot::Stale(payload, _) => Some(payload),
                            snapshot::Snapshot::Missing => payload.take(),
                        },
                    };
                    last_fetch = Some(Instant::now());
                }
                if let Some(current) = payload.clone() {
                    let now_ms = (now * 1000.0) as i64;
                    let file = cache::refresh_all(&refresher_paths, now_ms);
                    let free_flash =
                        quota::free_flash_guard_from_rows(now, None, None, false, &file.rows);
                    if sender.send((current, file, free_flash)).is_err() {
                        return;
                    }
                }
                thread::sleep(Duration::from_secs_f64(tick));
            }
        });
        (None, Some(receiver))
    };

    let mut latest = latest;
    let fixed_now = if at_mode { Some(clock.now) } else { None };
    let fixed_local = if at_mode { Some(clock.local) } else { None };
    let mut render_once = || -> Result<String, String> {
        if let Some(receiver) = &receiver {
            while let Ok(next) = receiver.try_recv() {
                latest = Some(next);
            }
        }
        let Some((payload, file, free_flash)) = latest.as_ref() else {
            return Ok("\u{23f3} Loading\u{2026}".to_string());
        };
        let frame_clock = match (fixed_now, fixed_local) {
            (Some(now), Some(local)) => Clock { now, local },
            _ => Clock::live(),
        };
        let state = cached_state_from_file(paths, &frame_clock, payload, free_flash.clone(), file);
        // Python's live `watch_frame` persists the frame's state and re-applies
        // the routing context; the `--at` frame only renders.
        if fixed_now.is_none() {
            write_state(paths, &state, payload).map_err(|err| err.to_string())?;
            apply::apply_context_file(paths, &state).map_err(|err| err.to_string())?;
        }
        let columns = if wide {
            None
        } else {
            Some(term::terminal_size().0)
        };
        Ok(if mobile {
            mobile::render_mobile(&state, columns.unwrap_or(44), plain, color, details, debug)
        } else {
            render::render(&state, plain, color, details, debug, columns)
        })
    };
    let mut sleep = |seconds: f64| sleep_until_interrupt(seconds);
    let mut out = io::stdout();
    let mut poll_reload = || {
        reload_monitor
            .as_ref()
            .and_then(reload::ReloadMonitor::poll)
    };
    let mut execv = |argv: &[OsString]| -> u32 {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new(&argv[0]);
        command.args(&argv[1..]);
        // A successful exec replaces this process and never returns.
        let err = command.exec();
        eprintln!("ai-pace-rust: reload exec failed: {err}");
        1
    };
    let mut hooks = watch::WatchHooks {
        poll_reload: Some(&mut poll_reload),
        execv: Some(&mut execv),
    };
    watch::watch_dashboard_with_hooks(
        &mut render_once,
        interval,
        plain,
        &mut out,
        &mut sleep,
        is_tty,
        alt_screen,
        &mut hooks,
    )
}

/// Sleep in short slices so a Ctrl-C lands within a frame, not after a tick.
fn sleep_until_interrupt(seconds: f64) {
    let deadline = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
    while Instant::now() < deadline {
        if watch::INTERRUPTED.load(Ordering::SeqCst) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// SIGINT sets [`watch::INTERRUPTED`], which the loop turns into exit 130.
fn install_sigint() {
    extern "C" fn handler(_signal: libc::c_int) {
        watch::INTERRUPTED.store(true, Ordering::SeqCst);
    }
    // SAFETY: the handler only stores to an atomic flag, which is async-signal
    // safe; installing it is the one allowed signal mutation.
    unsafe {
        libc::signal(libc::SIGINT, handler as *const () as libc::sighandler_t);
    }
}
