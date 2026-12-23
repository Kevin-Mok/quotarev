//! RED-first test for card `revert-history`: history listing, revert and export
//! reproduce the recorded trees in `tests/golden/write_cases.jsonl`.
//!
//! Each case runs against a fresh temp tree that stands in for `$HOME`, with
//! `AI_PACE_RUST_*` seams pointed inside it, so nothing reads or writes
//! `~/.cache/ai-pace`. Process env and cwd are shared, so every test serializes
//! on `ENV_LOCK` like `tests/paths.rs` does.

mod common;

use ai_pace_rust::history::{
    export_usage_history_to, load_quota_payload, revert_last_to, show_history_to,
};
use ai_pace_rust::paths::Paths;
use chrono::DateTime;
use serde_json::{Map, Value};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());
static COUNTER: AtomicU64 = AtomicU64::new(0);
const HOME_TOKEN: &str = "<home>";
const SEAMS: &[&str] = &[
    "AI_PACE_RUST_HOME",
    "AI_PACE_RUST_LC",
    "AI_PACE_RUST_STATE_DIR",
    "AI_PACE_RUST_OPENCODE_DB",
    "AI_PACE_RUST_QUOTA_BIN",
    "AI_PACE_RUST_CLAUDE_PROJECTS",
    "AI_PACE_RUST_CODEX_CONFIG",
    "AI_PACE_STATE",
    "AI_PACE_OPENCODE_DB",
];

fn temp_home(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let home = env::temp_dir().join(format!(
        "ai-pace-rust-history-{}-{}-{}",
        tag,
        std::process::id(),
        n
    ));
    fs::create_dir_all(&home).expect("create temp home");
    home
}

fn case(id: &str) -> Value {
    common::golden_lines("write_cases.jsonl")
        .into_iter()
        .find(|line| line["id"] == id)
        .unwrap_or_else(|| panic!("write_cases.jsonl has no case {id}"))
}

fn content(spec: &Value) -> (String, u32, Option<i64>) {
    if let Some(text) = spec.as_str() {
        return (text.to_string(), 0o644, None);
    }
    let text = spec["content"].as_str().expect("setup content string");
    let mode = spec.get("mode").and_then(Value::as_u64).unwrap_or(0o644) as u32;
    let age = spec.get("mtime_s_ago").and_then(Value::as_i64);
    (text.to_string(), mode, age)
}

fn write_setup(home: &Path, setup: &Value, now: f64) {
    let entries = setup.as_object().expect("setup object");
    for (rel, spec) in entries {
        let (mut text, mode, age) = content(spec);
        text = text.replace(HOME_TOKEN, &home.to_string_lossy());
        let path = home.join(rel);
        fs::create_dir_all(path.parent().expect("setup parent")).expect("create setup parent");
        fs::write(&path, &text).expect("write setup file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod setup");
        }
        if let Some(age) = age {
            let modified = std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_micros(((now - age as f64) * 1e6) as u64);
            fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .expect("open setup file")
                .set_modified(modified)
                .expect("set setup mtime");
        }
    }
}

fn read_tree(root: &Path) -> Map<String, Value> {
    let mut files = Map::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = fs::read_dir(&dir)
            .unwrap_or_else(|err| panic!("read_dir {}: {err}", dir.display()))
            .map(|entry| entry.expect("dir entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                stack.push(path);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .expect("tree path under root")
                    .to_string_lossy()
                    .into_owned();
                let text = fs::read_to_string(&path)
                    .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
                files.insert(rel, Value::String(fold(text, root)));
            }
        }
    }
    files
}

fn fold(text: String, home: &Path) -> String {
    text.replace(&home.to_string_lossy().into_owned(), HOME_TOKEN)
}

/// `gen_write.py` normalization: parsed JSON with volatile keys removed.
fn json_normalized(text: &str) -> Value {
    common::strip_volatile(serde_json::from_str(text).expect("valid JSON"))
}

fn compare_file(rel: &str, actual: &str, expected: &str) {
    if rel.ends_with(".jsonl") {
        let actual_lines: Vec<&str> = actual.lines().filter(|l| !l.trim().is_empty()).collect();
        let expected_lines: Vec<&str> = expected.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(
            actual_lines.len(),
            expected_lines.len(),
            "{rel}: line count differs"
        );
        for (index, (actual_line, expected_line)) in
            actual_lines.iter().zip(expected_lines.iter()).enumerate()
        {
            common::assert_json_eq(
                &json_normalized(actual_line),
                &json_normalized(expected_line),
            );
            let _ = index;
        }
    } else if rel.ends_with(".json") {
        common::assert_json_eq(&json_normalized(actual), &json_normalized(expected));
    } else {
        assert_eq!(actual, expected, "{rel}: content differs");
    }
}

struct Outcome {
    exit: u32,
    stdout: String,
    stderr: String,
}

/// Runs one recorded case through `action` with a fresh temp `$HOME`.
fn run_case<F>(id: &str, action: F)
where
    F: FnOnce(&Paths, f64, &mut Vec<u8>) -> Result<u32, String>,
{
    let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let record = case(id);
    let now: f64 = DateTime::parse_from_rfc3339(record["now"].as_str().expect("now string"))
        .expect("parse now")
        .timestamp() as f64;
    let home = temp_home(id);
    let original_dir = env::current_dir().expect("cwd");
    write_setup(&home, &record["setup"], now);

    env::set_var("AI_PACE_RUST_HOME", &home);
    env::set_var("AI_PACE_RUST_LC", home.join("linux-config"));
    env::set_var("AI_PACE_RUST_STATE_DIR", home.join(".cache/ai-pace"));
    env::set_var(
        "AI_PACE_RUST_OPENCODE_DB",
        home.join(".local/share/opencode/opencode.db"),
    );
    env::set_var("AI_PACE_RUST_QUOTA_BIN", home.join("bin/quota-axi"));
    env::set_var("AI_PACE_RUST_CLAUDE_PROJECTS", home.join(".claude/projects"));
    env::set_var("AI_PACE_RUST_CODEX_CONFIG", home.join(".codex/config.toml"));
    env::remove_var("AI_PACE_STATE");
    env::remove_var("AI_PACE_OPENCODE_DB");
    env::set_current_dir(&home).expect("chdir into temp home");

    let paths = Paths::from_env();
    let mut stdout = Vec::new();
    let stderr = Vec::new();
    let result = action(&paths, now, &mut stdout);
    let outcome = Outcome {
        exit: *result.as_ref().unwrap_or(&1),
        stdout: fold(String::from_utf8(stdout).expect("utf8 stdout"), &home),
        stderr: fold(String::from_utf8(stderr).expect("utf8 stderr"), &home),
    };
    let actual_tree = read_tree(&home);

    env::set_current_dir(&original_dir).expect("restore cwd");
    for key in SEAMS {
        env::remove_var(key);
    }

    assert_eq!(
        outcome.stdout,
        record["stdout"].as_str().expect("stdout string"),
        "{id}: stdout differs"
    );
    assert_eq!(
        outcome.stderr,
        record["stderr"].as_str().expect("stderr string"),
        "{id}: stderr differs"
    );
    assert_eq!(
        outcome.exit,
        record["exit"].as_u64().expect("exit number") as u32,
        "{id}: exit code differs"
    );

    let expected_tree = record["expected_files"]
        .as_object()
        .expect("expected_files object");
    let mut actual_keys: Vec<&String> = actual_tree.keys().collect();
    let mut expected_keys: Vec<&String> = expected_tree.keys().collect();
    actual_keys.sort();
    expected_keys.sort();
    assert_eq!(actual_keys, expected_keys, "{id}: file set differs");
    for (rel, expected) in expected_tree {
        let actual = actual_tree[rel].as_str().expect("actual text");
        let expected = expected.as_str().expect("expected text");
        compare_file(rel, actual, expected);
    }

    result.unwrap_or_else(|err| panic!("{id}: action failed: {err}"));
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn revert_last_restores_the_latest_backup() {
    run_case("W2", |paths, _, out| {
        revert_last_to(paths, out).map_err(|err| err.to_string())
    });
}

#[test]
fn show_history_lists_applied_changes() {
    run_case("W3", |paths, _, out| {
        show_history_to(paths, out).map_err(|err| err.to_string())
    });
}

#[test]
fn export_usage_history_writes_the_ledger() {
    run_case("W7", |paths, now, out| {
        let quota = load_quota_payload(paths);
        let db = paths.opencode_db.clone();
        export_usage_history_to(
            out,
            Path::new("ledger.json"),
            now,
            Some(db.as_path()),
            quota.as_ref(),
            None,
        )
        .map_err(|err| err.to_string())
    });
}

#[test]
fn revert_last_without_backups_exits_one() {
    run_case("W8", |paths, _, out| {
        revert_last_to(paths, out).map_err(|err| err.to_string())
    });
}

/// Differential fixture: the expected ledger below is `build_usage_history`
/// output from `dot_local/bin/ai_pace_history.py` on the same SQLite rows,
/// quota payload and clock. It pins the cost table, the Toronto day split,
/// event merging, cooldown minutes and quota windows that W7 cannot reach
/// because its ledger is empty.
#[test]
fn usage_history_matches_the_python_ledger() {
    use ai_pace_rust::history::build_usage_history;
    use serde_json::json;

    let dir = temp_home("ledger");
    let db = dir.join("opencode.db");
    let connection = rusqlite::Connection::open(&db).expect("open fixture db");
    connection
        .execute_batch("create table session_message (time_created integer, data text);")
        .expect("create fixture table");
    let base: i64 = 1_797_361_200_000; // 2026-12-15T19:00:00+00:00
    let rows = [
        (
            0,
            json!({"model": {"providerID": "opencode", "id": "deepseek-v4.1-flash-free"},
                   "tokens": {"input": 10, "output": 5, "reasoning": 1,
                              "cache": {"read": 2, "write": 3}},
                   "finish": "stop"}),
        ),
        (
            1_000,
            json!({"model": {"providerID": "opencode-go", "id": "deepseek-v4.1-flash"},
                       "tokens": {"input": 1000, "output": 200, "reasoning": 50,
                                  "cache": {"read": 400, "write": 10}},
                       "finish": "tool-calls"}),
        ),
        (
            2_000,
            json!({"model": {"providerID": "opencode-go", "id": "glm-5.3"},
                       "tokens": {"input": 100, "output": 20, "reasoning": 0,
                                  "cache": {"read": 5, "write": 1}}}),
        ),
        (
            3_600_000,
            json!({"model": {"providerID": "opencode-go", "id": "kimi-k3.1-pro"},
                           "error": {"message": "Free usage limit reached",
                                     "retryAfterMs": 600_000}}),
        ),
        (
            7_200_000,
            json!({"model": {"providerID": "opencode-go", "id": "kimi-k3.1-pro"},
                           "error": {"message": "Free usage limit reached"}}),
        ),
        (
            9_000_000,
            json!({"model": {"providerID": "opencode-go", "id": "kimi-k3.1-pro"},
                           "error": {"message": "other"}}),
        ),
        (
            26 * 3_600_000,
            json!({"model": {"providerID": "opencode", "id": "deepseek-v4.1-flash-free"},
                                "tokens": {"input": 4, "output": 2, "reasoning": 0,
                                           "cache": {"read": 1, "write": 0}},
                                "finish": "tool-calls"}),
        ),
        (
            27 * 3_600_000,
            json!({"model": {"providerID": "opencode-go", "id": "deepseek-v4.1-flash"},
                                "tokens": {"input": 7, "output": 3, "reasoning": 0,
                                           "cache": {"read": 0, "write": 0}}}),
        ),
    ];
    for (offset, data) in rows {
        connection
            .execute(
                "insert into session_message values (?1, ?2)",
                [&(base + offset).to_string(), &data.to_string()],
            )
            .expect("insert fixture row");
    }
    drop(connection);

    let quota: Value = serde_json::from_str(
        r#"{"providers": [
            {"provider": "opencode-go", "windows": [
                {"id": "rolling", "percentRemaining": 42.5},
                {"id": "weekly", "percentRemaining": 71},
                {"id": "monthly", "percentRemaining": 88}]},
            {"provider": "claude", "windows": [
                {"id": "five_hour", "percentRemaining": 55},
                {"id": "seven_day", "percentRemaining": 66}]}]}"#,
    )
    .expect("quota payload");
    let actual = build_usage_history(1_797_361_200.0, Some(db.as_path()), Some(&quota), None)
        .expect("build usage history");
    let expected: Value = serde_json::from_str(
        r#"{
            "daily": {
                "2026-12-15": {
                    "by_model": {
                        "opencode-go/deepseek-v4.1-flash": {
                            "cached_in": 400, "est_allowance_usd": 0.000303,
                            "out": 250, "steps": 1, "uncached_in": 1010},
                        "opencode-go/glm-5.3": {
                            "cached_in": 5, "est_allowance_usd": 9.2e-05,
                            "out": 20, "steps": 1, "uncached_in": 101},
                        "opencode/deepseek-v4.1-flash-free": {
                            "cached_in": 2, "est_allowance_usd": 0.0,
                            "out": 6, "steps": 1, "uncached_in": 13}},
                    "free_pool": {"exhaustion_hits": 2, "fallback_minutes": 490.02,
                                  "steps": 1, "tokens": 21},
                    "quota_eod": {
                        "claude_5h_pct": 55.0, "claude_7d_pct": 66.0,
                        "codex_30d_pct": null, "go_30d_pct": 88.0,
                        "go_5h_pct": 42.5, "go_7d_pct": 71.0,
                        "zai_7d_pct": null}},
                "2026-12-16": {
                    "by_model": {
                        "opencode-go/deepseek-v4.1-flash": {
                            "cached_in": 0, "est_allowance_usd": 3e-06,
                            "out": 3, "steps": 1, "uncached_in": 7},
                        "opencode/deepseek-v4.1-flash-free": {
                            "cached_in": 1, "est_allowance_usd": 0.0,
                            "out": 2, "steps": 1, "uncached_in": 4}},
                    "free_pool": {"exhaustion_hits": 0, "fallback_minutes": 960.0,
                                  "steps": 1, "tokens": 7},
                    "quota_eod": {
                        "claude_5h_pct": null, "claude_7d_pct": null,
                        "codex_30d_pct": null, "go_30d_pct": null,
                        "go_5h_pct": null, "go_7d_pct": null,
                        "zai_7d_pct": null}}
            },
            "free_limit_events": [
                {"free_steps_before_hit": 1, "free_tokens_before_hit": 21,
                 "retry_after_ms": 600000,
                 "timestamp_utc": "2026-12-15T20:00:00+00:00"},
                {"free_steps_before_hit": 1, "free_tokens_before_hit": 21,
                 "retry_after_ms": 86400000,
                 "timestamp_utc": "2026-12-15T21:00:00+00:00"}
            ],
            "meta": {
                "currency_note": "USD allowance estimates: uncached_in includes input+cache_write, cached_in is cache_read, out includes output+reasoning; free/non-Go models are $0.",
                "earliest_date": "2026-12-15",
                "last_updated_utc": "2026-12-15T19:00:00+00:00",
                "latest_date": "2026-12-16",
                "schema_version": 1,
                "total_days_recorded": 2
            }
        }"#,
    )
    .expect("expected ledger");
    common::assert_json_eq(&actual, &expected);
    let _ = fs::remove_dir_all(&dir);
}
