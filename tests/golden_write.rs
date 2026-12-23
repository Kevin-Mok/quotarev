//! Golden write-path parity for card `apply`.
//!
//! Replays `write_cases.jsonl`: W1 (`--apply --yes`), W4 (`--sync-if-due`
//! with a fresh state), W5 (`--sync-if-due` with a 600 s old state) and W6
//! (`--route-opencode` with no knob drift). W2, W3 and W8 dispatch to
//! `crate::history` and are covered by card `revert-history`.
//!
//! Every case runs in a fresh temp `HOME` with the `AI_PACE_RUST_*` seams
//! pointing inside it, so nothing reads or writes `~/.cache/ai-pace`.

mod common;

use ai_pace_rust::apply::{apply_all, route_opencode, sync_if_due};
use ai_pace_rust::paths::Paths;
use ai_pace_rust::types::{FreeFlash, State};
use chrono::{DateTime, Utc};
use common::{assert_json_eq, golden_lines, strip_volatile, temp_home};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The seam variables and process globals are process-wide, so every case in
/// this binary takes the lock before touching them.
static ENV_LOCK: Mutex<()> = Mutex::new(());

const HOME_TOKEN: &str = "<home>";

/// One recorded write case.
struct Case {
    id: String,
    setup: Map<String, Value>,
    expected_files: Map<String, Value>,
    stdout: String,
    stderr: String,
    exit: i64,
    now: DateTime<Utc>,
}

fn load_case(id: &str) -> Case {
    let line = golden_lines("write_cases.jsonl")
        .into_iter()
        .find(|value| value.get("id").and_then(Value::as_str) == Some(id))
        .unwrap_or_else(|| panic!("write_cases.jsonl has no case {id}"));
    let now = line
        .get("now")
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .unwrap_or_else(|| panic!("case {id} has no usable now"))
        .with_timezone(&Utc);
    Case {
        id: line["id"].as_str().unwrap().to_string(),
        setup: line["setup"].as_object().unwrap().clone(),
        expected_files: line["expected_files"].as_object().unwrap().clone(),
        stdout: line["stdout"].as_str().unwrap().to_string(),
        stderr: line["stderr"].as_str().unwrap().to_string(),
        exit: line["exit"].as_i64().unwrap(),
        now,
    }
}

/// Writes `setup` into `home`, substituting `<home>` and honouring `mode` and
/// `mtime_s_ago` exactly like `gen_write.py`'s `write_setup`.
fn write_setup(home: &Path, setup: &Map<String, Value>, now: DateTime<Utc>) {
    for (rel, spec) in setup {
        let (content, mode, age) = match spec {
            Value::String(text) => (text.clone(), 0o644, None),
            Value::Object(fields) => (
                fields["content"].as_str().unwrap().to_string(),
                fields.get("mode").and_then(Value::as_u64).unwrap_or(0o644) as u32,
                fields.get("mtime_s_ago").and_then(Value::as_f64),
            ),
            _ => panic!("setup entry {rel} is not a string or object"),
        };
        let path = home.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, content.replace(HOME_TOKEN, &home.to_string_lossy())).unwrap();
        set_mode(&path, mode);
        if let Some(age) = age {
            let stamp = now.timestamp() as f64 - age;
            set_mtime(&path, stamp);
        }
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) {}

fn set_mtime(path: &Path, seconds: f64) {
    let stamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(seconds);
    fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(stamp))
        .unwrap();
}

/// Reads the whole tree under `home` as `(relative path, text)`, sorted by
/// path, then folds the temp path back to `<home>`.
fn read_tree(home: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    walk(home, home, &mut files);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let folded = home.to_string_lossy().into_owned();
    files
        .into_iter()
        .map(|(rel, text)| (rel, text.replace(&folded, HOME_TOKEN)))
        .collect()
}

fn walk(root: &Path, dir: &Path, files: &mut Vec<(String, String)>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            walk(root, &path, files);
        } else {
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            files.push((rel, fs::read_to_string(&path).unwrap()));
        }
    }
}

/// Compares the run tree with `expected_files`: JSON per value, `.jsonl` line
/// by line after `strip_volatile`, everything else byte for byte.
fn assert_tree(home: &Path, case: &Case) {
    let actual = read_tree(home);
    let actual_names: Vec<&str> = actual.iter().map(|(rel, _)| rel.as_str()).collect();
    let expected_names: Vec<&str> = case.expected_files.keys().map(String::as_str).collect();
    assert_eq!(
        actual_names, expected_names,
        "{}: file sets differ",
        case.id
    );
    for (rel, text) in &actual {
        let expected = case.expected_files[rel].as_str().unwrap();
        if rel.ends_with(".jsonl") {
            let actual_lines: Vec<Value> = text
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| strip_volatile(serde_json::from_str(line).unwrap()))
                .collect();
            let expected_lines: Vec<Value> = expected
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| strip_volatile(serde_json::from_str(line).unwrap()))
                .collect();
            assert_eq!(
                actual_lines.len(),
                expected_lines.len(),
                "{}: {rel} line count",
                case.id
            );
            for (index, (actual_line, expected_line)) in
                actual_lines.iter().zip(expected_lines.iter()).enumerate()
            {
                assert_json_eq(actual_line, expected_line);
                let _ = index;
            }
        } else if rel.ends_with(".json") {
            let actual_value = strip_volatile(serde_json::from_str(text).unwrap());
            let expected_value = strip_volatile(serde_json::from_str(expected).unwrap());
            assert_json_eq(&actual_value, &expected_value);
        } else {
            assert_eq!(text, expected, "{}: {rel} differs", case.id);
        }
    }
}

fn fold(text: &[u8], home: &Path) -> String {
    String::from_utf8_lossy(text).replace(&home.to_string_lossy().into_owned(), HOME_TOKEN)
}

fn assert_output(case: &Case, home: &Path, stdout: &[u8], stderr: &[u8]) {
    assert_eq!(fold(stdout, home), case.stdout, "{}: stdout", case.id);
    assert_eq!(fold(stderr, home), case.stderr, "{}: stderr", case.id);
}

/// Points every `AI_PACE_RUST_*` seam and the process globals at `home`, with
/// the same env the recording used.
fn enter(home: &Path) {
    let text = home.to_string_lossy().into_owned();
    std::env::set_var("HOME", &text);
    std::env::set_var("AI_PACE_RUST_HOME", &text);
    std::env::set_var("AI_PACE_RUST_LC", format!("{text}/linux-config"));
    std::env::set_var("AI_PACE_RUST_STATE_DIR", format!("{text}/.cache/ai-pace"));
    std::env::set_var(
        "AI_PACE_RUST_OPENCODE_DB",
        format!("{text}/.local/share/opencode/opencode.db"),
    );
    std::env::set_var("AI_PACE_RUST_QUOTA_BIN", format!("{text}/bin/quota-axi"));
    std::env::set_var(
        "AI_PACE_RUST_OPENCODE_BIN",
        format!("{text}/.opencode/bin/opencode"),
    );
    std::env::set_var("PATH", format!("{text}/bin"));
    std::env::set_var("AI_PACE_FREE_FLASH", "off");
    std::env::set_var("LC_ALL", "C");
    std::env::set_var("LANG", "C");
    std::env::set_var("TZ", "UTC");
    std::env::remove_var("AI_PACE_RUST_QUOTA_FILE");
}

/// The quota payload the recorded `bin/quota-axi` prints.
fn quota_payload(case: &Case) -> Value {
    let script = case.setup["bin/quota-axi"]["content"]
        .as_str()
        .or_else(|| case.setup["bin/quota-axi"].as_str())
        .unwrap();
    let start = script.find("<<'JSON'\n").unwrap() + "<<'JSON'\n".len();
    let end = script[start..].find("\nJSON\n").unwrap() + start;
    serde_json::from_str(&script[start..end]).unwrap()
}

/// The full `State` every write case was recorded against: W5's written
/// `routing-state.json`, with the two stripped volatile fields restored.
fn fixture_state(now: DateTime<Utc>) -> State {
    let case = load_case("W5");
    let mut value: Value = serde_json::from_str(
        case.expected_files[".cache/ai-pace/routing-state.json"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    value["generated_at"] = json!(now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    value["generated_ts"] = json!(now.timestamp() as f64);
    serde_json::from_value(value).expect("W5 routing-state deserializes as State")
}

fn set_seams() -> Paths {
    Paths::from_env()
}

#[test]
fn w1_apply_writes_python_tree() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let case = load_case("W1");
    let home = temp_home("write-w1");
    write_setup(&home, &case.setup, case.now);
    enter(&home);
    let paths = set_seams();
    let state = fixture_state(case.now);

    let mut out: Vec<u8> = Vec::new();
    let exit = apply_all(&paths, &state, true, case.now, &mut out).unwrap();

    assert_eq!(exit, case.exit as i32, "W1: exit");
    assert_output(&case, &home, &out, &[]);
    assert_tree(&home, &case);
}

#[test]
fn w4_sync_if_due_fresh_state_routes_only() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let case = load_case("W4");
    let home = temp_home("write-w4");
    write_setup(&home, &case.setup, case.now);
    enter(&home);
    let paths = set_seams();
    let quota = quota_payload(&case);
    let built = RefCell::new(false);
    let build = |injected: &Value| {
        assert_eq!(injected, &quota, "W4: injected quota payload");
        built.replace(true);
        fixture_state(case.now)
    };

    let mut err: Vec<u8> = Vec::new();
    let exit = sync_if_due(&paths, case.now, &quota, false, &build, &mut err).unwrap();

    assert!(!built.into_inner(), "W4: a fresh state must skip refresh");
    assert_eq!(exit, case.exit as i32, "W4: exit");
    assert_output(&case, &home, &[], &err);
    assert_tree(&home, &case);
}

#[test]
fn w5_sync_if_due_stale_state_refreshes() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let case = load_case("W5");
    let home = temp_home("write-w5");
    write_setup(&home, &case.setup, case.now);
    enter(&home);
    let paths = set_seams();
    let quota = quota_payload(&case);
    let built = RefCell::new(false);
    let build = |injected: &Value| {
        assert_eq!(injected, &quota, "W5: injected quota payload");
        built.replace(true);
        fixture_state(case.now)
    };

    let mut err: Vec<u8> = Vec::new();
    let exit = sync_if_due(&paths, case.now, &quota, false, &build, &mut err).unwrap();

    assert!(built.into_inner(), "W5: a stale state must refresh");
    assert_eq!(exit, case.exit as i32, "W5: exit");
    assert_output(&case, &home, &[], &err);
    assert_tree(&home, &case);
}

#[test]
fn w6_route_opencode_no_drift_leaves_tree() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let case = load_case("W6");
    let home = temp_home("write-w6");
    write_setup(&home, &case.setup, case.now);
    enter(&home);
    let paths = set_seams();

    let mut err: Vec<u8> = Vec::new();
    let result = route_opencode(&paths, case.now, None, true, &mut err).unwrap();

    assert_eq!(result["changed"], json!(false), "W6: no knob drift");
    assert_output(&case, &home, &[], &err);
    assert_tree(&home, &case);
}

#[test]
fn route_knobs_ignore_free_flash() {
    let state = fixture_state(DateTime::<Utc>::from_timestamp(1797361200, 0).unwrap());
    let free = FreeFlash {
        enabled: false,
        source: "override".to_string(),
        reason: Some("off".to_string()),
        limits: None,
        quota: None,
        catalog_source: None,
    };
    let knobs = ai_pace_rust::apply::route_knobs(&free);
    assert_eq!(knobs["model"], json!("opendesign/deepseek-v4.1-flash-eco"));
    assert_eq!(
        knobs["small_model"],
        json!("opendesign/deepseek-v4.1-flash-eco")
    );
    let desired = ai_pace_rust::apply::desired_opencode_knobs(&state);
    assert_eq!(desired["reasoningEffort"], json!("low"));
    assert_eq!(desired["flashReasoningEffort"], json!("low"));
}
