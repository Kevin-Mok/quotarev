//! Golden parity for the pure pacing helpers in `src/pace.rs`.
//!
//! `state_cases.jsonl` records, for every case, the Python results of the
//! helpers this card ports: the `LANES` walk (`window_metric`,
//! `reset_display`, `early_burn_multiple`), `human_duration`,
//! `go_flash_burn_multiple`, `claude_local_pace`, `is_zai_peak` and the four
//! `free_pool*` helpers. The test replays the same walk on the recorded quota
//! payload and compares every helper field through [`common::assert_json_eq`].
//!
//! A few ported helpers have no golden field of their own (`parse_ts`,
//! `iso_ts`, `calendar_month_before`, `calendar_month_elapsed_days`,
//! `classify`, `fmt_sustain`, `parse_free_flash_limits`,
//! `fmt_token_count`, `fmt_tokens_short`, `free_flash_limits_summary`,
//! `claude_token_cost`). Their expectations below were recorded by running
//! the same functions in `dot_local/bin/executable_ai-pace` with Python 3 and
//! are pinned here as text/numbers.

mod common;

use ai_pace_rust::pace;
use ai_pace_rust::types::{Event, FreeFlash, LaneWindow, State};
use chrono::{DateTime, Timelike};
use chrono_tz::Tz;
use serde_json::{json, Value};

/// One lane of Python's `LANES`: provider id, unit, and its window spec map.
struct LaneSpec {
    provider: &'static str,
    unit: Option<&'static str>,
    windows: &'static [(&'static str, &'static str, Option<f64>)],
}

/// Python `LANES` in order. `opendesign` is skipped by `build` and by the
/// golden generator's `_lane_windows`.
const LANES: &[LaneSpec] = &[
    LaneSpec {
        provider: "claude",
        unit: None,
        windows: &[
            ("five_hour", "5h", None),
            ("seven_day", "7d", None),
            ("extra_usage", "extra $", Some(20.0)),
        ],
    },
    LaneSpec {
        provider: "zai",
        unit: Some("cr"),
        windows: &[
            ("five_hour", "5h", Some(2000.0)),
            ("weekly", "7d", Some(10000.0)),
        ],
    },
    LaneSpec {
        provider: "opencode-go",
        unit: Some("$"),
        windows: &[
            ("rolling", "5h", Some(20.0)),
            ("weekly", "7d", Some(50.0)),
            ("monthly", "30d", Some(100.0)),
        ],
    },
    LaneSpec {
        provider: "codex",
        unit: None,
        windows: &[
            ("five_hour", "5h", None),
            ("weekly", "7d", None),
            ("window:720h", "720h", None),
        ],
    },
    LaneSpec {
        provider: "agy",
        unit: None,
        windows: &[
            ("gemini_5h", "Gemini 5h", None),
            ("gemini_weekly", "Gemini 7d", None),
            ("claude_gpt_5h", "Claude/GPT 5h", None),
            ("claude_gpt_weekly", "Claude/GPT 7d", None),
            ("gemini_argon_5h", "Argon 5h", None),
            ("gemini_argon_weekly", "Argon 7d", None),
        ],
    },
];

/// Epoch seconds of an ISO timestamp. Python's `now` is the same instant.
fn seconds(value: &str) -> f64 {
    DateTime::parse_from_rfc3339(value)
        .unwrap_or_else(|err| panic!("timestamp {value}: {err}"))
        .timestamp() as f64
}

/// Toronto local time for an Ottawa-style ISO timestamp.
fn toronto_local(value: &str) -> DateTime<Tz> {
    DateTime::parse_from_rfc3339(value)
        .unwrap_or_else(|err| panic!("timestamp {value}: {err}"))
        .with_timezone(&chrono_tz::America::Toronto)
}

/// Serializes a metric the way the golden file records `window_metric`.
///
/// Python's intermediate metric dict carries `status: None`; `LaneWindow`
/// stores `status` as a `String`, so an unset status serializes as `""` and is
/// normalized back to `null` for the comparison.
fn metric_value(metric: &LaneWindow) -> Value {
    let mut value = serde_json::to_value(metric).expect("serialize metric");
    if value.get("status").and_then(Value::as_str) == Some("") {
        value["status"] = Value::Null;
    }
    value
}

/// One entry of the golden `window_metric` walk.
struct WindowEntry {
    provider: String,
    window: String,
    raw: Value,
    metric: LaneWindow,
}

/// Mirrors the golden generator's `_lane_windows`: only providers present in
/// the quota payload, only windows whose id is in the lane spec (or the `agy`
/// `model:` prefix).
fn window_entries(quota: &Value, now: f64) -> Vec<WindowEntry> {
    let empty = Vec::new();
    let providers = quota
        .get("providers")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    let mut entries = Vec::new();
    for spec in LANES {
        let Some(provider) = providers.iter().find(|provider| {
            provider.get("provider").and_then(Value::as_str) == Some(spec.provider)
        }) else {
            continue;
        };
        let Some(windows) = provider.get("windows").and_then(Value::as_array) else {
            continue;
        };
        for window in windows {
            let Some(window_id) = window.get("id").and_then(Value::as_str) else {
                continue;
            };
            let (label, pool) = if spec.provider == "agy" && window_id.starts_with("model:") {
                let fallback = &window_id["model:".len()..];
                let label = window
                    .get("label")
                    .and_then(Value::as_str)
                    .filter(|label| !label.is_empty())
                    .unwrap_or(fallback);
                (label.to_string(), None)
            } else if let Some((_, label, pool)) = spec
                .windows
                .iter()
                .find(|(known, _, _)| *known == window_id)
            {
                (label.to_string(), *pool)
            } else {
                continue;
            };
            let Some(metric) = pace::window_metric(window, &label, pool, spec.unit, now) else {
                continue;
            };
            entries.push(WindowEntry {
                provider: spec.provider.to_string(),
                window: window_id.to_string(),
                raw: window.clone(),
                metric,
            });
        }
    }
    entries
}

#[test]
fn golden_helpers_match_python() {
    let cases = common::golden_lines("state_cases.jsonl");
    assert!(!cases.is_empty(), "state_cases.jsonl has no cases");

    for case in &cases {
        let id = case["id"].as_str().unwrap_or("<no id>");
        let at = case["at"].as_str().unwrap_or_else(|| panic!("{id}: no at"));
        let now = seconds(at);
        let helpers = &case["helpers"];
        let entries = window_entries(&case["quota"], now);

        let mut windows = Vec::new();
        let mut go_entries = Vec::new();
        let mut claude_entries = Vec::new();
        let go_events: Vec<Event> =
            serde_json::from_value(case["inputs"]["go_flash"]["events"].clone())
                .unwrap_or_else(|err| panic!("{id}: go_flash events: {err}"));
        let claude_events: Vec<Event> =
            serde_json::from_value(case["inputs"]["claude"]["events"].clone())
                .unwrap_or_else(|err| panic!("{id}: claude events: {err}"));

        for entry in &entries {
            windows.push(json!({
                "provider": entry.provider,
                "window": entry.window,
                "metric": metric_value(&entry.metric),
                "reset_display": pace::reset_display(&entry.metric, now),
                "early_burn_multiple":
                    pace::early_burn_multiple(&entry.raw, &entry.metric, now),
            }));
            if entry.provider == "opencode-go" {
                go_entries.push(json!({
                    "window": entry.window,
                    "burn": pace::go_flash_burn_multiple(&entry.metric, &go_events, now),
                }));
            }
            if entry.provider == "claude" {
                claude_entries.push(json!({
                    "window": entry.window,
                    "pace": pace::claude_local_pace(&entry.metric, &claude_events, now),
                }));
            }
        }

        let actual = json!({
            "human_duration": helpers["human_duration"]
                .as_array()
                .unwrap_or_else(|| panic!("{id}: human_duration is not an array"))
                .iter()
                .map(|pair| {
                    let value = pair[0]
                        .as_f64()
                        .unwrap_or_else(|| panic!("{id}: human_duration input is not a number"));
                    json!([value, pace::human_duration(Some(value))])
                })
                .collect::<Vec<_>>(),
            "window_metric": windows,
            "go_flash_burn_multiple": go_entries,
            "claude_local_pace": claude_entries,
            "is_zai_peak": pace::is_zai_peak(&toronto_local(at)),
        });

        let expectations = json!({
            "human_duration": helpers["human_duration"],
            "window_metric": helpers["window_metric"],
            "go_flash_burn_multiple": helpers["go_flash_burn_multiple"],
            "claude_local_pace": helpers["claude_local_pace"],
            "is_zai_peak": helpers["is_zai_peak"],
        });
        common::assert_json_eq(&actual, &expectations);

        let state: State = serde_json::from_value(case["state"].clone())
            .unwrap_or_else(|err| panic!("{id}: state: {err}"));
        common::assert_json_eq(
            &serde_json::to_value(pace::free_pool_summary(&state.free_flash, now))
                .expect("serialize free_pool_summary"),
            &helpers["free_pool_summary"],
        );
        assert_eq!(
            pace::free_track_line(&state.free_pool),
            helpers["free_track_line"]
                .as_str()
                .unwrap_or_else(|| panic!("{id}: free_track_line")),
            "{id}: free_track_line"
        );
        assert_eq!(
            pace::free_table_pace(&state.free_pool),
            helpers["free_table_pace"]
                .as_str()
                .unwrap_or_else(|| panic!("{id}: free_table_pace")),
            "{id}: free_table_pace"
        );
        assert_eq!(
            pace::free_pool_line(&state.free_pool),
            helpers["free_pool_line"]
                .as_str()
                .unwrap_or_else(|| panic!("{id}: free_pool_line")),
            "{id}: free_pool_line"
        );
        assert_eq!(
            pace::reset_display(&entries[0].metric, now),
            helpers["window_metric"][0]["reset_display"]
                .as_str()
                .unwrap_or(""),
            "{id}: reset_display"
        );
    }
}

/// Builds a `LaneWindow` from JSON so the helper tests stay one line per case.
/// Every base field is filled so each case only names the fields it exercises.
fn window(overrides: Value) -> LaneWindow {
    let Value::Object(overrides) = overrides else {
        panic!("window overrides must be a JSON object");
    };
    let mut base = json!({
        "id": "window", "label": "", "remaining_pct": 0.0, "resets_in": "\u{2014}",
        "resets_in_seconds": null, "resets_at": null, "days_left": null,
        "sustain_pct_day": null, "sustain_abs_day": null, "unit": null,
        "burn_multiple": null, "pool": null, "resets_ts": null, "status": "",
    });
    base.as_object_mut()
        .expect("base is an object")
        .extend(overrides);
    serde_json::from_value(base).expect("LaneWindow from JSON")
}

#[test]
fn recorded_python_values_match() {
    // `human_duration(None)` returns an em dash.
    assert_eq!(pace::human_duration(None), "\u{2014}");
    assert_eq!(
        pace::reset_display(&window(json!({"resets_in": "\u{2014}"})), 0.0),
        "\u{2014}"
    );
    assert_eq!(
        pace::reset_display(&window(json!({"resets_in": "5d"})), 0.0),
        "5d"
    );

    // parse_ts accepts every shape quota payloads and JSONL rows use.
    let parsed = [
        (None, None),
        (Some(""), None),
        (Some("bogus"), None),
        (Some("2027-01-10T00:00:00Z"), Some(1799539200.0)),
        (Some("2026-12-16T20:00:00+00:00"), Some(1797451200.0)),
        (Some("2026-12-15T14:00:00"), Some(1797343200.0)),
        (Some("2026-12-15"), Some(1797292800.0)),
        (Some("2026-12-15T14:00:00.500000-05:00"), Some(1797361200.5)),
    ];
    for (input, expected) in parsed {
        let actual = pace::parse_ts(input);
        match expected {
            Some(expected) => assert_eq!(actual, Some(expected), "parse_ts({input:?})"),
            None => assert_eq!(actual, None, "parse_ts({input:?})"),
        }
    }

    // _iso_ts is UTC with six fractional digits only when the fraction is set.
    let iso = [
        (1799539200.0, "2027-01-10T00:00:00+00:00"),
        (1799539200.5, "2027-01-10T00:00:00.500000+00:00"),
        (0.0, "1970-01-01T00:00:00+00:00"),
        (-5.0, "1969-12-31T23:59:55+00:00"),
        (1234567890.123456, "2009-02-13T23:31:30.123456+00:00"),
    ];
    for (ts, expected) in iso {
        assert_eq!(pace::iso_ts(ts), expected, "iso_ts({ts})");
    }

    // _calendar_month_before returns the previous month at the reset time-of-day.
    let month_before = [
        (1799539200.0, 1796860800.0),
        (1773000000.0, 1770580800.0),
        (1767225600.0, 1764547200.0),
        (1700000000.0, 1697321600.0),
    ];
    for (ts, expected) in month_before {
        common::assert_json_eq(&json!(pace::calendar_month_before(ts)), &json!(expected));
    }

    let monthly = window(json!({
        "id": "monthly", "resets_ts": 1799539200.0, "remaining_pct": 80.0,
        "days_left": 5.0, "resets_in": "in 5d 3h",
    }));
    common::assert_json_eq(
        &json!(pace::calendar_month_elapsed_days(&monthly, 1799107200.0)),
        &json!(26.0),
    );
    assert_eq!(
        pace::calendar_month_elapsed_days(&monthly, 1799539200.0),
        None
    );
    assert_eq!(
        pace::calendar_month_elapsed_days(&monthly, 1799625600.0),
        None
    );
    common::assert_json_eq(
        &json!(pace::calendar_month_elapsed_days(&monthly, 1790000000.0)),
        &json!(0.0),
    );

    // classify: expired-window and burn thresholds, with session ids exempt.
    let classify = [
        (
            json!({"remaining_pct": 80.0, "burn_multiple": 1.0, "days_left": 2.5}),
            false,
            "USE NOW (EXPIRING)",
        ),
        (
            json!({"remaining_pct": 80.0, "burn_multiple": 0.8, "days_left": null}),
            false,
            "SURPLUS",
        ),
        (
            json!({"remaining_pct": 100.0, "burn_multiple": 1.9, "days_left": 2.5}),
            false,
            "USE NOW (EXPIRING)",
        ),
        (
            json!({"remaining_pct": 80.0, "burn_multiple": 1.0, "days_left": 2.5}),
            true,
            "THROTTLE",
        ),
        (
            json!({"remaining_pct": 80.0, "burn_multiple": 1.0, "days_left": 4.0}),
            false,
            "ON PACE",
        ),
        (
            json!({"remaining_pct": 80.0, "burn_multiple": 1.3, "days_left": null}),
            false,
            "THROTTLE",
        ),
        (
            json!({"remaining_pct": 96.0, "burn_multiple": 1.9, "days_left": null}),
            false,
            "ON PACE",
        ),
    ];
    for (fields, exhausted, expected) in classify {
        let metric = window(fields);
        assert_eq!(
            pace::classify(&metric, exhausted),
            expected,
            "classify({metric:?})"
        );
    }

    // fmt_sustain: session ids, USD, credits and percent fallbacks.
    let sustain = [
        (
            json!({"id": "five_hour", "unit": "$", "sustain_abs_day": 3.0}),
            "-",
        ),
        (
            json!({"id": "monthly", "unit": "$", "sustain_abs_day": 3.176}),
            "$3.18/day",
        ),
        (
            json!({"id": "weekly", "unit": "cr", "sustain_abs_day": 833.3}),
            "833 cr/day",
        ),
        (
            json!({"id": "weekly", "unit": "cr", "sustain_abs_day": 12345.0}),
            "12,345 cr/day",
        ),
        (
            json!({"id": "weekly", "unit": null, "sustain_abs_day": null, "sustain_pct_day": 8.3333}),
            "8.3%/day",
        ),
        (
            json!({"id": "weekly", "unit": null, "sustain_abs_day": null}),
            "-",
        ),
    ];
    for (fields, expected) in sustain {
        let text = pace::fmt_sustain(&window(fields.clone()));
        assert_eq!(text, expected, "fmt_sustain({fields})");
    }

    // is_zai_peak: weekday 01:00-04:59 in Toronto.
    for (at, expected) in [
        ("2026-12-15T01:00:00-05:00", true),
        ("2026-12-15T04:59:00-05:00", true),
        ("2026-12-15T05:00:00-05:00", false),
        ("2026-12-19T02:00:00-05:00", false),
        ("2026-12-20T02:00:00-05:00", false),
    ] {
        assert_eq!(
            pace::is_zai_peak(&toronto_local(at)),
            expected,
            "is_zai_peak({at})"
        );
    }
    assert_eq!(toronto_local("2026-12-15T01:00:00-05:00").hour(), 1);

    // _fmt_token_count / _fmt_tokens_short use Python's %g and floor division.
    let token_counts = [
        (None, None),
        (Some(0), Some("0")),
        (Some(999), Some("999")),
        (Some(1000), Some("1k")),
        (Some(1500), Some("1.5k")),
        (Some(8000), Some("8k")),
        (Some(123456), Some("123.456k")),
        (Some(200000), Some("200k")),
        (Some(999999), Some("999.999k")),
        (Some(1000000), Some("1M")),
        (Some(2000000), Some("2M")),
        (Some(1234567), Some("1234.57k")),
        (Some(1000001), Some("1000k")),
        (Some(999999999), Some("1e+06k")),
    ];
    for (value, expected) in token_counts {
        assert_eq!(
            pace::fmt_token_count(value).as_deref(),
            expected,
            "fmt_token_count({value:?})"
        );
    }
    for (value, expected) in [
        (0, "0"),
        (999, "999"),
        (1000, "1k"),
        (1234, "1k"),
        (999999, "999k"),
        (1000000, "1.0M"),
        (1500000, "1.5M"),
        (12345678, "12.3M"),
    ] {
        assert_eq!(
            pace::fmt_tokens_short(value),
            expected,
            "fmt_tokens_short({value})"
        );
    }

    // free_flash_limits_summary and parse_free_flash_limits.
    let no_limits: Option<&ai_pace_rust::types::FlashLimits> = None;
    assert_eq!(pace::free_flash_limits_summary(no_limits), None);
    assert_eq!(
        pace::free_flash_limits_summary(Some(&pace::parse_free_flash_limits(&json!({})))),
        Some("no published rate cap".to_string())
    );
    assert_eq!(
        pace::free_flash_limits_summary(Some(&pace::parse_free_flash_limits(&json!(
            {"limit": {"context": 200000, "output": 8192}}
        )))),
        Some("200k ctx / 8.192k out; no published rate cap".to_string())
    );
    assert_eq!(
        pace::free_flash_limits_summary(Some(&pace::parse_free_flash_limits(&json!(
            {"limit": {"context": 2000000, "output": 0}}
        )))),
        Some("2M ctx / 0 out; no published rate cap".to_string())
    );
    common::assert_json_eq(
        &serde_json::to_value(pace::parse_free_flash_limits(&json!({}))).expect("limits"),
        &json!({
            "context": null,
            "output": null,
            "rate_limit": null,
            "promo": "limited-time promo; daily free quota resets when the service \
                       retry window ends; no published rate cap",
        }),
    );
    common::assert_json_eq(
        &serde_json::to_value(pace::parse_free_flash_limits(&json!(
            {"limit": {"context": "x", "output": null}}
        )))
        .expect("limits"),
        &json!({
            "context": null,
            "output": null,
            "rate_limit": null,
            "promo": "limited-time promo; daily free quota resets when the service \
                       retry window ends; no published rate cap",
        }),
    );

    // _claude_token_cost weights usage by CLAUDE_TOKEN_RATES per million tokens.
    common::assert_json_eq(
        &json!(pace::claude_token_cost(
            "claude-opus-4-5",
            &json!({
                "input_tokens": 1000, "cache_read_input_tokens": 2000,
                "cache_creation_input_tokens": 3000, "output_tokens": 4000,
            }),
        )),
        &json!(0.37425),
    );
    common::assert_json_eq(
        &json!(pace::claude_token_cost(
            "haiku",
            &json!({"input_tokens": 1000000})
        )),
        &json!(1.0),
    );
    common::assert_json_eq(
        &json!(pace::claude_token_cost(
            "",
            &json!({"output_tokens": 1000000})
        )),
        &json!(15.0),
    );
    common::assert_json_eq(
        &json!(pace::claude_token_cost(
            "Sonnet-X",
            &json!({
                "input_tokens": 0, "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0, "output_tokens": 0,
            }),
        )),
        &json!(0.0),
    );

    // free_pool_summary defaults when the guard produced no quota block.
    let no_quota: FreeFlash =
        serde_json::from_value(json!({"enabled": false, "source": "buffer"})).expect("FreeFlash");
    common::assert_json_eq(
        &serde_json::to_value(pace::free_pool_summary(&no_quota, 1799539200.0))
            .expect("free_pool_summary"),
        &json!({
            "status": "BUFFER",
            "model": "opencode/deepseek-v4.1-flash-free",
            "track": "UNKNOWN",
            "limit_estimate": null,
            "remaining_tokens": null,
            "remaining_steps": null,
            "buffer_tokens_30m": 0,
            "buffer_steps_30m": 0,
            "buffer_reached": false,
            "until_iso": null,
            "resets_in": null,
            "steps_24h": 0,
            "tokens_24h": 0,
            "hits_24h": 0,
            "checked": false,
            "last_hit_iso": null,
            "reason": null,
        }),
    );

    // claude_local_pace returns None on every ineligible branch.
    let pace_window = window(json!({
        "id": "weekly", "remaining_pct": 80.0, "days_left": 2.5,
        "sustain_pct_day": 3.0, "resets_ts": 1799452800.0,
    }));
    assert_eq!(
        pace::claude_local_pace(&pace_window, &[], 1799539200.0 - 86400.0),
        None
    );
}
