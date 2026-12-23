//! Golden test for card `quota`: `free_flash_guard` reproduces every
//! `free_flash` value in `tests/golden/state_cases.jsonl`.
//!
//! The golden cases call Python `free_flash_guard(now, cache_path=<temp>,
//! fetcher=<fixed catalog>, read_only=True, db_path=<relative fixture>)`, so
//! this test injects the same catalog, writes only into a temp tree, points
//! `AI_PACE_RUST_*` at it and maps the relative `db_path` onto
//! `tests/golden/`.

mod common;

use ai_pace_rust::quota::{self, free_flash_guard};
use ai_pace_rust::usage::{self, RowPred};
use chrono::DateTime;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::MutexGuard;

use common::{assert_json_eq, golden_dir, golden_lines, temp_home};

static ENV_LOCK: Mutex<()> = Mutex::new(());

/// The fixed OpenCode catalog the Python golden generator hands the guard.
fn catalog() -> Value {
    json!({
        "data": [{
            "id": "deepseek-v4.1-flash-free",
            "limit": {"context": 200000, "output": 8192},
            "cost": {
                "text": {
                    "input": {"price": 0, "cache": {"read": 0}},
                    "output": {"price": 0}
                },
                "cache": {"read": 0, "write": 0}
            }
        }]
    })
}

/// One temp tree with the `AI_PACE_RUST_*` seams pointed at it.
struct Env {
    dir: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl Env {
    fn new(tag: &str) -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let dir = temp_home(tag);
        env::set_var("AI_PACE_RUST_HOME", &dir);
        env::set_var("AI_PACE_RUST_STATE_DIR", dir.join("state"));
        env::set_var("AI_PACE_RUST_OPENCODE_DB", dir.join("missing.db"));
        env::remove_var("AI_PACE_FREE_FLASH");
        env::remove_var("AI_PACE_OPENCODE_DB");
        Self { dir, _guard: guard }
    }
}

/// Resolves the golden `inputs.opencode.db_path` (`fixtures/<name>.db`).
fn fixture(relative: &str) -> PathBuf {
    let path = golden_dir().join(relative);
    assert!(path.is_file(), "fixture missing: {}", path.display());
    path
}

fn now_of(record: &Value) -> f64 {
    let at = record["at"].as_str().expect("case has a string `at`");
    DateTime::parse_from_rfc3339(at)
        .unwrap_or_else(|err| panic!("case `at` {at} is not RFC 3339: {err}"))
        .timestamp() as f64
}

#[test]
fn golden_state_cases_match_python() {
    let env = Env::new("golden-quota");
    let payload = catalog();
    let payload_text = serde_json::to_string(&payload).expect("catalog serializes");
    let fetcher = |_url: &str| Ok::<String, String>(payload_text.clone());

    let cases = golden_lines("state_cases.jsonl");
    assert_eq!(cases.len(), 28, "state_cases.jsonl changed shape");

    for record in &cases {
        let id = record["id"].as_str().expect("case id");
        let db_rel = record["inputs"]["opencode"]["db_path"]
            .as_str()
            .unwrap_or_else(|| panic!("{id}: inputs.opencode.db_path is not a string"));
        let db = fixture(db_rel);
        let cache_path: PathBuf = env.dir.join("free-flash").join(format!("{id}.json"));
        assert!(!cache_path.exists(), "{id}: cache must start absent");
        let free_flash = free_flash_guard(
            now_of(record),
            Some(cache_path.as_path()),
            Some(&fetcher),
            true,
            Some(db.as_path()),
        );
        let actual = serde_json::to_value(&free_flash)
            .unwrap_or_else(|err| panic!("{id}: free_flash does not serialize: {err}"));
        assert_json_eq(&actual, &record["free_flash"]);
        assert!(
            !cache_path.exists(),
            "{id}: read_only must not write the catalog cache"
        );
    }
    drop(env);
}

/// A fresh catalog cache is reused without a probe; `read_only` writes nothing,
/// and going offline with a cache downgrades to `stale-cache`.
#[test]
fn cache_ttl_and_stale_fallback() {
    let env = Env::new("quota-cache");
    let now = 1_797_000_000.0_f64;
    let cache_path = env.dir.join("free-flash.json");
    let payload = catalog();
    let payload_text = serde_json::to_string(&payload).expect("catalog serializes");
    let live = |_url: &str| Ok::<String, String>(payload_text.clone());
    let offline = |_url: &str| Err::<String, String>("offline".to_string());

    let wrote = free_flash_guard(now, Some(&cache_path), Some(&live), false, None);
    assert_eq!(wrote.source, "live");
    assert!(cache_path.is_file(), "a writable probe caches the catalog");

    let cached = free_flash_guard(now + 3600.0, Some(&cache_path), Some(&offline), true, None);
    assert_eq!(cached.source, "cache");
    assert_eq!(
        cached.reason.as_deref(),
        Some("free Flash catalog entry is zero-cost")
    );

    let stale = free_flash_guard(
        now + 6.0 * 3600.0 + 1.0,
        Some(&cache_path),
        Some(&offline),
        true,
        None,
    );
    assert_eq!(stale.source, "stale-cache");
    assert!(
        stale
            .reason
            .as_deref()
            .unwrap_or_default()
            .ends_with("(stale cache; probe failed: offline)"),
        "unexpected stale reason: {:?}",
        stale.reason
    );

    let missing = free_flash_guard(
        now,
        Some(&env.dir.join("absent.json")),
        Some(&offline),
        true,
        None,
    );
    assert_eq!(missing.source, "probe-failed");
    assert!(missing.enabled, "no cache and no probe assumes free");
}

/// Card `free-quota-rows`: rows read from every committed fixture database
/// reproduce the database-direct quota block, verdict included.
#[test]
fn cached_rows_reproduce_database_direct_quota() {
    let now = 1_797_361_200.0_f64;
    for name in [
        "free-limit",
        "empty",
        "rolling",
        "opendesign",
        "kimi",
        "malformed",
    ] {
        let db = fixture(&format!("fixtures/{name}.db"));
        let rows = usage::read_rows(&db, i64::MIN, RowPred::All);
        assert_eq!(
            quota::detect_free_quota_from_rows(now, &rows),
            quota::detect_free_quota(now, Some(db.as_path())),
            "{name}: rows do not reproduce the database-direct quota"
        );
    }
}

/// Golden fixtures cover the DB cases; the unreadable path keeps the Python
/// wording and still reports the accumulated usage counters.
#[test]
fn unreadable_db_assumes_free() {
    let env = Env::new("quota-unreadable");
    let not_a_db = env.dir.join("not-a-db.db");
    fs::write(&not_a_db, b"this is not sqlite").expect("write fake db");
    let catalog_json = serde_json::to_string(&catalog()).expect("catalog serializes");
    let fetcher = |_url: &str| Ok::<String, String>(catalog_json.clone());
    let guard = free_flash_guard(
        1_797_000_000.0,
        Some(&env.dir.join("free-flash.json")),
        Some(&fetcher),
        true,
        Some(Path::new(&not_a_db)),
    );
    let quota = guard
        .quota
        .expect("unreadable DB still reports a quota block");
    assert!(!quota.checked);
    assert!(quota.reason.starts_with("OpenCode session DB unreadable ("));
    assert!(quota.reason.ends_with("); assuming free quota available"));
    assert!(guard.enabled, "an unreadable DB assumes the free quota");
}
