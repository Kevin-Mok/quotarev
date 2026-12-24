//! Golden parity for `claude::load` against `usage_cases.jsonl`.
//!
//! Every case whose `loader` is `load_claude_usage` is replayed with its
//! fixture directory resolved under `tests/golden/`. The state directory is a
//! fresh temp tree, so the run never reads or writes live state.

mod common;

use std::path::{Path, PathBuf};

use ai_pace_rust::claude::load;
use ai_pace_rust::paths::Paths;
use common::{assert_json_eq, golden_dir, golden_lines};

/// Builds `Paths` with the given Claude projects root and cache state dir.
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

#[test]
fn golden_claude_usage_cases() {
    let golden = golden_dir();
    let mut checked = 0;
    for case in golden_lines("usage_cases.jsonl") {
        if case["loader"].as_str() != Some("load_claude_usage") {
            continue;
        }
        let db = case["db"].as_str().expect("db is a string");
        let now = case["now"].as_f64().expect("now is a number");
        let projects = golden.join(db);
        let state = common::temp_home("golden-claude");
        let usage = load(&paths_for(&projects, &state), now);
        assert_json_eq(
            &serde_json::to_value(&usage).expect("usage serializes"),
            &case["expected"],
        );
        checked += 1;
    }
    assert!(
        checked >= 2,
        "expected at least two load_claude_usage cases, found {checked}"
    );
}
