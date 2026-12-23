//! The watch repaint loop, ported from `watch_dashboard` in
//! `dot_local/bin/executable_ai-pace`. Frame padding and terminal sizing come
//! from `crate::render::paint_background_line` and `crate::term::terminal_size`.
//!
//! Python re-execs itself when the script file changes; a compiled binary has
//! no script to reload, so that branch is dropped along with its warning line.
//! Everything else matches: the alternate-screen toggles, the clear sequence,
//! the fill to one row short of the screen, the error wording, and exit code
//! 130 on interrupt.
//! owned by card watch-loop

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
            let (columns, rows) = crate::term::terminal_size();
            let mut blank = String::new();
            if use_color {
                lines = lines
                    .iter()
                    .map(|line| crate::render::paint_background_line(line, usize::from(columns)))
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
    if interrupted() {
        130
    } else {
        0
    }
}

fn interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}
