//! Tests for card `term`: `terminal_size` matches Python
//! `shutil.get_terminal_size(fallback=(120, 24))`.
//!
//! Expected values were taken from the Python function itself:
//! `COLUMNS=80 LINES=30` -> (80, 30); `COLUMNS=" 80 "`, no LINES -> (80, 24);
//! `COLUMNS=abc`, `COLUMNS=0`, `COLUMNS=-5` -> (120, 24); `COLUMNS=90` only ->
//! (90, 24); `LINES=31` only -> (120, 31); no env, no TTY -> (120, 24); a TTY
//! sized 100x40 -> (100, 40); `COLUMNS=77` plus a TTY -> (77, 40).
//!
//! Tests serialize on `ENV_LOCK` because they mutate process env. The TTY
//! branch is exercised through `terminal_size_from` with a supplied ioctl
//! result, never by swapping fd 1: doing that under the test harness's output
//! capture raced and panicked inside libtest.

use ai_pace_rust::term::{ioctl_size, terminal_size, terminal_size_from};
use std::env;
use std::sync::{Mutex, MutexGuard};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

fn clear_size_env() {
    env::remove_var("COLUMNS");
    env::remove_var("LINES");
}

#[test]
fn non_tty_fallback_matches_python() {
    let _lock = env_lock();
    clear_size_env();
    assert_eq!(terminal_size_from(None), (120, 24));
}

#[test]
fn env_columns_and_lines_match_python() {
    let _lock = env_lock();
    let cases: [(&str, Option<&str>, (u16, u16)); 6] = [
        ("80", Some("30"), (80, 30)),
        (" 80 ", None, (80, 24)),
        ("abc", None, (120, 24)),
        ("0", None, (120, 24)),
        ("-5", None, (120, 24)),
        ("90", None, (90, 24)),
    ];
    for (cols, lines, expected) in cases {
        env::set_var("COLUMNS", cols);
        match lines {
            Some(value) => env::set_var("LINES", value),
            None => env::remove_var("LINES"),
        }
        assert_eq!(
            terminal_size_from(None),
            expected,
            "COLUMNS={cols:?} LINES={lines:?}"
        );
    }
    clear_size_env();
    env::set_var("LINES", "31");
    assert_eq!(terminal_size_from(None), (120, 31));
}

#[test]
fn tty_size_comes_from_ioctl() {
    let _lock = env_lock();
    clear_size_env();
    assert_eq!(terminal_size_from(Some((100, 40))), (100, 40));
}

#[test]
fn env_wins_over_ioctl_for_one_dimension() {
    let _lock = env_lock();
    clear_size_env();
    env::set_var("COLUMNS", "77");
    assert_eq!(terminal_size_from(Some((100, 40))), (77, 40));
}

#[test]
fn live_terminal_size_agrees_with_its_ioctl_result() {
    let _lock = env_lock();
    clear_size_env();
    assert_eq!(terminal_size(), terminal_size_from(ioctl_size()));
    // Under `cargo test` fd 1 is never a terminal, so this is the fallback.
    if ioctl_size().is_none() {
        assert_eq!(terminal_size(), (120, 24));
    }
}
