//! RED-first test for card `term`: `terminal_size` matches Python
//! `shutil.get_terminal_size(fallback=(120, 24))`.
//!
//! Expected values were taken from the Python function itself:
//! `COLUMNS=80 LINES=30` -> (80, 30); `COLUMNS=" 80 "`, no LINES -> (80, 24);
//! `COLUMNS=abc`, `COLUMNS=0`, `COLUMNS=-5` -> (120, 24); `COLUMNS=90` only ->
//! (90, 24); `LINES=31` only -> (120, 31); no env, no TTY -> (120, 24); a TTY
//! sized 100x40 -> (100, 40); `COLUMNS=77` plus a TTY -> (77, 40).
//!
//! Tests serialize on `ENV_LOCK` because they mutate process env, and they
//! point fd 1 at a pipe or a pty so the TTY branch is deterministic.

use ai_pace_rs::term::terminal_size;
use std::env;
use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn env_lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner())
}

/// fd 1 is redirected for the body, then restored before assertions run.
struct StdoutRedirect {
    saved: libc::c_int,
    master: Option<libc::c_int>,
}

impl StdoutRedirect {
    fn to_pipe() -> StdoutRedirect {
        let mut fds = [0 as libc::c_int; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let saved = unsafe { libc::dup(libc::STDOUT_FILENO) };
        assert!(saved >= 0);
        assert_eq!(
            unsafe { libc::dup2(fds[1], libc::STDOUT_FILENO) },
            libc::STDOUT_FILENO
        );
        unsafe {
            libc::close(fds[0]);
            libc::close(fds[1]);
        }
        StdoutRedirect { saved, master: None }
    }

    fn to_pty(rows: u16, cols: u16) -> StdoutRedirect {
        let mut master: libc::c_int = 0;
        let mut slave: libc::c_int = 0;
        let mut winsize = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let res = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &mut winsize,
            )
        };
        assert_eq!(res, 0, "openpty failed");
        let saved = unsafe { libc::dup(libc::STDOUT_FILENO) };
        assert!(saved >= 0);
        assert_eq!(
            unsafe { libc::dup2(slave, libc::STDOUT_FILENO) },
            libc::STDOUT_FILENO
        );
        unsafe { libc::close(slave) };
        StdoutRedirect { saved, master: Some(master) }
    }
}

impl Drop for StdoutRedirect {
    fn drop(&mut self) {
        unsafe {
            libc::dup2(self.saved, libc::STDOUT_FILENO);
            libc::close(self.saved);
            if let Some(master) = self.master {
                libc::close(master);
            }
        }
    }
}

fn with_stdio<T>(redirect: StdoutRedirect, body: impl FnOnce() -> T) -> T {
    let result = body();
    drop(redirect);
    result
}

#[test]
fn non_tty_fallback_matches_python() {
    let _lock = env_lock();
    env::remove_var("COLUMNS");
    env::remove_var("LINES");

    let size = with_stdio(StdoutRedirect::to_pipe(), terminal_size);

    assert_eq!(size, (120, 24));
}

#[test]
fn env_columns_and_lines_match_python() {
    let _lock = env_lock();
    let cases: &[(Option<&str>, Option<&str>, (u16, u16))] = &[
        (Some("80"), Some("30"), (80, 30)),
        (Some(" 80 "), None, (80, 24)),
        (Some("abc"), Some("0"), (120, 24)),
        (Some("-5"), None, (120, 24)),
        (Some("+90"), None, (90, 24)),
        (None, Some("31"), (120, 31)),
    ];

    for (columns, lines, expected) in cases {
        match columns {
            Some(value) => env::set_var("COLUMNS", value),
            None => env::remove_var("COLUMNS"),
        }
        match lines {
            Some(value) => env::set_var("LINES", value),
            None => env::remove_var("LINES"),
        }

        let size = with_stdio(StdoutRedirect::to_pipe(), terminal_size);

        assert_eq!(
            &size, expected,
            "COLUMNS={columns:?} LINES={lines:?}"
        );
    }

    env::remove_var("COLUMNS");
    env::remove_var("LINES");
}

#[test]
fn tty_size_comes_from_ioctl() {
    let _lock = env_lock();
    env::remove_var("COLUMNS");
    env::remove_var("LINES");

    let size = with_stdio(StdoutRedirect::to_pty(40, 100), terminal_size);

    assert_eq!(size, (100, 40));
}

#[test]
fn env_wins_over_ioctl_for_one_dimension() {
    let _lock = env_lock();
    env::remove_var("LINES");
    env::set_var("COLUMNS", "77");

    let size = with_stdio(StdoutRedirect::to_pty(40, 100), terminal_size);

    env::remove_var("COLUMNS");

    assert_eq!(size, (77, 40));
}
