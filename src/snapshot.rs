//! Quota snapshot cache. The watch frame reads a file, never the network; a
//! refresher thread rewrites it atomically. owned by card quota-snapshot
//!
//! `quota-snapshot.json` holds `{"fetched_at": <unix seconds>, "payload":
//! <quota-axi output>}` under `paths.state_dir`. `paths.quota_file`, when set,
//! replaces both the subprocess and the cache: it is read as the payload with
//! no age limit so golden and parity runs never touch the network.

use crate::paths::Paths;
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Name of the snapshot file inside `paths.state_dir`.
pub const SNAPSHOT_FILE: &str = "quota-snapshot.json";

/// A reading younger than this is served as fresh; older is served as stale.
pub const FRESH_AGE_S: f64 = 60.0;

/// Upper bound for one `quota-axi --json --max-age 30s` run.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(60);

/// One quota reading, as served to a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Snapshot {
    Fresh(Value),
    /// The payload and its age in seconds.
    Stale(Value, f64),
    Missing,
}

/// `<state_dir>/quota-snapshot.json`.
pub fn snapshot_path(paths: &Paths) -> PathBuf {
    paths.state_dir.join(SNAPSHOT_FILE)
}

/// Seconds since the unix epoch, the clock the snapshot file records.
pub fn now_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs_f64())
        .unwrap_or(0.0)
}

/// Serve the cached reading for `now` (unix seconds). A file that is absent,
/// unparsable, or shaped unlike the contract is `Missing`; nothing is fetched.
pub fn load_snapshot(paths: &Paths, now: f64) -> Snapshot {
    if let Some(file) = &paths.quota_file {
        return read_payload_file(file).map_or(Snapshot::Missing, Snapshot::Fresh);
    }
    let raw = match fs::read_to_string(snapshot_path(paths)) {
        Ok(raw) => raw,
        Err(_) => return Snapshot::Missing,
    };
    let doc: Value = match serde_json::from_str(&raw) {
        Ok(doc) => doc,
        Err(_) => return Snapshot::Missing,
    };
    let fetched_at = match doc.get("fetched_at").and_then(Value::as_f64) {
        Some(at) => at,
        None => return Snapshot::Missing,
    };
    let payload = match doc.get("payload") {
        Some(payload) if payload.is_object() => payload.clone(),
        _ => return Snapshot::Missing,
    };
    // A record from the future is fresh, not negatively old.
    let age = (now - fetched_at).max(0.0);
    if age < FRESH_AGE_S {
        Snapshot::Fresh(payload)
    } else {
        Snapshot::Stale(payload, age)
    }
}

/// Run `paths.quota_bin --json --max-age 30s` with a timeout, require a JSON
/// object, and replace the snapshot file atomically. The file is left alone on
/// every error path.
pub fn fetch_snapshot(paths: &Paths) -> Result<Value, String> {
    let raw = run_quota_bin(paths)?;
    let payload: Value = serde_json::from_str(&raw)
        .map_err(|err| format!("{} returned invalid JSON: {err}", paths.quota_bin.display()))?;
    if !payload.is_object() {
        return Err(format!(
            "{} returned JSON that is not an object",
            paths.quota_bin.display()
        ));
    }
    write_snapshot(paths, &payload)?;
    Ok(payload)
}

/// Refresh `quota-snapshot.json` every `every`, sending each payload to the
/// consumer. The thread exits when the receiver is dropped.
pub fn spawn_refresher(
    paths: Paths,
    every: Duration,
    sender: Sender<Value>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || loop {
        match fetch_snapshot(&paths) {
            Ok(payload) => {
                if sender.send(payload).is_err() {
                    return;
                }
            }
            Err(_) => {
                // A failed refresh keeps the previous snapshot; retry on the
                // next tick. The receiver is probed again after a success.
            }
        }
        thread::sleep(every);
    })
}

fn read_payload_file(path: &std::path::Path) -> Option<Value> {
    let raw = fs::read_to_string(path).ok()?;
    let payload: Value = serde_json::from_str(&raw).ok()?;
    payload.is_object().then_some(payload)
}

fn write_snapshot(paths: &Paths, payload: &Value) -> Result<(), String> {
    let doc = serde_json::json!({"fetched_at": now_seconds(), "payload": payload});
    let body =
        serde_json::to_string(&doc).map_err(|err| format!("serialize {SNAPSHOT_FILE}: {err}"))?;
    fs::create_dir_all(&paths.state_dir)
        .map_err(|err| format!("create {}: {err}", paths.state_dir.display()))?;
    let tmp = paths.state_dir.join(format!("{SNAPSHOT_FILE}.tmp"));
    fs::write(&tmp, body).map_err(|err| format!("write {}: {err}", tmp.display()))?;
    let target = snapshot_path(paths);
    fs::rename(&tmp, &target).map_err(|err| format!("rename {SNAPSHOT_FILE}: {err}"))
}

/// Spawn, poll for the deadline, and kill the child if it overruns. stdout and
/// stderr are drained on separate threads so a large payload cannot deadlock.
fn run_quota_bin(paths: &Paths) -> Result<String, String> {
    let bin = &paths.quota_bin;
    let mut child = Command::new(bin)
        .args(["--json", "--max-age", "30s"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("{}: {err}", bin.display()))?;

    let mut stdout = child.stdout.take().expect("piped stdout");
    let stdout_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let mut stderr = child.stderr.take().expect("piped stderr");
    let stderr_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + FETCH_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "{} timed out after {}s",
                        bin.display(),
                        FETCH_TIMEOUT.as_secs()
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{}: {err}", bin.display()));
            }
        }
    };

    let out = stdout_reader.join().unwrap_or_default();
    let err = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&err);
        let detail = stderr.trim();
        let code = status
            .code()
            .map_or_else(|| "a signal".to_string(), |code| code.to_string());
        return Err(if detail.is_empty() {
            format!("{} exited with {code}", bin.display())
        } else {
            format!("{} exited with {code}: {detail}", bin.display())
        });
    }
    String::from_utf8(out).map_err(|err| format!("{} printed invalid UTF-8: {err}", bin.display()))
}
