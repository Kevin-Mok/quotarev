//! Golden parity for card `usage-opencode`: the three OpenCode DB loaders
//! (`load_opencode_workload`, `load_go_flash_spend`, `load_opendesign_spend`)
//! reproduce the Python outputs recorded in `tests/golden/usage_cases.jsonl`.
//!
//! `detect_free_quota` cases belong to card `quota` and `load_claude_usage`
//! cases to card `usage-claude`; both are skipped here on purpose.
//!
//! The fixtures are read-only copies under `tests/golden/fixtures/`; no test
//! reads the live `~/.local/share/opencode/opencode.db`.

mod common;

use ai_pace_rust::usage;
use common::{assert_json_eq, golden_dir, golden_lines};
use serde_json::Value;
use std::path::PathBuf;

/// Loaders owned by this card.
const OWNED_LOADERS: &[&str] = &[
    "load_go_flash_spend",
    "load_opendesign_spend",
    "load_opencode_workload",
];

fn fixture_path(case: &Value) -> (PathBuf, String) {
    let label = case["db"].as_str().expect("case db is a string");
    (golden_dir().join(label), label.to_string())
}

fn run_loader(loader: &str, case: &Value) -> Value {
    let now = case["now"].as_f64().expect("case now is a number");
    let (path, label) = fixture_path(case);
    match loader {
        "load_go_flash_spend" => serde_json::to_value(usage::go_flash_spend(now, &path, &label))
            .expect("go_flash spend serializes"),
        "load_opendesign_spend" => {
            serde_json::to_value(usage::opendesign_spend(now, &path, &label))
                .expect("opendesign spend serializes")
        }
        "load_opencode_workload" => {
            serde_json::to_value(usage::workload(now, &path, &label)).expect("workload serializes")
        }
        other => panic!("golden_usage: no Rust loader named {other}"),
    }
}

#[test]
fn golden_usage_cases_match_python() {
    let cases = golden_lines("usage_cases.jsonl");
    let mut checked = 0;
    for case in &cases {
        let loader = case["loader"].as_str().expect("case loader is a string");
        if !OWNED_LOADERS.contains(&loader) {
            continue;
        }
        checked += 1;
        let id = case["id"].as_str().expect("case id is a string");
        let mut actual = run_loader(loader, case);
        let mut expected = case["expected"].clone();

        // `db_path` echoes the path string the loader was handed. The golden
        // generator ran from a temp dir and recorded a relative label, so
        // compare the label against the fixture name instead of the absolute
        // path this test resolves.
        if let (Some(actual_obj), Some(expected_obj)) =
            (actual.as_object_mut(), expected.as_object_mut())
        {
            if expected_obj.contains_key("db_path") {
                let label = case["db"].as_str().expect("case db is a string");
                assert_eq!(
                    actual_obj.get("db_path").and_then(Value::as_str),
                    Some(label),
                    "golden_usage: {id}: db_path does not echo the fixture label"
                );
                actual_obj.remove("db_path");
                expected_obj.remove("db_path");
            }
        }

        assert_json_eq(&actual, &expected);
    }
    assert_eq!(checked, 21, "golden_usage: expected 21 owned loader cases");
}

#[test]
fn missing_database_is_reported_not_panicked() {
    let cases = golden_lines("usage_cases.jsonl");
    let case = cases
        .iter()
        .find(|case| case["id"] == "missing-db-load_opencode_workload")
        .expect("missing-db workload case");
    let (path, label) = fixture_path(case);
    assert!(!path.exists(), "fixture {} must not exist", path.display());
    let value = serde_json::to_value(usage::workload(
        case["now"].as_f64().expect("now"),
        &path,
        &label,
    ))
    .expect("workload serializes");
    assert_eq!(value["available"], Value::Bool(false));
    assert_eq!(
        value["error"],
        Value::String("opencode.db not found".into())
    );
    assert_eq!(value["windows"], serde_json::json!({}));
    assert_eq!(value["model_spend_24h"], serde_json::json!({}));
}
