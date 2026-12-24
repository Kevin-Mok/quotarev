//! RED-first test for card `scaffold`: `Paths::from_env` honors every
//! `AI_PACE_RUST_*` seam and falls back to the Python constants.

use ai_pace_rust::paths::Paths;
use std::env;
use std::path::PathBuf;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

const SEAMS: &[&str] = &[
    "AI_PACE_RUST_HOME",
    "AI_PACE_RUST_LC",
    "AI_PACE_RUST_SRC",
    "AI_PACE_RUST_STATE_DIR",
    "AI_PACE_RUST_OPENCODE_DB",
    "AI_PACE_RUST_CLAUDE_PROJECTS",
    "AI_PACE_RUST_CODEX_CONFIG",
    "AI_PACE_RUST_QUOTA_FILE",
    "AI_PACE_RUST_QUOTA_BIN",
    "AI_PACE_RUST_OPENCODE_BIN",
    "AI_PACE_OPENCODE_DB",
    "AI_PACE_CLAUDE_PROJECTS",
    "AI_PACE_CODEX_CONFIG",
];

fn clear_seams() {
    for key in SEAMS {
        env::remove_var(key);
    }
}

#[test]
fn from_env_reads_overrides() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let home = PathBuf::from("/tmp/ocr-home");
    let lc = PathBuf::from("/tmp/ocr-lc");

    env::set_var("AI_PACE_RUST_HOME", &home);
    env::set_var("AI_PACE_RUST_LC", &lc);
    env::set_var("AI_PACE_RUST_SRC", "/tmp/ocr-src");
    env::set_var("AI_PACE_RUST_STATE_DIR", "/tmp/ocr-state");
    env::set_var("AI_PACE_RUST_OPENCODE_DB", "/tmp/ocr/opencode.db");
    env::set_var("AI_PACE_RUST_CLAUDE_PROJECTS", "/tmp/ocr/projects");
    env::set_var("AI_PACE_RUST_CODEX_CONFIG", "/tmp/ocr/config.toml");
    env::set_var("AI_PACE_RUST_QUOTA_FILE", "/tmp/ocr/quota.json");
    env::set_var("AI_PACE_RUST_QUOTA_BIN", "/tmp/ocr/quota-axi");
    env::set_var("AI_PACE_RUST_OPENCODE_BIN", "/tmp/ocr/opencode");

    let paths = Paths::from_env();
    clear_seams();

    assert_eq!(paths.home, home);
    assert_eq!(paths.lc, lc);
    assert_eq!(paths.src_root, PathBuf::from("/tmp/ocr-src"));
    assert_eq!(paths.state_dir, PathBuf::from("/tmp/ocr-state"));
    assert_eq!(paths.opencode_db, PathBuf::from("/tmp/ocr/opencode.db"));
    assert_eq!(paths.claude_projects, PathBuf::from("/tmp/ocr/projects"));
    assert_eq!(paths.codex_config, PathBuf::from("/tmp/ocr/config.toml"));
    assert_eq!(paths.quota_file, Some(PathBuf::from("/tmp/ocr/quota.json")));
    assert_eq!(paths.quota_bin, PathBuf::from("/tmp/ocr/quota-axi"));
    assert_eq!(paths.opencode_bin, PathBuf::from("/tmp/ocr/opencode"));
    assert_eq!(
        paths.opencode_live,
        home.join(".config/opencode/opencode.json")
    );
    assert_eq!(
        paths.opencode_src,
        lc.join("dot_config/opencode/opencode.json")
    );
    assert_eq!(paths.claude_md, home.join(".claude/CLAUDE.md"));
    assert_eq!(paths.codex_config_src, lc.join("dot_codex/config.toml"));
}

#[test]
fn fallback_chain_matches_python_constants() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let home = PathBuf::from("/tmp/ocr-default-home");
    clear_seams();
    env::set_var("HOME", &home);
    // An empty PATH keeps `opencode` lookup deterministic.
    let old_path = env::var_os("PATH");
    env::set_var("PATH", "");

    let paths = Paths::from_env();

    env::set_var("PATH", old_path.unwrap_or_default());
    clear_seams();

    assert_eq!(paths.home, home);
    assert_eq!(paths.lc, home.join("linux-config"));
    assert_eq!(paths.src_root, PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    assert_eq!(paths.state_dir, home.join(".cache/ai-pace-rust"));
    assert_eq!(
        paths.opencode_db,
        home.join(".local/share/opencode/opencode.db")
    );
    assert_eq!(paths.claude_projects, home.join(".claude/projects"));
    assert_eq!(paths.codex_config, home.join(".codex/config.toml"));
    assert_eq!(paths.quota_file, None);
    assert_eq!(paths.quota_bin, PathBuf::from("quota-axi"));
    assert_eq!(paths.opencode_bin, home.join(".opencode/bin/opencode"));
    assert_eq!(
        paths.opencode_live,
        home.join(".config/opencode/opencode.json")
    );
    assert_eq!(
        paths.opencode_src,
        home.join("linux-config/dot_config/opencode/opencode.json")
    );
    assert_eq!(paths.claude_md, home.join(".claude/CLAUDE.md"));
    assert_eq!(
        paths.codex_config_src,
        home.join("linux-config/dot_codex/config.toml")
    );
}

#[test]
fn python_alias_vars_are_read_before_defaults() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let home = PathBuf::from("/tmp/ocr-alias-home");
    clear_seams();
    env::set_var("HOME", &home);
    env::set_var("AI_PACE_OPENCODE_DB", "/tmp/alias/opencode.db");
    env::set_var("AI_PACE_CLAUDE_PROJECTS", "/tmp/alias/projects");
    env::set_var("AI_PACE_CODEX_CONFIG", "/tmp/alias/config.toml");

    let paths = Paths::from_env();
    clear_seams();

    assert_eq!(paths.opencode_db, PathBuf::from("/tmp/alias/opencode.db"));
    assert_eq!(paths.claude_projects, PathBuf::from("/tmp/alias/projects"));
    assert_eq!(paths.codex_config, PathBuf::from("/tmp/alias/config.toml"));

    // The AI_PACE_RUST_* seam wins over the Python alias.
    env::set_var("AI_PACE_RUST_CODEX_CONFIG", "/tmp/alias/rs-config.toml");
    let paths = Paths::from_env();
    clear_seams();
    assert_eq!(
        paths.codex_config,
        PathBuf::from("/tmp/alias/rs-config.toml")
    );
}
