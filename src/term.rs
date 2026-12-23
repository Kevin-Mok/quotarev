//! owned by card term
//!
//! Port of Python `terminal_size`:
//!
//! ```python
//! def terminal_size():
//!     try:
//!         size = shutil.get_terminal_size(fallback=(120, 24))
//!         return max(int(size.columns), 1), max(int(size.lines), 1)
//!     except Exception:  # noqa: BLE001
//!         return 120, 24
//! ```
//!
//! `shutil.get_terminal_size` reads `COLUMNS` and `LINES` first (positive
//! integers only), queries `TIOCGWINSZ` on fd 1 when either dimension is still
//! unknown, then falls back to `(120, 24)` per dimension when the ioctl yields
//! zero or fails.

/// Fallback Python passes to `shutil.get_terminal_size`.
const FALLBACK: (i64, i64) = (120, 24);

/// Python `int(value)` for the environment values `shutil` reads: surrounding
/// whitespace and an optional `+`/`-` sign are accepted, nothing else is.
/// Returns `None` where Python raises `ValueError`, which the caller turns into
/// dimension `0` exactly as `shutil` does.
fn python_int(value: &str) -> Option<i64> {
    let trimmed = value.trim_matches(|c: char| c.is_whitespace());
    if trimmed.is_empty() {
        return None;
    }
    let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let sign = if trimmed.starts_with('-') { -1 } else { 1 };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let magnitude: i64 = digits.parse().ok()?;
    magnitude.checked_mul(sign)
}

/// One `shutil` dimension: `int(os.environ[name])` or `0` when unset or invalid.
fn env_dimension(name: &str) -> i64 {
    match std::env::var_os(name) {
        Some(raw) => raw.to_str().and_then(python_int).unwrap_or(0),
        None => 0,
    }
}

/// `os.get_terminal_size()` on fd 1: `(columns, lines)`, or `None` when stdout
/// is not a terminal (Python raises `OSError`/`ValueError` there).
/// `TIOCGWINSZ` on fd 1, `None` when stdout is not a terminal.
pub fn ioctl_size() -> Option<(u16, u16)> {
    // SAFETY: `winsize` is a plain C struct; TIOCGWINSZ only writes into it.
    let mut winsize: libc::winsize = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut winsize) };
    if result == 0 {
        Some((winsize.ws_col, winsize.ws_row))
    } else {
        None
    }
}

/// Python `terminal_size()`: `(columns, lines)`, each at least 1.
pub fn terminal_size() -> (u16, u16) {
    terminal_size_from(ioctl_size())
}

/// The Python `terminal_size()` decision for a given ioctl result: the
/// environment first, then the ioctl pair, then `(120, 24)` per dimension.
pub fn terminal_size_from(ioctl_size: Option<(u16, u16)>) -> (u16, u16) {
    let mut columns = env_dimension("COLUMNS");
    let mut lines = env_dimension("LINES");

    if columns <= 0 || lines <= 0 {
        let (ioctl_columns, ioctl_lines) = ioctl_size.unwrap_or((0, 0));
        if columns <= 0 {
            columns = if ioctl_columns > 0 {
                i64::from(ioctl_columns)
            } else {
                FALLBACK.0
            };
        }
        if lines <= 0 {
            lines = if ioctl_lines > 0 {
                i64::from(ioctl_lines)
            } else {
                FALLBACK.1
            };
        }
    }

    // Python clamps with `max(int(...), 1)` and returns unbounded ints; the
    // card's signature is `(u16, u16)`, so large values saturate.
    let clamp = |value: i64| -> u16 { value.clamp(1, i64::from(u16::MAX)) as u16 };
    (clamp(columns), clamp(lines))
}
