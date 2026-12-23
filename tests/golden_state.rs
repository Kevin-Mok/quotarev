//! Golden parity: `build` reproduces every recorded Python state.
//!
//! Each `state_cases.jsonl` line carries the exact loader outputs, quota
//! payload and free Flash guard that Python's `build` consumed, plus the state
//! it produced. The test replays those inputs and compares the whole JSON body
//! with [`common::assert_json_eq`], so the first difference reports its JSON
//! pointer.

mod common;

use ai_pace_rust::build::{build, BuildInputs};
use ai_pace_rust::pace::TORONTO;
use ai_pace_rust::types::UsageData;
use chrono::{DateTime, TimeZone};
use serde_json::Value;

#[test]
fn build_matches_every_golden_state() {
    let cases = common::golden_lines("state_cases.jsonl");
    assert!(!cases.is_empty(), "state_cases.jsonl has no cases");

    for case in &cases {
        let id = case.get("id").and_then(Value::as_str).unwrap_or("?");
        let at = case
            .get("at")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("case {id}: missing `at`"));
        // Python relabels the fixture's wall clock as Toronto
        // (`fromisoformat(at).replace(tzinfo=TORONTO)`), so drop the recorded
        // offset and attach Toronto instead of converting.
        let parsed = DateTime::parse_from_rfc3339(at)
            .unwrap_or_else(|err| panic!("case {id}: cannot parse `at` {at}: {err}"));
        let local = TORONTO
            .from_local_datetime(&parsed.naive_local())
            .earliest()
            .unwrap_or_else(|| panic!("case {id}: `{at}` is not a Toronto wall clock"));
        let now = local.timestamp() as f64;

        let usage: UsageData = serde_json::from_value(case["inputs"].clone())
            .unwrap_or_else(|err| panic!("case {id}: cannot read `inputs`: {err}"));
        // The codex model is environment-derived and not part of the recorded
        // loader inputs; the golden state itself records what Python read.
        let codex_model = case["state"]["codex"]["model"]
            .as_str()
            .map(str::to_string);

        let state = build(&BuildInputs {
            now,
            local,
            quota: case["quota"].clone(),
            free_flash: case.get("free_flash").cloned(),
            usage,
            codex_model,
        });
        let actual = serde_json::to_value(&state)
            .unwrap_or_else(|err| panic!("case {id}: cannot serialize state: {err}"));
        common::assert_json_eq(&actual, &case["state"]);
    }
}
