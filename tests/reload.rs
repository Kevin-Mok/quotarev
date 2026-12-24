//! RED-first tests for live source reload: a newer source file triggers the
//! repo build script, and the monitor hands back the installed binary argv.

use ai_pace_rust::reload::{newest_source_mtime, ReloadMonitor, ReloadPlan};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// This sandbox's `/tmp` sometimes reports identical mtimes for files written
/// moments apart, so set the mtime explicitly through `utimensat`.
fn set_mtime(path: &Path, at: SystemTime) {
    let secs = at.duration_since(UNIX_EPOCH).unwrap();
    let stamp = libc::timespec {
        tv_sec: secs.as_secs() as libc::time_t,
        tv_nsec: secs.subsec_nanos() as libc::c_long,
    };
    let c = std::ffi::CString::new(path.as_os_str().to_string_lossy().as_bytes()).unwrap();
    let times = [stamp, stamp];
    let rc = unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), times.as_ptr(), 0) };
    assert_eq!(rc, 0, "utimensat failed for {}", path.display());
}

fn temp_root(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("ai-pace-rust-reload-{tag}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn nudge_after(path: &Path, after: SystemTime) {
    write(path, "// edited\n");
    set_mtime(path, after + Duration::from_secs(2));
}

fn fake_repo(tag: &str) -> (PathBuf, PathBuf) {
    let root = temp_root(tag);
    let repo = root.join("checkout");
    write(&repo.join("src/lib.rs"), "pub fn one() {}\n");
    write(
        &repo.join("Cargo.toml"),
        "[package]\nname = \"fake\"\n",
    );
    // Keep a decoy newer file in target/: it must never trigger a reload.
    write(&repo.join("target/release/stamp"), "x\n");
    let install = root.join(".local/bin/ai-pace-rust");
    write(&install, "#!/bin/sh\nexit 0\n");
    let script = repo.join("scripts/ai-pace-rust-build");
    write(
        &script,
        &format!(
            "#!/bin/sh\ncp '{}' '{}.new' && mv '{}.new' '{}' && touch -d '2030-01-01' '{}'\n",
            repo.join("src/lib.rs").display(),
            install.display(),
            install.display(),
            install.display(),
            install.display()
        ),
    );
    let mut perms = fs::metadata(&script).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    (repo, install)
}

#[test]
fn newest_source_mtime_ignores_the_build_directory() {
    let (repo, _) = fake_repo("scan");
    let newest = newest_source_mtime(&repo).expect("sources exist");
    let target = repo.join("target/release/stamp");
    let target_mtime = UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    set_mtime(&target, target_mtime);
    assert!(newest < target_mtime, "target/ must not be scanned");
    // The Cargo manifest counts as a source input.
    let manifest = repo.join("Cargo.toml");
    let manifest_mtime = fs::metadata(&manifest).unwrap().modified().unwrap();
    let src_mtime = fs::metadata(repo.join("src/lib.rs"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(newest, manifest_mtime.max(src_mtime));
}

#[test]
fn monitor_builds_then_hands_back_the_installed_binary_with_the_same_argv() {
    let (repo, install) = fake_repo("monitor");
    let log = temp_root("log").join("reload-build.log");
    let plan = ReloadPlan {
        repo: repo.clone(),
        install: install.clone(),
        log: log.clone(),
    };
    let argv = vec![OsString::from("--watch"), OsString::from("1")];
    let monitor = ReloadMonitor::spawn(plan, Duration::from_millis(20), argv.clone());

    let baseline = fs::metadata(&install).unwrap().modified().unwrap();
    nudge_after(&repo.join("src/lib.rs"), baseline);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut polled = None;
    while Instant::now() < deadline {
        polled = monitor.poll();
        if polled.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let argv_out = polled.expect("source change never produced a reload");
    assert_eq!(argv_out[0], install.as_os_str());
    assert_eq!(&argv_out[1..], argv.as_slice());
    assert!(
        fs::metadata(&install).unwrap().modified().unwrap() >= baseline,
        "install was not refreshed"
    );
    assert!(log.exists(), "build output should land in the log");

    let _ = fs::remove_dir_all(repo.parent().unwrap());
}

#[test]
fn reload_env_flag_turns_the_monitor_off() {
    use ai_pace_rust::paths::Paths;

    let (repo, _install) = fake_repo("env");
    let home = repo.parent().unwrap();
    let paths = Paths {
        home: home.to_path_buf(),
        lc: home.join("linux-config"),
        src_root: repo.clone(),
        state_dir: home.join("cache"),
        opencode_db: home.join("opencode.db"),
        claude_projects: home.join("claude"),
        opencode_live: home.join("opencode.json"),
        opencode_src: home.join("opencode-src.json"),
        claude_md: home.join("CLAUDE.md"),
        codex_config: home.join("config.toml"),
        codex_config_src: home.join("config-src.toml"),
        opencode_bin: home.join("opencode"),
        quota_bin: home.join("quota-axi"),
        quota_file: None,
    };
    // `fake_repo` already installs under `home/.local/bin`, matching
    // `from_paths`.
    // The bench script runs this suite with reload already disabled.
    std::env::remove_var("AI_PACE_RUST_RELOAD");
    assert!(ReloadPlan::from_paths(&paths).is_some());
    std::env::set_var("AI_PACE_RUST_RELOAD", "0");
    assert!(ReloadPlan::from_paths(&paths).is_none());
    std::env::remove_var("AI_PACE_RUST_RELOAD");
}
