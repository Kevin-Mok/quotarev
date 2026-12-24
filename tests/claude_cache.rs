//! Incremental Claude JSONL cache: append, rewrite and truncate.
//!
//! Each test loads the same tree twice through [`load`], once with a warm
//! `claude-usage-cache.json` and once with an empty state directory, and
//! requires both results to be identical. The cache is then inspected directly
//! so a test fails when the cache is stale rather than merely equal.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use ai_pace_rust::claude::load;
use ai_pace_rust::paths::Paths;
use common::assert_json_eq;

fn paths_for(projects: &Path, state: &Path) -> Paths {
    let home = state.join("home");
    Paths {
        home: home.clone(),
        lc: home.join("linux-config"),
        src_root: home.join("src-root"),
        state_dir: state.to_path_buf(),
        opencode_db: home.join(".local/share/opencode/opencode.db"),
        claude_projects: projects.to_path_buf(),
        opencode_live: home.join(".config/opencode/opencode.json"),
        opencode_src: home.join("linux-config/dot_config/opencode/opencode.json"),
        claude_md: home.join(".claude/CLAUDE.md"),
        codex_config: home.join(".codex/config.toml"),
        codex_config_src: home.join("linux-config/dot_codex/config.toml"),
        opencode_bin: PathBuf::from("opencode"),
        quota_bin: PathBuf::from("quota-axi"),
        quota_file: None,
    }
}

/// Project tree with one `session.jsonl` file holding `lines`.
fn tree_with(tag: &str, lines: &[&str]) -> PathBuf {
    let root = common::temp_home(tag);
    let projects = root.join("projects");
    let dir = projects.join("project");
    fs::create_dir_all(&dir).expect("create project dir");
    fs::write(dir.join("session.jsonl"), lines.join("\n") + "\n").expect("write jsonl");
    projects
}

/// A fresh state dir under the tree, so loads do not share a cache.
fn state_dir(tag: &str) -> PathBuf {
    let dir = common::temp_home(tag);
    dir
}

fn assistant_line(id: &str, model: &str, input: i64, output: i64) -> String {
    format!(
        "{{\"type\":\"assistant\",\"timestamp\":\"2026-12-15T14:00:00+00:00\",\"message\":{{\"id\":\"{id}\",\"model\":\"{model}\",\"usage\":{{\"input_tokens\":{input},\"cache_read_input_tokens\":0,\"cache_creation_input_tokens\":0,\"output_tokens\":{output}}}}}}}"
    )
}

/// Loads with a warm cache and once more with a cold cache, then requires the
/// two results to match.
fn warm_equals_cold(projects: &Path, state: &Path) {
    let warm = load(&paths_for(projects, state), 0.0);
    let cold_state = state_dir("claude-cold");
    let cold = load(&paths_for(projects, &cold_state), 0.0);
    assert_json_eq(
        &serde_json::to_value(&warm).expect("warm serializes"),
        &serde_json::to_value(&cold).expect("cold serializes"),
    );
}

fn cache_json(state: &Path) -> serde_json::Value {
    let path = state.join("claude-usage-cache.json");
    let text =
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    serde_json::from_str(&text).expect("cache parses")
}

#[test]
fn append_parses_only_new_bytes() {
    let first = assistant_line("a-1", "claude-sonnet-5-5", 12000, 3000);
    let second = assistant_line("a-2", "claude-haiku-5-5", 3000, 800);
    let projects = tree_with("claude-append", &[&first]);
    let state = state_dir("claude-append-state");
    let first_load = load(&paths_for(&projects, &state), 0.0);
    assert_eq!(first_load.events.len(), 1, "first load sees one event");

    let cache = cache_json(&state);
    let entry = &cache["files"][projects.join("project/session.jsonl").to_str().unwrap()];
    assert_eq!(
        entry["offset"].as_u64(),
        Some((first.len() + 1) as u64),
        "offset advances to the end of the parsed file"
    );

    let file = projects.join("project/session.jsonl");
    let mut text = fs::read_to_string(&file).expect("read jsonl");
    text.push_str(&second);
    text.push('\n');
    fs::write(&file, text).expect("append jsonl");

    let warm = load(&paths_for(&projects, &state), 0.0);
    assert_eq!(warm.events.len(), 2, "append adds the new event");
    warm_equals_cold(&projects, &state);
}

#[test]
fn rewrite_with_same_size_reparses() {
    let first = assistant_line("r-1", "claude-sonnet-5-5", 12000, 3000);
    let second = assistant_line("r-2", "claude-sonnet-5-5", 12000, 5000);
    assert_eq!(first.len(), second.len(), "same byte length");
    let projects = tree_with("claude-rewrite", &[&first]);
    let state = state_dir("claude-rewrite-state");
    let file = projects.join("project/session.jsonl");
    // Coarse filesystem timestamps can collide inside one rewrite tick; age
    // the first copy so the mtime guard sees the rewrite deterministically.
    age_file(&file, 60);
    let before = load(&paths_for(&projects, &state), 0.0);

    fs::write(&file, second + "\n").expect("rewrite jsonl");
    let after = load(&paths_for(&projects, &state), 0.0);
    assert_eq!(after.events.len(), 1, "rewrite keeps one event");
    assert_ne!(
        serde_json::to_value(&before).unwrap(),
        serde_json::to_value(&after).unwrap(),
        "rewrite changes the dedup key"
    );
    warm_equals_cold(&projects, &state);
}

/// Sets a file's modification time to `seconds` ago.
fn age_file(path: &Path, seconds: u64) {
    let stamp = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open for set_modified")
        .set_modified(stamp)
        .expect("set_modified");
}

#[test]
fn truncate_reparses_from_zero() {
    let kept = assistant_line("t-1", "claude-sonnet-5-5", 12000, 3000);
    let dropped = assistant_line("t-2", "claude-opus-5-5", 4000, 1200);
    let projects = tree_with("claude-truncate", &[&kept, &dropped]);
    let state = state_dir("claude-truncate-state");
    let before = load(&paths_for(&projects, &state), 0.0);
    assert_eq!(before.events.len(), 2, "both events before truncation");

    fs::write(projects.join("project/session.jsonl"), kept.clone() + "\n").expect("truncate jsonl");
    let after = load(&paths_for(&projects, &state), 0.0);
    assert_eq!(after.events.len(), 1, "truncation drops the second event");
    let cold = load(
        &paths_for(&projects, &state_dir("claude-truncate-cold")),
        0.0,
    );
    assert_json_eq(
        &serde_json::to_value(&after).unwrap(),
        &serde_json::to_value(&cold).unwrap(),
    );
}

#[test]
fn missing_projects_dir_is_unavailable() {
    let state = state_dir("claude-missing-state");
    let usage = load(&paths_for(&state.join("absent"), &state), 0.0);
    assert!(!usage.available);
    assert!(usage.events.is_empty());
}

#[test]
fn corrupt_cache_is_rebuilt() {
    let line = assistant_line("c-1", "claude-sonnet-5-5", 12000, 3000);
    let projects = tree_with("claude-corrupt", &[&line]);
    let state = state_dir("claude-corrupt-state");
    fs::write(state.join("claude-usage-cache.json"), "not json").expect("write corrupt cache");
    let usage = load(&paths_for(&projects, &state), 0.0);
    assert_eq!(usage.events.len(), 1, "corrupt cache still loads events");
    warm_equals_cold(&projects, &state);
}
