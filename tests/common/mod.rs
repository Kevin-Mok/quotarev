//! Shared golden-file parity helpers for the `ai-pace-rust` integration tests.
//!
//! Every golden test compares JSON through [`assert_json_eq`], so one
//! difference is reported the same way everywhere: as the RFC 6901 JSON
//! pointer of the first difference, with the root printed as `/`. Numbers
//! compare with the tolerance the plan pins:
//! `abs(a - b) <= 1e-9 * max(1.0, abs(b))`, so a Python `1` equals a Rust `1.0`.
//!
//! Each integration-test binary uses a different subset of these helpers, so
//! items unused here are expected.
#![allow(dead_code)]

use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Keys that every recorded Python run changes, removed by [`strip_volatile`].
const VOLATILE_KEYS: &[&str] = &[
    "generated_at",
    "generated_ts",
    "ts",
    "time",
    "checked_at",
    "refreshedAt",
    "at",
];

/// Relative tolerance for float comparison: `1e-9 * max(1.0, abs(expected))`.
const REL_TOL: f64 = 1e-9;

/// Compares two JSON values, panicking on the first difference.
///
/// Numbers compare within [`REL_TOL`]; objects compare by key set, then per
/// key; arrays by length, then per index; anything else with `==`. The panic
/// message ends with the JSON pointer of the difference and prints the root as
/// `/`.
pub fn assert_json_eq(actual: &Value, expected: &Value) {
    if let Some(diff) = compare(actual, expected, "") {
        let pointer = if diff.pointer.is_empty() {
            "/".to_string()
        } else {
            diff.pointer
        };
        panic!("assert_json_eq: {} at JSON pointer {}", diff.detail, pointer);
    }
}

/// Returns `concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden")`.
pub fn golden_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden"))
}

/// Parses every non-blank line of `golden_dir()/name` as one JSON value.
///
/// A missing or unreadable file panics with its path; an unparsable line
/// panics with the path and the 1-based line number.
pub fn golden_lines(name: &str) -> Vec<Value> {
    let path = golden_dir().join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("golden_lines: cannot read {}: {err}", path.display()));
    let mut values = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value = serde_json::from_str(line).unwrap_or_else(|err| {
            panic!(
                "golden_lines: {} line {} is not JSON: {err}",
                path.display(),
                index + 1
            )
        });
        values.push(value);
    }
    values
}

/// Removes [`VOLATILE_KEYS`] from every object at every depth.
pub fn strip_volatile(value: Value) -> Value {
    match value {
        Value::Object(entries) => {
            let mut kept = Map::new();
            for (key, entry) in entries {
                if VOLATILE_KEYS.contains(&key.as_str()) {
                    continue;
                }
                kept.insert(key, strip_volatile(entry));
            }
            Value::Object(kept)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(strip_volatile).collect()),
        other => other,
    }
}

/// Creates and returns a fresh directory `ai-pace-rust-<tag>-<pid>-<counter>`
/// under `std::env::temp_dir()`.
pub fn temp_home(tag: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ai-pace-rust-{tag}-{}-{counter}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|err| panic!("temp_home: cannot create {}: {err}", dir.display()));
    dir
}

/// The first difference between two values while comparing them.
struct Difference {
    pointer: String,
    detail: String,
}

fn compare(actual: &Value, expected: &Value, pointer: &str) -> Option<Difference> {
    match (actual, expected) {
        (Value::Number(actual), Value::Number(expected)) => {
            let equal = match (actual.as_f64(), expected.as_f64()) {
                (Some(left), Some(right)) => {
                    left == right || (left - right).abs() <= REL_TOL * 1.0_f64.max(right.abs())
                }
                _ => actual == expected,
            };
            if equal {
                None
            } else {
                Some(Difference {
                    pointer: pointer.to_string(),
                    detail: format!("numbers differ: {actual} != {expected}"),
                })
            }
        }
        (Value::Object(actual), Value::Object(expected)) => {
            for key in expected.keys() {
                if !actual.contains_key(key) {
                    return Some(Difference {
                        pointer: child_pointer(pointer, key),
                        detail: format!("key {key:?} missing from actual"),
                    });
                }
            }
            for key in actual.keys() {
                if !expected.contains_key(key) {
                    return Some(Difference {
                        pointer: child_pointer(pointer, key),
                        detail: format!("key {key:?} not in expected"),
                    });
                }
            }
            for (key, expected_entry) in expected {
                let actual_entry = actual
                    .get(key.as_str())
                    .expect("key presence was checked above");
                if let Some(diff) =
                    compare(actual_entry, expected_entry, &child_pointer(pointer, key))
                {
                    return Some(diff);
                }
            }
            None
        }
        (Value::Array(actual), Value::Array(expected)) => {
            if actual.len() != expected.len() {
                return Some(Difference {
                    pointer: pointer.to_string(),
                    detail: format!(
                        "array lengths differ: actual {} != expected {}",
                        actual.len(),
                        expected.len()
                    ),
                });
            }
            for (index, (actual_entry, expected_entry)) in
                actual.iter().zip(expected.iter()).enumerate()
            {
                let child = format!("{pointer}/{index}");
                if let Some(diff) = compare(actual_entry, expected_entry, &child) {
                    return Some(diff);
                }
            }
            None
        }
        _ if actual == expected => None,
        _ => Some(Difference {
            pointer: pointer.to_string(),
            detail: format!("values differ: {actual} != {expected}"),
        }),
    }
}

/// Appends an RFC 6901 reference token, escaping `~` and `/`.
fn child_pointer(pointer: &str, key: &str) -> String {
    let escaped = key.replace('~', "~0").replace('/', "~1");
    format!("{pointer}/{escaped}")
}
