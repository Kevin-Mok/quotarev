//! Byte-parity tests for `abbrev_ds`, `context_block` and `for_harness`.
//!
//! Every expected string comes from the Python implementation recorded in
//! `tests/golden/state_cases.jsonl`. The test never touches live user data.

mod common;

use ai_pace_rust::context::{abbrev_ds, context_block, for_harness};
use ai_pace_rust::types::State;
use common::golden_lines;
use serde_json::Value;

fn state_of<'a>(case: &'a Value, id: &str, field: &str) -> &'a Value {
    case.get(field)
        .unwrap_or_else(|| panic!("case {id} has no `{field}`"))
}

#[test]
fn golden_context_and_harnesses_match_python() {
    let cases = golden_lines("state_cases.jsonl");
    assert!(!cases.is_empty(), "state_cases.jsonl is empty");

    let mut harness_calls = 0usize;
    for case in &cases {
        let id = case
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("<unnamed>")
            .to_string();
        let state: State = serde_json::from_value(state_of(case, &id, "state").clone())
            .unwrap_or_else(|error| panic!("case {id} state does not fit State: {error}"));

        let expected_context = state_of(case, &id, "context")
            .as_str()
            .unwrap_or_else(|| panic!("case {id} context is not a string"));
        assert_eq!(
            context_block(&state),
            expected_context,
            "case {id}: context_block differs from Python"
        );

        let harnesses = state_of(case, &id, "for_harness")
            .as_object()
            .unwrap_or_else(|| panic!("case {id} for_harness is not an object"));
        for (harness, expected) in harnesses {
            let expected = expected
                .as_str()
                .unwrap_or_else(|| panic!("case {id}: for_harness[{harness}] is not a string"));
            let actual = for_harness(&state, harness).unwrap_or_else(|error| {
                panic!("case {id}: for_harness[{harness}] errored: {error}")
            });
            assert_eq!(
                actual, expected,
                "case {id}: for_harness[{harness}] differs from Python"
            );
            harness_calls += 1;
        }
    }

    assert!(
        harness_calls >= cases.len() * 6,
        "expected six harnesses per case, saw {harness_calls}"
    );
}

#[test]
fn unknown_harness_returns_python_value_error() {
    let cases = golden_lines("state_cases.jsonl");
    let case = cases.first().expect("at least one golden case");
    let state: State = serde_json::from_value(state_of(case, "<first>", "state").clone())
        .expect("first golden state fits State");

    assert_eq!(
        for_harness(&state, "bogus"),
        Err("unknown harness: bogus".to_string())
    );
}

#[test]
fn abbrev_ds_maps_every_python_spelling() {
    let cases = [
        ("opendesign/deepseek-v4.1-flash-eco", "opendesign/1214-eco"),
        ("opencode/deepseek-v4.1-flash-free", "opencode/1214-free"),
        ("opencode-go/deepseek-v4.1-flash", "opencode-go/ds-1214"),
        ("DeepSeek V4.1 Flash 1214", "ds-1214"),
        ("deepseek flash 1214", "ds-1214"),
        ("Flash 1214", "ds-1214"),
        (
            "Free Flash uses its own daily quota",
            "Free ds-1214 uses its own daily quota",
        ),
        ("deepseek", "ds"),
        ("gemini-helium-low", "low"),
        ("gemini-helium-headless-high", "headless-high"),
        ("a gemini-helium-low b", "a low b"),
        ("kimi-k3.1-pro", "kimi-k3.1-pro"),
        ("ds-1214-freed", "ds-1214-freed"),
    ];
    for (input, expected) in cases {
        assert_eq!(abbrev_ds(input), expected, "abbrev_ds({input:?})");
    }
}
