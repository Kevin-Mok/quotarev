//! Resolved filesystem locations. Every live path is an environment seam so
//! tests never read or write the Python state under `~/.cache/ai-pace`.
//! owned by card scaffold

use std::env;
use std::path::{Path, PathBuf};

/// Resolved paths for one process. Mirrors the module-level constants of
/// `dot_local/bin/executable_ai-pace`, with the `AI_PACE_RUST_*` seams that the
/// Python script does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub home: PathBuf,
    pub lc: PathBuf,
    /// Checkout that `--watch` rebuilds from; defaults to where this binary was compiled.
    pub src_root: PathBuf,
    pub state_dir: PathBuf,
    pub opencode_db: PathBuf,
    pub claude_projects: PathBuf,
    pub opencode_live: PathBuf,
    pub opencode_src: PathBuf,
    pub claude_md: PathBuf,
    pub codex_config: PathBuf,
    pub codex_config_src: PathBuf,
    pub opencode_bin: PathBuf,
    pub quota_bin: PathBuf,
    pub quota_file: Option<PathBuf>,
}

impl Paths {
    /// Read every seam from the environment. Settled order per path:
    /// `AI_PACE_RUST_*`, then the Python `AI_PACE_*` alias when one exists, then
    /// the constant from `executable_ai-pace`.
    pub fn from_env() -> Self {
        let home = env_path("AI_PACE_RUST_HOME")
            .or_else(|| env_path("HOME"))
            .unwrap_or_else(|| PathBuf::from("/"));
        let lc = env_path("AI_PACE_RUST_LC").unwrap_or_else(|| home.join("linux-config"));
        let src_root = env_path("AI_PACE_RUST_SRC")
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        let state_dir =
            env_path("AI_PACE_RUST_STATE_DIR").unwrap_or_else(|| home.join(".cache/ai-pace-rust"));
        let opencode_db = env_path("AI_PACE_RUST_OPENCODE_DB")
            .or_else(|| env_path("AI_PACE_OPENCODE_DB"))
            .unwrap_or_else(|| home.join(".local/share/opencode/opencode.db"));
        let claude_projects = env_path("AI_PACE_RUST_CLAUDE_PROJECTS")
            .or_else(|| env_path("AI_PACE_CLAUDE_PROJECTS"))
            .unwrap_or_else(|| home.join(".claude/projects"));
        let codex_config = env_path("AI_PACE_RUST_CODEX_CONFIG")
            .or_else(|| env_path("AI_PACE_CODEX_CONFIG"))
            .unwrap_or_else(|| home.join(".codex/config.toml"));
        let opencode_bin = env_path("AI_PACE_RUST_OPENCODE_BIN")
            .or_else(|| which("opencode"))
            .unwrap_or_else(|| home.join(".opencode/bin/opencode"));
        let quota_bin =
            env_path("AI_PACE_RUST_QUOTA_BIN").unwrap_or_else(|| PathBuf::from("quota-axi"));

        Self {
            opencode_live: home.join(".config/opencode/opencode.json"),
            opencode_src: lc.join("dot_config/opencode/opencode.json"),
            claude_md: home.join(".claude/CLAUDE.md"),
            codex_config_src: lc.join("dot_codex/config.toml"),
            quota_file: env_path("AI_PACE_RUST_QUOTA_FILE"),
            quota_bin,
            opencode_bin,
            codex_config,
            claude_projects,
            opencode_db,
            state_dir,
            lc,
            src_root,
            home,
        }
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    match env::var_os(key) {
        Some(value) if !value.is_empty() => Some(PathBuf::from(value)),
        _ => None,
    }
}

/// `shutil.which`: first executable `name` on `PATH`.
fn which(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match std::fs::metadata(path) {
            Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}
