//! RED-first test for card `parity-util`: every golden test compares JSON one
//! way, through the shared helpers in `tests/common/mod.rs`.

mod common;

use common::{assert_json_eq, golden_dir, golden_lines, strip_volatile, temp_home};
use serde_json::Value;
use std::panic;

fn panic_message(result: std::thread::Result<()>) -> String {
    match result {
        Ok(()) => panic!("expected assert_json_eq to panic, but it returned"),
        Err(payload) => payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| {
                payload
                    .downcast_ref::<&str>()
                    .map(|text| text.to_string())
            })
            .expect("panic payload should be a string"),
    }
}

fn caught<F: FnOnce()>(body: F) -> String {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let result = panic::catch_unwind(panic::AssertUnwindSafe(body));
    panic::set_hook(hook);
    panic_message(result)
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("test literal must be valid JSON")
}

#[test]
fn integers_and_floats_compare_equal() {
    assert_json_eq(&json("1"), &json("1.0"));
    assert_json_eq(&json(r#"{"n": 1, "m": 2}"#), &json(r#"{"n": 1.0, "m": 2}"#));
}

#[test]
fn float_sums_compare_within_the_relative_tolerance() {
    assert_json_eq(&json("0.30000000000000004"), &json("0.3"));
}

#[test]
fn numbers_beyond_the_tolerance_differ() {
    // 1e-7 is far above the 1e-9 relative tolerance.
    let message = caught(|| assert_json_eq(&json("1.0000001"), &json("1.0")));
    assert!(message.ends_with('/'), "panic message was {message:?}");
}

#[test]
fn differing_numbers_panic_with_the_root_pointer() {
    let message = caught(|| assert_json_eq(&json("1"), &json("2")));
    assert!(message.ends_with('/'), "panic message was {message:?}");
}

#[test]
fn nested_differences_name_the_first_json_pointer() {
    let message = caught(|| {
        assert_json_eq(
            &json(r#"{"a": {"b": [1, 2, 3]}, "c": 1}"#),
            &json(r#"{"a": {"b": [1, 2, 4]}, "c": 1}"#),
        )
    });
    assert!(message.contains("/a/b/2"), "panic message was {message:?}");
}

#[test]
fn missing_and_extra_keys_differ() {
    let message = caught(|| assert_json_eq(&json(r#"{"a":1}"#), &json(r#"{"a":1,"b":2}"#)));
    assert!(message.contains("missing"), "panic message was {message:?}");
}

#[test]
fn equal_trees_do_not_panic() {
    assert_json_eq(
        &json(r#"{"a": [1, 2.0, 3], "b": {"ts": 1}}"#),
        &json(r#"{"a": [1, 2, 3], "b": {"ts": 1.0}}"#),
    );
}

#[test]
fn strip_volatile_drops_volatile_keys_at_every_depth() {
    let stripped = strip_volatile(json(r#"{"a":{"ts":1,"b":2}}"#));
    assert_eq!(stripped, json(r#"{"a":{"b":2}}"#));

    let wide = strip_volatile(json(
        r#"{
            "generated_at": "x",
            "generated_ts": 1,
            "ts": 2,
            "time": 3,
            "checked_at": 4,
            "refreshedAt": 5,
            "at": 6,
            "keep": 7,
            "list": [{"at": 8, "keep": 9}, [{"time": 10, "keep": 11}]]
        }"#,
    ));
    assert_eq!(
        wide,
        json(r#"{"keep": 7, "list": [{"keep": 9}, [{"keep": 11}]]}"#)
    );
}

#[test]
fn golden_dir_points_at_the_committed_fixtures() {
    let dir = golden_dir();
    assert!(
        dir.ends_with("tests/golden"),
        "golden_dir was {}",
        dir.display()
    );
    assert!(
        dir.join("width_table.bin").is_file(),
        "missing {}",
        dir.join("width_table.bin").display()
    );
}

#[test]
fn golden_lines_names_the_missing_path() {
    let message = caught(|| {
        golden_lines("definitely-not-a-golden-file.jsonl");
    });
    assert!(
        message.contains("definitely-not-a-golden-file.jsonl"),
        "panic message was {message:?}"
    );
}

#[test]
fn golden_lines_reports_the_file_it_cannot_parse() {
    let message = caught(|| {
        golden_lines("width_table.bin");
    });
    assert!(
        message.contains("width_table.bin"),
        "panic message was {message:?}"
    );
}

#[test]
fn temp_home_creates_unique_directories() {
    let first = temp_home("parity");
    let second = temp_home("parity");
    assert!(first.is_dir(), "missing {}", first.display());
    assert!(second.is_dir(), "missing {}", second.display());
    assert_ne!(first, second);
    let name = first
        .file_name()
        .and_then(|name| name.to_str())
        .expect("temp_home name must be UTF-8");
    assert!(name.starts_with("ai-pace-rust-parity-"), "name was {name}");
    assert!(
        name.contains(&format!("-{}-", std::process::id())),
        "name must carry the pid: {name}"
    );
}
