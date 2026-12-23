//! RED-first test for card `quota-snapshot`: the quota snapshot file is read
//! without a network call, a stale reading is marked stale, a failing fetch
//! leaves the old file alone, and the refresher thread sends and stops.
//!
//! Every case writes only into a temp tree and points `Paths` at a fake
//! `quota-axi` script, never at the live `~/.cache/ai-pace`.

use ai_pace_rust::paths::Paths;
use ai_pace_rust::snapshot::{self, Snapshot};
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

static ENV_LOCK: Mutex<()> = Mutex::new(());
static COUNTER: AtomicU64 = AtomicU64::new(0);

const SEAMS: &[&str] = &[
    "AI_PACE_RUST_HOME",
    "AI_PACE_RUST_LC",
    "AI_PACE_RUST_STATE_DIR",
    "AI_PACE_RUST_OPENCODE_DB",
    "AI_PACE_RUST_CLAUDE_PROJECTS",
    "AI_PACE_RUST_CODEX_CONFIG",
    "AI_PACE_RUST_QUOTA_FILE",
    "AI_PACE_RUST_QUOTA_BIN",
    "AI_PACE_RUST_OPENCODE_BIN",
];

/// One temp tree with the base `AI_PACE_RUST_*` seams set.
struct Env {
    dir: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl Env {
    fn new(tag: &str) -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let dir = env::temp_dir().join(format!(
            "ai-pace-rust-snapshot-{tag}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(dir.join("state")).unwrap();
        clear_seams();
        env::set_var("AI_PACE_RUST_HOME", &dir);
        env::set_var("AI_PACE_RUST_STATE_DIR", dir.join("state"));
        env::set_var("AI_PACE_RUST_OPENCODE_DB", dir.join("opencode.db"));
        Self { dir, _guard: guard }
    }

    fn paths(&self) -> Paths {
        Paths::from_env()
    }

    fn state(&self) -> PathBuf {
        self.dir.join("state")
    }

    fn counter(&self) -> PathBuf {
        self.dir.join("calls.log")
    }

    /// A fake `quota-axi` that logs its argv and prints `payload`, or exits 1
    /// when `fail` is set.
    fn quota_bin(&self, payload: &Value, fail: bool) -> PathBuf {
        let payload_path = self.dir.join("payload.json");
        fs::write(&payload_path, payload.to_string()).unwrap();
        let script = self.dir.join("quota-axi");
        let body = if fail {
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 1\n",
                self.counter().display()
            )
        } else {
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncat '{}'\n",
                self.counter().display(),
                payload_path.display()
            )
        };
        fs::write(&script, body).unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).unwrap();
        env::set_var("AI_PACE_RUST_QUOTA_BIN", &script);
        script
    }

    fn quota_file(&self, payload: &Value) -> PathBuf {
        let path = self.dir.join("quota.json");
        fs::write(&path, payload.to_string()).unwrap();
        env::set_var("AI_PACE_RUST_QUOTA_FILE", &path);
        path
    }

    fn snapshot_file(&self) -> PathBuf {
        self.state().join(snapshot::SNAPSHOT_FILE)
    }

    fn write_snapshot(&self, fetched_at: f64, payload: &Value) {
        fs::create_dir_all(self.state()).unwrap();
        let doc = json!({"fetched_at": fetched_at, "payload": payload});
        fs::write(self.snapshot_file(), doc.to_string()).unwrap();
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        clear_seams();
    }
}

fn clear_seams() {
    for key in SEAMS {
        env::remove_var(key);
    }
}

fn calls(env: &Env) -> Vec<String> {
    match fs::read_to_string(env.counter()) {
        Ok(text) => text.lines().map(str::to_string).collect(),
        Err(_) => Vec::new(),
    }
}

fn payload() -> Value {
    json!({"generated_at": 1766400000, "providers": []})
}

fn other() -> Value {
    json!({"generated_at": 1766400100, "providers": [{"id": "kimi"}]})
}

#[test]
fn missing_snapshot_then_fetch_writes_the_file_once() {
    let env = Env::new("missing-then-fetch");
    let payload = payload();
    env.quota_bin(&payload, false);
    let paths = env.paths();
    let now = 1_000_000.0;

    assert_eq!(snapshot::load_snapshot(&paths, now), Snapshot::Missing);
    assert!(calls(&env).is_empty(), "a read must not run quota-axi");

    let fetched = snapshot::fetch_snapshot(&paths).expect("fake quota-axi succeeds");
    assert_eq!(fetched, payload);
    assert_eq!(calls(&env), vec!["--json --max-age 30s".to_string()]);

    let fresh = snapshot::load_snapshot(&paths, now);
    assert_eq!(fresh, Snapshot::Fresh(payload));
    assert!(env.snapshot_file().exists());
}

#[test]
fn fresh_snapshot_is_served_without_running_the_fetcher() {
    let env = Env::new("fresh");
    let payload = payload();
    env.quota_bin(&payload, false);
    env.write_snapshot(1_000_000.0 - 10.0, &payload);
    let paths = env.paths();

    assert_eq!(
        snapshot::load_snapshot(&paths, 1_000_000.0),
        Snapshot::Fresh(payload)
    );
    assert!(calls(&env).is_empty(), "a fresh reading must not fetch");
}

#[test]
fn snapshot_older_than_sixty_seconds_is_stale_with_its_age() {
    let env = Env::new("stale");
    let payload = payload();
    env.write_snapshot(1_000_000.0 - 61.0, &payload);
    let paths = env.paths();

    match snapshot::load_snapshot(&paths, 1_000_000.0) {
        Snapshot::Stale(value, age) => {
            assert_eq!(value, payload);
            assert!((age - 61.0).abs() < 1e-6, "age was {age}");
        }
        other => panic!("expected Stale, got {other:?}"),
    }
}

#[test]
fn exactly_sixty_seconds_is_stale() {
    let env = Env::new("boundary");
    let payload = payload();
    env.write_snapshot(1_000_000.0 - 60.0, &payload);
    let paths = env.paths();

    match snapshot::load_snapshot(&paths, 1_000_000.0) {
        Snapshot::Stale(_, age) => assert!((age - 60.0).abs() < 1e-6, "age was {age}"),
        other => panic!("expected Stale at 60 s, got {other:?}"),
    }
}

#[test]
fn failing_fetch_returns_err_and_leaves_the_old_file() {
    let env = Env::new("failing");
    let old = payload();
    env.write_snapshot(1_000_000.0 - 120.0, &old);
    let before = fs::read_to_string(env.snapshot_file()).unwrap();
    env.quota_bin(&payload(), true);
    let paths = env.paths();

    let err = snapshot::fetch_snapshot(&paths).expect_err("exit 1 must fail");
    assert!(
        err.contains("quota-axi") || err.contains("exited"),
        "unhelpful error: {err}"
    );
    assert_eq!(calls(&env).len(), 1);
    assert_eq!(
        fs::read_to_string(env.snapshot_file()).unwrap(),
        before,
        "a failed fetch must not replace the snapshot"
    );
}

#[test]
fn non_object_response_is_an_error_and_keeps_the_old_file() {
    let env = Env::new("non-object");
    let old = payload();
    env.write_snapshot(1_000_000.0 - 120.0, &old);
    let before = fs::read_to_string(env.snapshot_file()).unwrap();
    env.quota_bin(&json!([1, 2, 3]), false);
    let paths = env.paths();

    let err = snapshot::fetch_snapshot(&paths).expect_err("an array is not a quota payload");
    assert!(err.contains("object"), "unhelpful error: {err}");
    assert_eq!(fs::read_to_string(env.snapshot_file()).unwrap(), before);
}

#[test]
fn quota_file_replaces_the_subprocess_and_has_no_age_limit() {
    let env = Env::new("quota-file");
    let live = other();
    let script = env.quota_bin(&payload(), false);
    env.write_snapshot(1_000_000.0 - 999.0, &payload());
    let quota_file = env.quota_file(&live);
    // Paths::from_env must pick the file seam up.
    let paths = env.paths();

    assert_eq!(paths.quota_file.as_deref(), Some(quota_file.as_path()));
    assert_eq!(
        snapshot::load_snapshot(&paths, 1_000_000.0),
        Snapshot::Fresh(live)
    );
    assert!(calls(&env).is_empty(), "quota_file must skip the script");
    assert_eq!(paths.quota_bin, script);
}

#[test]
fn corrupt_snapshot_file_is_missing() {
    let env = Env::new("corrupt");
    fs::create_dir_all(env.state()).unwrap();
    fs::write(env.snapshot_file(), "not json").unwrap();
    let paths = env.paths();

    assert_eq!(
        snapshot::load_snapshot(&paths, 1_000_000.0),
        Snapshot::Missing
    );
}

#[test]
fn refresher_sends_payloads_and_stops_when_the_receiver_is_dropped() {
    let env = Env::new("refresher");
    let payload = payload();
    env.quota_bin(&payload, false);
    let paths = env.paths();
    let (tx, rx) = mpsc::channel();

    let started = Instant::now();
    let handle = snapshot::spawn_refresher(paths, Duration::from_millis(20), tx);
    let received = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("a payload arrives");
    assert_eq!(received, payload);
    drop(rx);
    handle.join().expect("refresher exits cleanly");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "refresher ignored the dropped receiver"
    );
}
