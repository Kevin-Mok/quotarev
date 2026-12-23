//! Live source reload for the `--watch` dashboard.
//!
//! Python `ai-pace` re-execs itself when its script file changes. The compiled
//! Rust binary cannot re-exec its source, so it compares the newest source
//! mtime against the installed binary, runs the repo build script when the
//! source is newer, and hands the freshly installed binary's argv back to the
//! watch loop, which re-execs between frames.
//!
//! The monitor is deliberately conservative: it only activates for the
//! installed `~/.local/bin/ai-pace-rust` when the repo source tree and build
//! script exist, and `AI_PACE_RUST_RELOAD=0` turns it off.

use std::env;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use crate::paths::Paths;
use crate::watch;

/// The files that feed the release build. `target/` is deliberately excluded;
/// its mtimes change on every build and would trigger an endless reload.
const EXTRA_SOURCES: [&str; 2] = ["ai-pace-rust/Cargo.toml", "ai-pace-rust/Cargo.lock"];

/// Newest mtime among `ai-pace-rust/src/**` and the Cargo manifests, if the
/// source tree exists.
pub fn newest_source_mtime(repo: &Path) -> Option<SystemTime> {
    let root = repo.join("ai-pace-rust/src");
    let mut newest = None;
    visit(&root, &mut newest);
    for rel in EXTRA_SOURCES {
        if let Ok(meta) = fs::metadata(repo.join(rel)) {
            if let Ok(time) = meta.modified() {
                newest = Some(newest.map_or(time, |current: SystemTime| current.max(time)));
            }
        }
    }
    newest
}

fn visit(dir: &Path, newest: &mut Option<SystemTime>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            visit(&path, newest);
            continue;
        }
        if path.extension().is_some_and(|ext| ext == "rs") {
            if let Ok(time) = meta.modified() {
                *newest = Some(newest.map_or(time, |current: SystemTime| current.max(time)));
            }
        }
    }
}

/// Resolved reload inputs. `from_paths` returns `None` when reload cannot run:
/// disabled by env, missing install, missing source tree, or missing build
/// script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReloadPlan {
    pub repo: PathBuf,
    pub install: PathBuf,
    pub log: PathBuf,
}

impl ReloadPlan {
    pub fn from_paths(paths: &Paths) -> Option<Self> {
        let flag = env::var("AI_PACE_RUST_RELOAD").unwrap_or_default();
        if matches!(flag.as_str(), "0" | "false" | "no") {
            return None;
        }
        let install = paths.home.join(".local/bin/ai-pace-rust");
        let script = build_script(&paths.lc);
        if !install.is_file() || !script.is_file() || !paths.lc.join("ai-pace-rust/src").is_dir() {
            return None;
        }
        Some(Self {
            repo: paths.lc.clone(),
            install,
            log: paths.state_dir.join("reload-build.log"),
        })
    }

    pub fn build_script(&self) -> PathBuf {
        build_script(&self.repo)
    }
}

fn build_script(repo: &Path) -> PathBuf {
    repo.join("scripts/executable_ai-pace-rust-build")
}

#[derive(Default)]
struct State {
    ready: Option<Vec<OsString>>,
}

/// Watch a repo and rebuild in the background. Cheap to poll: `poll` hands the
/// new argv to the watch loop exactly once, then stays `None`.
pub struct ReloadMonitor {
    state: Arc<Mutex<State>>,
}

impl ReloadMonitor {
    /// `trailing_args` are the original argv minus argv[0]; the new binary
    /// keeps them so `--watch 2 --plain` survives the reload.
    pub fn spawn(plan: ReloadPlan, poll: Duration, trailing_args: Vec<OsString>) -> Self {
        let state = Arc::new(Mutex::new(State::default()));
        let worker = Arc::clone(&state);
        thread::spawn(move || run(plan, poll, trailing_args, worker));
        Self { state }
    }

    pub fn poll(&self) -> Option<Vec<OsString>> {
        lock(&self.state).ready.clone()
    }
}

fn lock(state: &Arc<Mutex<State>>) -> std::sync::MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|err| err.into_inner())
}

fn run(plan: ReloadPlan, poll: Duration, trailing_args: Vec<OsString>, state: Arc<Mutex<State>>) {
    let mut failed_for: Option<SystemTime> = None;
    loop {
        if watch::INTERRUPTED.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let Some(source) = newest_source_mtime(&plan.repo) else {
            thread::sleep(poll);
            continue;
        };
        let installed = fs::metadata(&plan.install)
            .and_then(|meta| meta.modified())
            .ok();
        let should_build =
            installed.is_some_and(|binary| source > binary) && failed_for != Some(source);
        if should_build {
            // Silent by design: the old binary keeps painting while Cargo runs,
            // then the new one execs in without touching the screen.
            let built = build(&plan);
            let refreshed = fs::metadata(&plan.install)
                .and_then(|meta| meta.modified())
                .ok();
            if built.is_ok() && refreshed.is_some_and(|binary| binary > source) {
                // The source may have changed again while Cargo ran; only exec a
                // binary newer than the newest source.
                let mut argv = vec![plan.install.clone().into_os_string()];
                argv.extend(trailing_args.clone());
                lock(&state).ready = Some(argv);
                return;
            }
            // Failure stays off-screen; the build log is the only trace.
            let _ = built;
            failed_for = Some(source);
        }
        thread::sleep(poll);
    }
}

/// Run the repo build script with its output in the log file, never on screen.
fn build(plan: &ReloadPlan) -> Result<(), String> {
    let script = plan.build_script();
    if let Some(dir) = plan.log.parent() {
        fs::create_dir_all(dir).map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
    }
    let file =
        open_log(&plan.log).map_err(|err| format!("cannot open {}: {err}", plan.log.display()))?;
    let status = Command::new(&script)
        .arg("--plain")
        .current_dir(&plan.repo)
        .env("AI_PACE_RUST_LC", &plan.repo)
        .stdin(Stdio::null())
        .stdout(Stdio::from(
            file.try_clone().map_err(|err| err.to_string())?,
        ))
        .stderr(Stdio::from(file))
        .status()
        .map_err(|err| format!("cannot run {}: {err}", script.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} exited {}",
            script.display(),
            status.code().unwrap_or(-1)
        ))
    }
}

fn open_log(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}
