//! RED-first test for card `backup`: backups, atomic writes and history lines
//! land exactly where Python `atomic_write`, `new_backup_batch`, `backup_file`
//! and `log_change` put them.
//!
//! Every test builds `Paths` from `AI_PACE_RUST_STATE_DIR` inside a fresh temp
//! home, so nothing touches `~/.cache/ai-pace`. Process env is shared, so the
//! tests serialize on `ENV_LOCK` like `tests/paths.rs` does.

use ai_pace_rust::backup::{atomic_write, backup_file, log_change_at, new_backup_batch_at};
use ai_pace_rust::paths::Paths;
use chrono::{TimeZone, Timelike, Utc};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());
static COUNTER: AtomicU64 = AtomicU64::new(0);

const SEAMS: &[&str] = &["AI_PACE_RUST_HOME", "AI_PACE_RUST_STATE_DIR"];

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = env::temp_dir().join(format!(
        "ai-pace-rust-{}-{}-{}",
        tag,
        std::process::id(),
        n
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// A temp `HOME` plus `Paths` whose `state_dir` is `<home>/.cache/ai-pace-rust`,
/// exactly the constant Python would derive from that `HOME`.
fn paths_with_state(tag: &str) -> (Paths, PathBuf) {
    let home = temp_dir(tag);
    let state = home.join(".cache/ai-pace-rust");
    env::set_var("AI_PACE_RUST_HOME", &home);
    env::set_var("AI_PACE_RUST_STATE_DIR", &state);
    let paths = Paths::from_env();
    (paths, home)
}

fn clear_seams() {
    for key in SEAMS {
        env::remove_var(key);
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

/// `%Y%m%dT%H%M%S%fZ` in Python, where `%f` is microseconds.
const STAMP: &str = "20261222T183001123456Z";

#[test]
fn atomic_write_creates_parents_and_replaces_content() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let (_paths, home) = paths_with_state("atomic-write");
    clear_seams();

    let path = home.join("dot_config/opencode/opencode.json");
    assert!(!path.exists());

    atomic_write(&path, "{\"one\": 1}\n").expect("first write");
    assert_eq!(read(&path), "{\"one\": 1}\n");

    atomic_write(&path, "{\"two\": 2}\n").expect("replacement write");
    assert_eq!(read(&path), "{\"two\": 2}\n");

    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    assert!(!tmp.exists(), "the temp file must be renamed away");
}

#[test]
fn new_backup_batch_names_batches_in_python_format() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let (paths, _home) = paths_with_state("batch-name");
    clear_seams();

    let now = Utc
        .with_ymd_and_hms(2026, 12, 22, 18, 30, 1)
        .unwrap()
        .with_nanosecond(123_456_000)
        .unwrap();

    let first = new_backup_batch_at(&paths, now).expect("first batch");
    assert_eq!(first.parent(), Some(paths.state_dir.join("backups").as_path()));
    assert_eq!(first.file_name().unwrap().to_str(), Some(STAMP));
    assert!(first.is_dir());

    // A second batch in the same microsecond takes Python's `-N` suffix.
    let second = new_backup_batch_at(&paths, now).expect("second batch");
    assert_eq!(second.file_name().unwrap().to_str(), Some("20261222T183001123456Z-1"));

    let third = new_backup_batch_at(&paths, now).expect("third batch");
    assert_eq!(third.file_name().unwrap().to_str(), Some("20261222T183001123456Z-2"));
    assert!(third.is_dir());
}

#[test]
fn backup_file_copies_into_batch_and_returns_that_path() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let (paths, home) = paths_with_state("backup-copy");
    clear_seams();

    let src = home.join("linux-config/dot_config/opencode/opencode.json");
    fs::create_dir_all(src.parent().unwrap()).expect("src parents");
    fs::write(&src, "{\"editor\": \"x\"}\n").expect("write src");

    let now = Utc.with_ymd_and_hms(2026, 12, 22, 18, 30, 1).unwrap();
    let batch = new_backup_batch_at(&paths, now).expect("batch");
    let dst = backup_file(&paths, &src, Some(&batch)).expect("backup");

    assert_eq!(dst, batch.join("0"));
    assert_eq!(read(&dst), "{\"editor\": \"x\"}\n");

    let manifest = read(&batch.join("manifest.json"));
    let value: serde_json::Value = serde_json::from_str(&manifest).expect("manifest json");
    let files = value["files"].as_array().expect("files array");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["path"], serde_json::json!(src.to_string_lossy()));
    assert_eq!(files[0]["backup"], serde_json::json!("0"));
    assert_eq!(files[0]["existed"], serde_json::json!(true));
    assert_eq!(value.as_object().unwrap().len(), 1, "only a files key");
}

#[test]
fn backup_file_records_a_missing_file_and_dedupes_the_same_path() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let (paths, home) = paths_with_state("backup-missing");
    clear_seams();

    let src = home.join(".claude/CLAUDE.md");
    let now = Utc.with_ymd_and_hms(2026, 12, 22, 18, 30, 1).unwrap();
    let batch = new_backup_batch_at(&paths, now).expect("batch");

    let dst = backup_file(&paths, &src, Some(&batch)).expect("missing-file backup");
    assert_eq!(dst, batch.join("0"));
    assert!(!dst.exists(), "a missing source writes no backup payload");

    // Python returns the recorded path without appending a second entry.
    let again = backup_file(&paths, &src, Some(&batch)).expect("repeat backup");
    assert_eq!(again, dst);

    let value: serde_json::Value =
        serde_json::from_str(&read(&batch.join("manifest.json"))).expect("manifest json");
    let files = value["files"].as_array().expect("files array");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["existed"], serde_json::json!(false));

    // A different path takes the next index in the same batch.
    fs::create_dir_all(src.parent().unwrap()).expect("src parents");
    fs::write(&src, "context\n").expect("now the file exists");
    let other = home.join(".codex/config.toml");
    fs::create_dir_all(other.parent().unwrap()).expect("other parents");
    fs::write(&other, "[model]\n").expect("write other");
    let other_dst = backup_file(&paths, &other, Some(&batch)).expect("second path");
    assert_eq!(other_dst, batch.join("1"));
    assert_eq!(read(&other_dst), "[model]\n");
}

#[test]
fn backup_file_defaults_to_a_new_batch() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let (paths, home) = paths_with_state("backup-default-batch");
    clear_seams();

    let src = home.join(".claude/CLAUDE.md");
    fs::create_dir_all(src.parent().unwrap()).expect("src parents");
    fs::write(&src, "context\n").expect("write src");

    let dst = backup_file(&paths, &src, None).expect("default batch");
    let batch = dst.parent().expect("batch dir");
    assert_eq!(
        batch.parent(),
        Some(paths.state_dir.join("backups").as_path())
    );
    let name = batch.file_name().unwrap().to_str().unwrap();
    assert!(
        name.ends_with('Z') && name.len() >= STAMP.len(),
        "batch name {name} is not a Python timestamp"
    );
    assert_eq!(dst.file_name().unwrap().to_str(), Some("0"));
    assert_eq!(read(&dst), "context\n");
}

#[test]
fn log_change_appends_one_json_object_per_call() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let (paths, home) = paths_with_state("log-change");
    clear_seams();

    let target = home.join(".claude/CLAUDE.md");
    let history = paths.state_dir.join("history.jsonl");
    assert!(!history.exists());
    assert!(!paths.state_dir.exists(), "Python creates STATE_DIR lazily");

    let now = Utc
        .with_ymd_and_hms(2026, 12, 22, 18, 30, 1)
        .unwrap()
        .with_nanosecond(123_456_000)
        .unwrap();
    let detail = serde_json::json!({"old": "a", "new": "b", "reason": "apply"});
    log_change_at(&paths, now, "editor", &target, &detail).expect("first change");

    let later = Utc.with_ymd_and_hms(2026, 12, 22, 18, 30, 2).unwrap();
    log_change_at(&paths, later, "context", &target, &serde_json::json!("rewrote"))
        .expect("second change");

    let text = read(&history);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "one line per call");

    let first: serde_json::Value = serde_json::from_str(lines[0]).expect("line one");
    let keys: Vec<&String> = first.as_object().expect("object").keys().collect();
    assert_eq!(keys, ["ts", "knob", "path", "detail"], "Python key order");
    assert_eq!(first["knob"], serde_json::json!("editor"));
    assert_eq!(first["path"], serde_json::json!(target.to_string_lossy()));
    assert_eq!(first["detail"], detail);
    assert_eq!(
        first["ts"],
        serde_json::json!("2026-12-22T18:30:01.123456+00:00"),
        "Python datetime.isoformat() keeps microseconds and +00:00"
    );

    let second: serde_json::Value = serde_json::from_str(lines[1]).expect("line two");
    assert_eq!(
        second["ts"],
        serde_json::json!("2026-12-22T18:30:02+00:00"),
        "zero microseconds are suppressed like Python"
    );
    assert_eq!(second["detail"], serde_json::json!("rewrote"));
}
