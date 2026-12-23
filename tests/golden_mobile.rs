//! Golden parity test for card `render-mobile`.
//!
//! Every `mobile` case in `tests/golden/render_cases.jsonl` is rendered from the
//! matching `tests/golden/state_cases.jsonl` state and compared byte for byte
//! with the Python `render_mobile` output recorded by `tests/golden/gen.py`.
//!
//! The test never reads live user data: every `AI_PACE_RUST_*` path points into a
//! temporary directory, and `render_mobile` itself is a pure function of the
//! state it is given.

mod common;

use std::collections::BTreeMap;
use std::env;
use std::fs;

use serde_json::Value;

use ai_pace_rust::mobile::render_mobile;
use ai_pace_rust::types::State;

/// Points every `AI_PACE_RUST_*` path at a fresh temporary directory.
fn isolate_environment() {
    let root = env::temp_dir().join(format!("ai-pace-rust-mobile-{}", std::process::id()));
    fs::create_dir_all(&root).expect("create temporary home");
    env::set_var("AI_PACE_RUST_HOME", &root);
    env::set_var("AI_PACE_RUST_STATE_DIR", root.join("state"));
    env::set_var("AI_PACE_RUST_OPENCODE_DB", root.join("opencode.db"));
}

/// Loads every recorded state by its case id.
fn golden_states() -> BTreeMap<String, State> {
    let mut states = BTreeMap::new();
    for case in common::golden_lines("state_cases.jsonl") {
        let id = case
            .get("id")
            .and_then(Value::as_str)
            .expect("state case has an id")
            .to_string();
        let body = case.get("state").expect("state case has a state");
        let state: State = serde_json::from_value(body.clone())
            .unwrap_or_else(|error| panic!("state case {id} does not fit types::State: {error}"));
        states.insert(id, state);
    }
    states
}

/// The first line number and content difference between two renders.
fn first_difference(actual: &str, expected: &str) -> String {
    let actual_lines: Vec<&str> = actual.split('\n').collect();
    let expected_lines: Vec<&str> = expected.split('\n').collect();
    let first = actual_lines
        .iter()
        .zip(expected_lines.iter())
        .position(|(left, right)| left != right);
    match first {
        Some(index) => format!(
            "line {} differs: actual {:?} != expected {:?} ({} actual lines, {} expected lines)",
            index + 1,
            actual_lines[index],
            expected_lines[index],
            actual_lines.len(),
            expected_lines.len()
        ),
        None => format!(
            "{} actual lines vs {} expected lines",
            actual_lines.len(),
            expected_lines.len()
        ),
    }
}

#[test]
fn every_mobile_case_is_byte_identical() {
    isolate_environment();
    let states = golden_states();

    let mut checked = 0usize;
    for case in common::golden_lines("render_cases.jsonl") {
        if case.get("kind").and_then(Value::as_str) != Some("mobile") {
            continue;
        }
        let id = case
            .get("id")
            .and_then(Value::as_str)
            .expect("render case has an id");
        let state_id = case
            .get("state")
            .and_then(Value::as_str)
            .expect("render case names a state");
        let state = states
            .get(state_id)
            .unwrap_or_else(|| panic!("render case {id} names missing state {state_id}"));
        let width = case
            .get("width")
            .and_then(Value::as_u64)
            .expect("render case has a width") as u16;
        let plain = case
            .get("plain")
            .and_then(Value::as_bool)
            .expect("render case has plain");
        let color = case
            .get("color")
            .and_then(Value::as_bool)
            .expect("render case has color");
        let details = case
            .get("details")
            .and_then(Value::as_bool)
            .expect("render case has details");
        let debug = case
            .get("debug")
            .and_then(Value::as_bool)
            .expect("render case has debug");
        let expected = case
            .get("expected")
            .and_then(Value::as_str)
            .expect("render case has expected text");

        let actual = render_mobile(state, width, plain, color, details, debug);
        if actual != expected {
            panic!("case {id} differs: {}", first_difference(&actual, expected));
        }
        checked += 1;
    }

    assert_eq!(checked, 56, "every mobile golden case was compared");
}
