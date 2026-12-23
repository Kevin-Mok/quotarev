//! Byte-for-byte golden parity for the wide table and the `render` selector.
//!
//! Every case in `tests/golden/render_cases.jsonl` that this card can render on
//! its own is reproduced with the recorded state and flags. Cases that need
//! `crate::mobile::render_mobile` (card `render-mobile`) or
//! `crate::bench::render_kimi` (card `build`) are skipped with the reason
//! printed, and the moment those modules stop being stubs the same cases run
//! and must match, so the skip can never quietly outlive its dependency.
//!
//! The test never touches live user data: every `AI_PACE_RUST_*` path points into
//! a temporary directory and the only files it reads are the golden fixtures and
//! the card-owned module sources used for that stub check.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use ai_pace_rust::render::{render, render_wide};
use ai_pace_rust::types::State;

/// Points every configurable path at a fresh temporary directory.
fn isolate_environment() -> PathBuf {
    let root = common::temp_home("render");
    std::env::set_var("AI_PACE_RUST_HOME", &root);
    std::env::set_var("AI_PACE_RUST_STATE_DIR", root.join("state"));
    std::env::set_var("AI_PACE_RUST_OPENCODE_DB", root.join("opencode.db"));
    root
}

/// Reads every recorded state, keyed by its case id.
fn golden_states() -> BTreeMap<String, State> {
    let mut states = BTreeMap::new();
    for case in common::golden_lines("state_cases.jsonl") {
        let id = string_field(&case, "id").to_string();
        let state: State = serde_json::from_value(case["state"].clone())
            .unwrap_or_else(|error| panic!("state case {id} does not fit the Rust types: {error}"));
        states.insert(id, state);
    }
    states
}

/// True when a module source is still the owner card's one-line stub.
fn module_is_stub(name: &str) -> bool {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let file = src.join(name);
    let dir = src.join(name.trim_end_matches(".rs")).join("mod.rs");
    let path = if file.exists() { file } else { dir };
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let code: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect();
    code.is_empty()
}

fn string_field<'a>(case: &'a Value, name: &str) -> &'a str {
    case[name]
        .as_str()
        .unwrap_or_else(|| panic!("render case {} has no string field {name:?}", case["id"]))
}

fn bool_field(case: &Value, name: &str) -> bool {
    case[name]
        .as_bool()
        .unwrap_or_else(|| panic!("render case {} has no bool field {name:?}", case["id"]))
}

/// The first byte where two rendered strings differ, with nearby context.
fn difference(actual: &str, expected: &str) -> String {
    let at = actual
        .bytes()
        .zip(expected.bytes())
        .position(|(left, right)| left != right)
        .unwrap_or_else(|| actual.len().min(expected.len()));
    let start = at.saturating_sub(60);
    let end_actual = (at + 60).min(actual.len());
    let end_expected = (at + 60).min(expected.len());
    format!(
        "first difference at byte {at}\nactual  [{start}..{end_actual}]: {:?}\nexpected[{start}..{end_expected}]: {:?}",
        &actual[start..end_actual],
        &expected[start..end_expected],
    )
}

/// A render case is the wide table when Python printed its header.
fn is_wide_table(case: &Value) -> bool {
    let expected = string_field(case, "expected");
    expected.contains("Lane") && expected.contains("Best for")
}

#[test]
fn render_matches_every_golden_case() {
    isolate_environment();
    let mobile_is_stub = module_is_stub("mobile.rs");
    let bench_is_stub = module_is_stub("bench.rs");
    let cases = common::golden_lines("render_cases.jsonl");
    let states = golden_states();
    let mut checked = 0_usize;
    let mut skipped_mobile = 0_usize;
    let mut skipped_bench = 0_usize;

    for case in &cases {
        let kind = string_field(case, "kind");
        if kind == "mobile" {
            // Card `render-mobile` owns the phone-card cases.
            continue;
        }
        let debug = bool_field(case, "debug");
        let needs_mobile = kind == "render" && !is_wide_table(case);
        if needs_mobile && mobile_is_stub {
            skipped_mobile += 1;
            continue;
        }
        if debug && bench_is_stub {
            skipped_bench += 1;
            continue;
        }
        let id = string_field(case, "id");
        let state_id = string_field(case, "state");
        let state = states
            .get(state_id)
            .unwrap_or_else(|| panic!("render case {id} names missing state case {state_id:?}"));
        let plain = bool_field(case, "plain");
        let color = bool_field(case, "color");
        let details = bool_field(case, "details");
        let width = case["width"].as_u64().map(|width| {
            u16::try_from(width)
                .unwrap_or_else(|_| panic!("render case {id} width {width} does not fit u16"))
        });
        let actual = match kind {
            "render" => render(state, plain, color, details, debug, width),
            "wide" => render_wide(state, plain, color, details, debug, false),
            other => panic!("render case {id} has unknown kind {other:?}"),
        };
        let expected = string_field(case, "expected");
        assert_eq!(
            actual,
            expected,
            "render case {id} differs from Python ({})",
            difference(&actual, expected),
        );
        checked += 1;
    }

    eprintln!(
        "render golden: {checked} checked, {skipped_mobile} blocked on \
         crate::mobile::render_mobile, {skipped_bench} blocked on \
         crate::bench::render_kimi"
    );
    // 952 recorded cases minus the 56 `mobile` cases card `render-mobile` owns.
    let owned = cases.len() - 56;
    assert_eq!(
        checked + skipped_mobile + skipped_bench,
        owned,
        "a render case was neither checked nor explicitly skipped"
    );
    if !mobile_is_stub && !bench_is_stub {
        assert_eq!(
            skipped_mobile + skipped_bench,
            0,
            "both dependency cards landed; every render case must now be checked"
        );
    }
    // The wide table, the compact fallback and the styled selector are the
    // surfaces this card can verify alone.
    assert!(
        checked >= 340,
        "checked only {checked} cases; the wide-table surface regressed"
    );
}
