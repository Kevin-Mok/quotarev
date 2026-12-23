//! Golden parity: the `ai-pace-rust` binary reproduces every recorded Python CLI
//! run.
//!
//! `cli_cases.jsonl` records the argv, env, stdout, stderr and exit code of
//! `dot_local/bin/executable_ai-pace` for each case. The test recreates the
//! generator's fixture tree in a fresh temp root, seeds the per-case `HOME`
//! (quota payload, fake `quota-axi`, Codex config and free Flash cache), then
//! runs the Rust binary with the recorded env from the fixture tree, where the
//! relative `fixtures/...` paths resolve.

mod common;

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

/// Codex config the generator writes into every CLI root.
const CODEX_CONFIG_TEXT: &str = "model = \"gpt-5.5-codex\"\n";

/// The fake `quota-axi` the generator puts on `PATH`.
const FAKE_QUOTA_AXI: &str = "#!/bin/sh\ncat \"$HOME/quota.json\"\n";

#[test]
fn cli_matches_every_golden_case() {
    let cases = common::golden_lines("cli_cases.jsonl");
    assert!(!cases.is_empty(), "cli_cases.jsonl has no cases");

    let tmp = common::temp_home("cli");
    copy_tree(
        &common::golden_dir().join("fixtures"),
        &tmp.join("fixtures"),
    );

    let quota = throttled_quota();
    let free_flash_status = cache_status();

    let mut failures: Vec<String> = Vec::new();
    for case in &cases {
        let id = case
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("CLI case without an `id`"));
        let argv = case["argv"]
            .as_array()
            .unwrap_or_else(|| panic!("case {id}: missing `argv`"))
            .iter()
            .map(|value| value.as_str().expect("argv entries are strings").to_owned())
            .collect::<Vec<_>>();
        let at = argv
            .first()
            .is_some_and(|flag| flag.as_str() == "--at")
            .then(|| argv.get(1).cloned())
            .flatten()
            .unwrap_or_else(|| panic!("case {id}: argv does not start with `--at <date>`"));

        let home = tmp.join("cli").join(id);
        seed_root(&home, &quota, &free_flash_status, &at);

        let mut command = Command::new(env!("CARGO_BIN_EXE_ai-pace-rust"));
        command.args(&argv).current_dir(&tmp).env_clear();
        for (key, value) in case["env"]
            .as_object()
            .unwrap_or_else(|| panic!("case {id}: missing `env`"))
        {
            let text = value.as_str().expect("env values are strings");
            command.env(key, text.replace("<root>", &home.to_string_lossy()));
        }
        // The Rust seams the Python environment does not carry: the shared
        // Python cache location is `<root>/.cache/ai-pace`, and the fixture
        // quota payload stands in for a live `quota-axi` run.
        command.env("AI_PACE_RUST_STATE_DIR", home.join(".cache/ai-pace"));
        command.env("AI_PACE_RUST_QUOTA_FILE", home.join("quota.json"));

        let output = command
            .output()
            .unwrap_or_else(|err| panic!("case {id}: cannot run the binary: {err}"));
        let actual = Outcome {
            exit: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8(output.stdout).expect("stdout is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        };
        let expected = Outcome {
            exit: case["exit"].as_i64().unwrap_or_default() as i32,
            stdout: case["stdout"]
                .as_str()
                .unwrap_or_else(|| panic!("case {id}: missing `stdout`"))
                .to_owned(),
            stderr: expected_stderr(case, id),
        };
        if let Some(detail) = actual.difference(&expected) {
            failures.push(format!("case {id}: {detail}"));
        }
    }
    fs::remove_dir_all(&tmp).ok();
    assert!(
        failures.is_empty(),
        "{} CLI case(s) differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// One recorded run: exit code plus the two output streams.
struct Outcome {
    exit: i32,
    stdout: String,
    stderr: String,
}

impl Outcome {
    /// The first difference, as `id`-free text, or `None` when identical.
    fn difference(&self, expected: &Self) -> Option<String> {
        if self.exit != expected.exit {
            return Some(format!("exit {} != {}", self.exit, expected.exit));
        }
        if let Some(detail) = stream_difference("stdout", &self.stdout, &expected.stdout) {
            return Some(detail);
        }
        stream_difference("stderr", &self.stderr, &expected.stderr)
    }
}

/// Compares two streams line by line and reports the first differing line.
fn stream_difference(name: &str, actual: &str, expected: &str) -> Option<String> {
    if actual == expected {
        return None;
    }
    let actual_lines: Vec<&str> = actual.split('\n').collect();
    let expected_lines: Vec<&str> = expected.split('\n').collect();
    let first = actual_lines
        .iter()
        .zip(expected_lines.iter())
        .position(|(left, right)| left != right)
        .unwrap_or_else(|| actual_lines.len().min(expected_lines.len()));
    Some(format!(
        "{name} line {}:\n  actual:   {:?}\n  expected: {:?}\n  actual bytes {} != expected {}",
        first + 1,
        actual_lines.get(first).copied().unwrap_or("<missing>"),
        expected_lines.get(first).copied().unwrap_or("<missing>"),
        actual.len(),
        expected.len()
    ))
}

/// The recorded stderr with the program-name rename applied.
///
/// Python's argparse prints a wrapped `usage: executable_ai-pace …` block and
/// prefixes its errors with `executable_ai-pace`. The Rust binary deliberately
/// reports the ported program name through `args::USAGE`/`ArgError::report`
/// (which `tests/args.rs` pins as `ai-pace-rust`), so both cases that reach
/// argparse's own errors get the recorded usage block replaced by the Rust
/// one. Every other case records exactly the bytes the binary should print.
fn expected_stderr(case: &Value, id: &str) -> String {
    let stderr = case["stderr"]
        .as_str()
        .unwrap_or_else(|| panic!("case {id}: missing `stderr`"));
    let Some(error) = stderr.split_once("\nexecutable_ai-pace: error: ") else {
        return stderr.to_owned();
    };
    if !stderr.starts_with("usage: executable_ai-pace") {
        return stderr.to_owned();
    }
    format!(
        "{}\nai-pace-rust: error: {}",
        ai_pace_rust::args::USAGE,
        error.1
    )
}

/// The `throttled` quota payload all CLI cases ran with, recorded by the
/// `rolling-throttled` state case at the same clock.
fn throttled_quota() -> Value {
    let cases = common::golden_lines("state_cases.jsonl");
    let record = cases
        .iter()
        .find(|case| case["id"] == "rolling-throttled")
        .unwrap_or_else(|| panic!("state_cases.jsonl has no rolling-throttled case"));
    record["quota"].clone()
}

/// The free Flash cache `status` the generator writes: the parsed catalog
/// result without the guard's `source` and `quota` additions.
fn cache_status() -> Value {
    let cases = common::golden_lines("cli_cases.jsonl");
    let record = cases
        .iter()
        .find(|case| case["id"] == "json")
        .unwrap_or_else(|| panic!("cli_cases.jsonl has no json case"));
    let stdout = record["stdout"].as_str().expect("json case stdout is text");
    let state: Value = serde_json::from_str(stdout).expect("json case stdout is JSON");
    let free_flash = &state["free_flash"];
    json!({
        "enabled": free_flash["enabled"],
        "reason": free_flash["reason"],
        "limits": free_flash["limits"],
    })
}

/// Recreates `_seed_cli_root`: the fake quota binary, the quota payload, the
/// Codex config and the free Flash cache for one case root.
fn seed_root(home: &Path, quota: &Value, status: &Value, at: &str) {
    fs::create_dir_all(home.join("bin")).expect("create bin");
    fs::write(home.join("quota.json"), quota.to_string()).expect("write quota.json");
    let fake = home.join("bin/quota-axi");
    fs::write(&fake, FAKE_QUOTA_AXI).expect("write quota-axi");
    set_executable(&fake);

    fs::create_dir_all(home.join("codex")).expect("create codex");
    fs::write(home.join("codex/config.toml"), CODEX_CONFIG_TEXT).expect("write codex config");

    let at_ts = clock_seconds(at);
    let cache = home.join(".cache/ai-pace/free-flash.json");
    fs::create_dir_all(cache.parent().expect("cache has a parent")).expect("create cache dir");
    let document = json!({"checked_at": at_ts - 60.0, "status": status});
    fs::write(
        &cache,
        serde_json::to_string(&document).expect("serialize cache"),
    )
    .expect("write free Flash cache");
}

/// The generator's clock: the parsed wall clock relabelled as Toronto, which
/// is the same instant for these fixtures.
#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut mode = fs::metadata(path).expect("stat quota-axi").permissions();
    mode.set_mode(0o755);
    fs::set_permissions(path, mode).expect("chmod quota-axi");
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) {}

/// `datetime.fromisoformat(at).replace(tzinfo=TORONTO).timestamp()`.
fn clock_seconds(at: &str) -> f64 {
    use ai_pace_rust::pace::TORONTO;
    use chrono::DateTime;
    let parsed = DateTime::parse_from_rfc3339(at)
        .unwrap_or_else(|err| panic!("case clock {at:?} is not RFC 3339: {err}"));
    let local = parsed
        .naive_local()
        .and_local_timezone(TORONTO)
        .earliest()
        .unwrap_or_else(|| panic!("case clock {at:?} is not a Toronto wall clock"));
    local.timestamp() as f64
}

/// Recursive copy, for the shared `fixtures/` tree.
fn copy_tree(source: &Path, target: &Path) {
    fs::create_dir_all(target)
        .unwrap_or_else(|err| panic!("copy_tree: create {}: {err}", target.display()));
    for entry in fs::read_dir(source)
        .unwrap_or_else(|err| panic!("copy_tree: read {}: {err}", source.display()))
    {
        let entry = entry.expect("copy_tree: dir entry");
        let path = entry.path();
        let child = target.join(entry.file_name());
        if path.is_dir() {
            copy_tree(&path, &child);
        } else {
            fs::copy(&path, &child).unwrap_or_else(|err| {
                panic!(
                    "copy_tree: copy {} to {}: {err}",
                    path.display(),
                    child.display()
                )
            });
        }
    }
}
