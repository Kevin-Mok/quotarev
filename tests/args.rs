//! RED-first test for card `args`: the flag parser accepts and rejects exactly
//! what Python argparse does, with argparse's message shapes.
//!
//! Messages were copied from `python3 dot_local/bin/executable_ai-pace` runs on
//! 2026-12-22: `--watch 0`, `--watch abc`, `--mobile --wide`, `--watch --once`,
//! `--bogus`, `--model` with no value. Every case below asserts those shapes.

use ai_pace_rust::args::{help, parse, ArgError, Args, DEFAULT_WATCH_SECONDS};
use std::env;
use std::path::PathBuf;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn argv(tokens: &[&str]) -> Vec<String> {
    tokens.iter().map(|token| token.to_string()).collect()
}

fn parsed(tokens: &[&str]) -> Args {
    match parse(&argv(tokens)) {
        Ok(args) => args,
        Err(err) => panic!("expected a successful parse of {tokens:?}, got {err}"),
    }
}

fn error(tokens: &[&str]) -> ArgError {
    match parse(&argv(tokens)) {
        Ok(args) => panic!("expected {tokens:?} to be rejected, parsed {args:?}"),
        Err(err) => err,
    }
}

#[test]
fn every_flag_sets_its_field() {
    assert!(parsed(&["--json"]).json);
    assert!(parsed(&["--quiet"]).quiet);
    assert!(parsed(&["--sync-if-due"]).sync_if_due);
    assert!(parsed(&["--route-opencode"]).route_opencode);
    assert!(parsed(&["--context"]).context);
    assert!(parsed(&["--once"]).once);
    assert!(parsed(&["--details"]).details);
    assert!(parsed(&["--debug"]).debug);
    assert!(parsed(&["--plain"]).plain);
    assert!(parsed(&["--mobile"]).mobile);
    assert!(parsed(&["--wide"]).wide);
    assert!(parsed(&["--apply"]).apply);
    assert!(parsed(&["--yes"]).yes);
    assert!(parsed(&["--history"]).history);
    assert!(parsed(&["--revert"]).revert);

    let args = parsed(&["--for", "claude"]);
    assert_eq!(args.harness.as_deref(), Some("claude"));
    let args = parsed(&["--model", "editor"]);
    assert_eq!(args.model_role.as_deref(), Some("editor"));
    let args = parsed(&["--command", "editor"]);
    assert_eq!(args.command_role.as_deref(), Some("editor"));
    let args = parsed(&["--at", "2026-01-06T14:00"]);
    assert_eq!(args.at.as_deref(), Some("2026-01-06T14:00"));

    let args = parsed(&["--watch", "2.5"]);
    assert_eq!(args.watch, Some(2.5));

    let args = parsed(&["--once", "--plain", "--wide"]);
    assert!(args.once && args.plain && args.wide);
}

#[test]
fn model_bench_alias_matches_the_long_flag() {
    assert!(parsed(&["--model-bench"]).model_bench);
    assert!(parsed(&["--kimi-bench"]).model_bench);
    assert_eq!(parsed(&["--model-bench"]), parsed(&["--kimi-bench"]));
}

#[test]
fn bare_optional_values_use_pythons_constants() {
    let args = parsed(&["--watch"]);
    assert_eq!(args.watch, Some(DEFAULT_WATCH_SECONDS));
    assert_eq!(DEFAULT_WATCH_SECONDS, 1.0);

    let _guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let home = PathBuf::from("/tmp/args-test-home");
    env::set_var("AI_PACE_RUST_HOME", &home);
    let args = parsed(&["--export-history"]);
    env::remove_var("AI_PACE_RUST_HOME");

    assert_eq!(
        args.export_history,
        Some(home.join(".local/state/ai-pace/usage-history.json"))
    );
}

#[test]
fn explicit_values_use_equals_or_the_next_token() {
    let args = parsed(&["--export-history=/tmp/args/ledger.json"]);
    assert_eq!(
        args.export_history,
        Some(PathBuf::from("/tmp/args/ledger.json"))
    );
    let args = parsed(&["--export-history", "/tmp/args/ledger.json"]);
    assert_eq!(
        args.export_history,
        Some(PathBuf::from("/tmp/args/ledger.json"))
    );
    let args = parsed(&["--watch=3"]);
    assert_eq!(args.watch, Some(3.0));
    let args = parsed(&["--at=2026-01-06T14:00"]);
    assert_eq!(args.at.as_deref(), Some("2026-01-06T14:00"));
}

#[test]
fn watch_conflicts_and_positive_seconds_match_argparse() {
    let err = error(&["--watch", "--once"]);
    assert_eq!(err.message, "--watch and --once cannot be combined");

    let err = error(&["--watch", "0"]);
    assert_eq!(err.message, "argument --watch: must be greater than 0");

    let err = error(&["--watch", "-1"]);
    assert_eq!(err.message, "argument --watch: must be greater than 0");

    let err = error(&["--watch", "abc"]);
    assert_eq!(err.message, "argument --watch: must be a number");
}

#[test]
fn mobile_and_wide_conflict_matches_argparse() {
    let err = error(&["--mobile", "--wide"]);
    assert_eq!(err.message, "--mobile and --wide cannot be combined");
}

#[test]
fn missing_values_and_unknown_flags_match_argparse() {
    let err = error(&["--model"]);
    assert_eq!(err.message, "argument --model: expected one argument");

    let err = error(&["--for"]);
    assert_eq!(err.message, "argument --for: expected one argument");

    let err = error(&["--bogus"]);
    assert_eq!(err.message, "unrecognized arguments: --bogus");

    // argparse would abbreviate `--js` to `--json`; the Rust parser does not.
    let err = error(&["--js"]);
    assert_eq!(err.message, "unrecognized arguments: --js");

    let err = error(&["positional"]);
    assert_eq!(err.message, "unrecognized arguments: positional");
}

#[test]
fn error_text_starts_with_the_program_and_error_tag() {
    let err = error(&["--bogus"]);
    assert_eq!(
        err.report(),
        format!(
            "{}\nai-pace-rust: error: {}\n",
            ai_pace_rust::args::USAGE,
            err.message
        )
    );
    assert_eq!(
        err.to_string(),
        "ai-pace-rust: error: unrecognized arguments: --bogus"
    );
}

#[test]
fn watch_accepts_python_float_forms() {
    // Python's float() accepts surrounding whitespace, exponents, inf and nan,
    // and single underscores between digits.
    assert_eq!(parsed(&["--watch", "  2  "]).watch, Some(2.0));
    assert_eq!(parsed(&["--watch", "1e3"]).watch, Some(1000.0));
    assert_eq!(parsed(&["--watch", "1_0"]).watch, Some(10.0));
    assert_eq!(parsed(&["--watch", "1_0.5_5"]).watch, Some(10.55));
    assert!(parsed(&["--watch", "nan"]).watch.unwrap().is_nan());
    assert_eq!(parsed(&["--watch", "inf"]).watch, Some(f64::INFINITY));

    let err = error(&["--watch", "1__0"]);
    assert_eq!(err.message, "argument --watch: must be a number");
    let err = error(&["--watch", "1_"]);
    assert_eq!(err.message, "argument --watch: must be a number");
}

#[test]
fn watch_needs_a_dashboard_run() {
    let err = error(&["--watch", "--json"]);
    assert_eq!(err.message, "--watch only applies to the dashboard");

    let err = error(&["--watch", "--context"]);
    assert_eq!(err.message, "--watch only applies to the dashboard");
}

#[test]
fn boolean_flags_reject_explicit_values() {
    let err = error(&["--json=1"]);
    assert_eq!(
        err.message,
        "argument --json: ignored explicit argument '1'"
    );

    let err = error(&["--plain=yes"]);
    assert_eq!(
        err.message,
        "argument --plain: ignored explicit argument 'yes'"
    );
}

#[test]
fn help_lists_every_flag_with_the_one_second_default() {
    let text = help();
    for flag in [
        "--json",
        "--quiet",
        "--model-bench",
        "--kimi-bench",
        "--sync-if-due",
        "--context",
        "--for <harness>",
        "--model <role>",
        "--command <role>",
        "--watch [SECONDS]",
        "--once",
        "--details",
        "--mobile",
        "--wide",
        "--plain",
        "--debug",
        "--apply",
        "--history",
        "--revert",
        "--export-history [path]",
        "--at",
    ] {
        assert!(text.contains(flag), "help() is missing {flag}:\n{text}");
    }
    assert!(
        text.contains("default 1s"),
        "help() must describe the 1s watch default:\n{text}"
    );
    assert!(
        !text.contains("default 5s"),
        "help() keeps Python's 5s default"
    );
    assert!(
        !text.contains("default 5 seconds"),
        "help() keeps Python's 5s default"
    );
    assert!(text.contains("ai-pace-rust --watch"));
    assert!(
        !text.contains("ai-pace --"),
        "help() still names the Python binary"
    );
}
