//! RED-first test for card `watch-loop`: the repaint loop writes Python's
//! frame bytes and returns 130 on interrupt.
//!
//! `watch_dashboard` reads `COLUMNS`, `LINES`, `NO_COLOR` and the shared
//! `INTERRUPTED` flag, all process-global, so every test takes one mutex.

use ai_pace_rust::watch::{watch_dashboard, INTERRUPTED};
use std::env;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

const ALT_ON: &str = "\x1b[?1049h";
const ALT_OFF: &str = "\x1b[?1049l";
const CLEAR: &str = "\x1b[H\x1b[2J";
const BASE: &str = "\x1b[38;2;230;237;243m";
const RESET: &str = "\x1b[0m";

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    let guard = ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    INTERRUPTED.store(false, Ordering::SeqCst);
    env::remove_var("COLUMNS");
    env::remove_var("LINES");
    env::remove_var("NO_COLOR");
    env::remove_var("AI_PACE_WATCH_ALT_SCREEN");
    guard
}

/// A frame source that always returns the same text.
fn fixed_frame(text: &'static str) -> impl FnMut() -> Result<String, String> {
    move || Ok(text.to_string())
}

/// A sleep that stops the loop after `frames` ticks, like a Ctrl-C landing
/// between frames.
fn stop_after(frames: usize) -> impl FnMut(f64) {
    let mut ticks = 0usize;
    move |_| {
        ticks += 1;
        if ticks == frames {
            INTERRUPTED.store(true, Ordering::SeqCst);
        }
    }
}

#[test]
fn non_tty_writes_one_frame_per_tick() {
    let _guard = lock_env();
    let mut out: Vec<u8> = Vec::new();
    let mut render = fixed_frame("frame");
    let mut sleep = stop_after(2);
    let code = watch_dashboard(&mut render, 1.0, true, &mut out, &mut sleep, false, true);
    assert_eq!(String::from_utf8(out).unwrap(), "frame\nframe\n");
    assert_eq!(code, 130);
}

#[test]
fn tty_alt_screen_wraps_and_fills_one_row_short() {
    let _guard = lock_env();
    env::set_var("NO_COLOR", "1");
    env::set_var("COLUMNS", "40");
    env::set_var("LINES", "4");
    let mut out: Vec<u8> = Vec::new();
    let mut render = fixed_frame("x");
    let mut sleep = stop_after(2);
    let code = watch_dashboard(&mut render, 1.0, true, &mut out, &mut sleep, true, true);
    let text = String::from_utf8(out).unwrap();
    // One frame is the clear sequence, the frame line, and two blank fills,
    // because Python fills to rows - 1 = 3 rows and appends the newline.
    let frame = format!("{CLEAR}x\n\n\n");
    assert_eq!(text, format!("{ALT_ON}{frame}{frame}{ALT_OFF}"));
    assert_eq!(code, 130);
}

#[test]
fn no_alt_screen_when_disabled() {
    let _guard = lock_env();
    env::set_var("NO_COLOR", "1");
    env::set_var("COLUMNS", "40");
    env::set_var("LINES", "2");
    let mut out: Vec<u8> = Vec::new();
    let mut render = fixed_frame("x");
    let mut sleep = stop_after(1);
    let code = watch_dashboard(&mut render, 1.0, true, &mut out, &mut sleep, true, false);
    assert_eq!(String::from_utf8(out).unwrap(), format!("{CLEAR}x\n"));
    assert_eq!(code, 130);
}

#[test]
fn error_frame_uses_the_python_wording_and_keeps_looping() {
    let _guard = lock_env();
    let mut renders = 0usize;
    let mut render = || {
        renders += 1;
        Err::<String, String>("boom".to_string())
    };
    let mut out: Vec<u8> = Vec::new();
    let mut sleep = stop_after(2);
    let code = watch_dashboard(&mut render, 1.0, true, &mut out, &mut sleep, false, true);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "! Refresh failed: boom\n! Refresh failed: boom\n"
    );
    assert_eq!(renders, 2);
    assert_eq!(code, 130);
}

#[test]
fn color_mode_pads_every_line_to_the_terminal_width() {
    let _guard = lock_env();
    env::set_var("COLUMNS", "10");
    env::set_var("LINES", "2");
    // A frame line that is already background-painted keeps exactly one pair
    // of colour codes, like Python's `paint_background_line`.
    let mut out: Vec<u8> = Vec::new();
    let mut render = fixed_frame("plain");
    let mut sleep = stop_after(1);
    let code = watch_dashboard(&mut render, 1.0, false, &mut out, &mut sleep, true, false);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("{CLEAR}{BASE}plain     {RESET}\n")
    );
    assert_eq!(code, 130);
}

#[test]
fn already_painted_lines_are_not_wrapped_twice() {
    let _guard = lock_env();
    env::set_var("COLUMNS", "8");
    env::set_var("LINES", "2");
    let mut out: Vec<u8> = Vec::new();
    let mut render = fixed_frame("\x1b[38;2;230;237;243mhi\x1b[0m");
    let mut sleep = stop_after(1);
    let code = watch_dashboard(&mut render, 1.0, false, &mut out, &mut sleep, true, false);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("{CLEAR}{BASE}hi      {RESET}\n")
    );
    assert_eq!(code, 130);
}

#[test]
fn interrupt_before_the_first_frame_exits_130_without_output() {
    let _guard = lock_env();
    INTERRUPTED.store(true, Ordering::SeqCst);
    let mut out: Vec<u8> = Vec::new();
    let mut rendered = false;
    let mut render = || {
        rendered = true;
        Ok("never".to_string())
    };
    let mut sleep = |_| {};
    let code = watch_dashboard(&mut render, 1.0, true, &mut out, &mut sleep, true, true);
    assert_eq!(String::from_utf8(out).unwrap(), "");
    assert!(!rendered);
    assert_eq!(code, 130);
}

#[test]
fn reload_hook_restores_the_alternate_screen_and_execs_the_new_argv() {
    use ai_pace_rust::watch::{watch_dashboard_with_hooks, WatchHooks};
    use std::ffi::OsString;

    let _guard = lock_env();
    env::set_var("NO_COLOR", "1");
    env::set_var("COLUMNS", "40");
    env::set_var("LINES", "2");
    let mut out: Vec<u8> = Vec::new();
    let mut render = fixed_frame("x");
    let mut polls = 0usize;
    let mut poll = || {
        polls += 1;
        if polls == 1 {
            Some(vec![
                OsString::from("/tmp/new/ai-pace-rust"),
                OsString::from("--watch"),
                OsString::from("1"),
            ])
        } else {
            None
        }
    };
    let mut seen: Option<Vec<OsString>> = None;
    let mut execv = |argv: &[OsString]| {
        seen = Some(argv.to_vec());
        1
    };
    let mut sleep = stop_after(2);
    let mut hooks = WatchHooks {
        poll_reload: Some(&mut poll),
        execv: Some(&mut execv),
    };
    let code = watch_dashboard_with_hooks(
        &mut render,
        1.0,
        true,
        &mut out,
        &mut sleep,
        true,
        true,
        &mut hooks,
    );
    assert_eq!(code, 130);
    assert_eq!(
        seen.unwrap(),
        vec![
            OsString::from("/tmp/new/ai-pace-rust"),
            OsString::from("--watch"),
            OsString::from("1"),
        ]
    );
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.starts_with(ALT_ON),
        "alt screen did not open: {text:?}"
    );
    let off = text.find(ALT_OFF).expect("alt screen was never restored");
    let clear = text.find(CLEAR).expect("no frame was painted");
    assert!(off < clear, "exit alt screen must precede the next frame");
    assert!(
        text.contains("Reload failed: exec returned 1"),
        "failed exec must not vanish silently: {text:?}"
    );
}

#[test]
fn no_reload_hook_keeps_the_plain_loop() {
    use ai_pace_rust::watch::{watch_dashboard_with_hooks, WatchHooks};

    let _guard = lock_env();
    let mut out: Vec<u8> = Vec::new();
    let mut render = fixed_frame("frame");
    let mut sleep = stop_after(2);
    let mut hooks = WatchHooks::default();
    let code = watch_dashboard_with_hooks(
        &mut render,
        1.0,
        true,
        &mut out,
        &mut sleep,
        false,
        true,
        &mut hooks,
    );
    assert_eq!(String::from_utf8(out).unwrap(), "frame\nframe\n");
    assert_eq!(code, 130);
}
