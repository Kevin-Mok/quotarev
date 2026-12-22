//! The watch repaint loop, ported from `watch_dashboard`,
//! `paint_background_line` and `terminal_size` in
//! `dot_local/bin/executable_ai-pace`.
//!
//! Python re-execs itself when the script file changes; a compiled binary has
//! no script to reload, so that branch is dropped along with its warning line.
//! Everything else matches: the alternate-screen toggles, the clear sequence,
//! the fill to one row short of the screen, the error wording, and exit code
//! 130 on interrupt.
//! owned by card watch-loop

use crate::width::dwidth;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set by the SIGINT handler that card `wire` installs. The loop polls it
/// between frames and returns 130, the exit code Python's `KeyboardInterrupt`
/// path returns.
pub static INTERRUPTED: AtomicBool = AtomicBool::new(false);

const TERMINAL_BASE: &str = "\x1b[38;2;230;237;243m";
const TERMINAL_RESET: &str = "\x1b[0m";
const ALT_SCREEN_ON: &str = "\x1b[?1049h";
const ALT_SCREEN_OFF: &str = "\x1b[?1049l";
const CLEAR_SCREEN: &str = "\x1b[H\x1b[2J";

/// Python's `shutil.get_terminal_size(fallback=(120, 24))` fallback.
const FALLBACK_SIZE: (i64, i64) = (120, 24);

/// Repaint `render_once` every `interval` seconds until `INTERRUPTED` is set.
///
/// Mirrors Python `watch_dashboard` with `check_reload=None`: the frame is
/// rendered, then the screen is cleared, padded and written. A failing
/// `render_once` becomes an error frame and the loop keeps going. Returns 130
/// when interrupted, 0 otherwise.
pub fn watch_dashboard(
    render_once: &mut dyn FnMut() -> Result<String, String>,
    interval: f64,
    plain: bool,
    out: &mut dyn Write,
    sleep: &mut dyn FnMut(f64),
    is_tty: bool,
    alt_screen: bool,
) -> u32 {
    if interrupted() {
        return 130;
    }
    let use_color = !plain && std::env::var_os("NO_COLOR").is_none();
    let glyph = if plain { "!" } else { "\u{26A0}\u{FE0F}" };
    let mut entered = false;
    if is_tty && alt_screen {
        let _ = out.write_all(ALT_SCREEN_ON.as_bytes());
        let _ = out.flush();
        entered = true;
    }
    loop {
        let body = match render_once() {
            Ok(frame) => frame.trim_end_matches('\n').to_owned(),
            Err(err) => format!("{glyph} Refresh failed: {err}"),
        };
        let mut lines: Vec<String> = body.split('\n').map(str::to_owned).collect();
        if is_tty {
            let _ = out.write_all(CLEAR_SCREEN.as_bytes());
            let (columns, rows) = terminal_size();
            let mut blank = String::new();
            if use_color {
                lines = lines
                    .iter()
                    .map(|line| paint_background_line(line, columns))
                    .collect();
                blank = format!(
                    "{TERMINAL_BASE}{}{TERMINAL_RESET}",
                    " ".repeat(usize::from(columns))
                );
            }
            // Fill to one row short of the screen: the trailing newline lands
            // on the last row, so the header never scrolls away.
            while lines.len() < usize::from(rows).saturating_sub(1) {
                lines.push(blank.clone());
            }
        }
        let _ = out.write_all(format!("{}\n", lines.join("\n")).as_bytes());
        let _ = out.flush();
        sleep(interval);
        if interrupted() {
            break;
        }
    }
    if entered {
        let _ = out.write_all(ALT_SCREEN_OFF.as_bytes());
        let _ = out.flush();
    }
    130
}

fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

/// Pad a frame line to `width` visible cells with the terminal background,
/// exactly like Python `paint_background_line`: a line already wrapped in the
/// background colour keeps its single pair of escape codes.
fn paint_background_line(line: &str, width: u16) -> String {
    let visible = dwidth(&strip_ansi(line));
    let padding = " ".repeat(usize::from(width).saturating_sub(visible));
    if line.starts_with(TERMINAL_BASE) && line.ends_with(TERMINAL_RESET) {
        let mut painted = line[..line.len() - TERMINAL_RESET.len()].to_owned();
        painted.push_str(&padding);
        painted.push_str(TERMINAL_RESET);
        painted
    } else {
        format!("{TERMINAL_BASE}{line}{padding}{TERMINAL_RESET}")
    }
}

/// Remove the SGR sequences Python's `ANSI_RE` matches: `\x1b\[[0-9;]*m`.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            let mut rest = chars.clone();
            rest.next(); // the '['
            let mut matched = false;
            for next in rest.by_ref() {
                if next == 'm' {
                    matched = true;
                    break;
                }
                if !(next.is_ascii_digit() || next == ';') {
                    break;
                }
            }
            if matched {
                chars = rest;
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// Python `terminal_size`: `COLUMNS` and `LINES` win when both are positive,
/// then the stdout window size, then 120x24. Each value is floored at 1.
///
/// Card `term` owns the public `terminal_size`; this card cannot edit
/// `src/term.rs`, so the port lives here until the two are merged.
fn terminal_size() -> (u16, u16) {
    let from_env = match (
        std::env::var("COLUMNS").ok().and_then(|raw| python_int(&raw)),
        std::env::var("LINES").ok().and_then(|raw| python_int(&raw)),
    ) {
        (Some(columns), Some(lines)) if columns > 0 && lines > 0 => Some((columns, lines)),
        _ => None,
    };
    let size = from_env
        .or_else(terminal_size_from_ioctl)
        .unwrap_or(FALLBACK_SIZE);
    (clamp_cells(size.0), clamp_cells(size.1))
}

fn clamp_cells(value: i64) -> u16 {
    value.clamp(1, i64::from(u16::MAX)) as u16
}

/// Python `os.get_terminal_size()`: the stdout window, or `None` when stdout
/// is not a terminal or reports a zero dimension.
fn terminal_size_from_ioctl() -> Option<(i64, i64)> {
    #[repr(C)]
    struct Winsize {
        ws_row: u16,
        ws_col: u16,
        ws_xpixel: u16,
        ws_ypixel: u16,
    }
    let mut window = Winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ only writes into the `Winsize` we pass by pointer.
    let result = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut window) };
    if result != 0 || window.ws_col == 0 || window.ws_row == 0 {
        return None;
    }
    Some((i64::from(window.ws_col), i64::from(window.ws_row)))
}

/// Python `int(text)` for the ASCII case: surrounding whitespace, an optional
/// sign and single underscores between digits. Anything else is `None`.
fn python_int(text: &str) -> Option<i64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (sign, digits) = match trimmed.strip_prefix('+') {
        Some(rest) => (1i64, rest),
        None => match trimmed.strip_prefix('-') {
            Some(rest) => (-1i64, rest),
            None => (1i64, trimmed),
        },
    };
    let mut value: i64 = 0;
    let mut seen_digit = false;
    let mut prev_underscore = false;
    for ch in digits.chars() {
        match ch.to_digit(10) {
            Some(digit) => {
                value = value.checked_mul(10)?.checked_add(i64::from(digit))?;
                seen_digit = true;
                prev_underscore = false;
            }
            None if ch == '_' && seen_digit && !prev_underscore => prev_underscore = true,
            None => return None,
        }
    }
    if !seen_digit || prev_underscore {
        return None;
    }
    Some(sign * value)
}
