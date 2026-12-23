//! Phone-width card renderer, ported from `wrap_text`, `wrap_tokens` and
//! `render_mobile` in `dot_local/bin/executable_ai-pace`.
//!
//! The module is self-contained on purpose: the shard table let the port land
//! before `render-table` and `build`, so the lane helpers and the `--details`
//! block are private copies of the Python helpers. They reproduce the Python
//! text byte for byte, including the cases where the wide table falls back to
//! the mobile renderer. The `--debug` model-bench block is `render_kimi`, owned
//! by `src/bench.rs`, and is wired up by the card that ports the bench.
//!
//! Card `split-mobile` turned this into a module directory: `wrap` holds the
//! word wrapping, `cards` the row assembly and card helpers.

mod cards;
mod wrap;

pub use wrap::{wrap_text, wrap_tokens};

use cards::{
    allowance_text, asc, assemble_rows, detail_lines, icon, lane_daily_allowance, lane_use_now,
    pace_advice, pace_text, paint, reset_display, status_color, status_glyph, status_text,
    Assembled, LaneRef, window_budget, window_pace_text,
};

use crate::types::State;
use crate::width::dwidth;

/// Fixed truecolor palette, so a wallpaper theme can never repaint a dashboard.
const TERMINAL_BASE: &str = "\x1b[38;2;230;237;243m";
const TERMINAL_RESET: &str = "\x1b[0m";

const DASH: &str = "\u{2014}";
const BULLET: &str = " \u{b7} ";

/// Python `str.isalnum` / `_` — the `\w` class used by `\b`.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Case-insensitive fixed needle match at `start`.
fn starts_with_ci(chars: &[char], start: usize, needle: &str) -> bool {
    let needle: Vec<char> = needle.chars().collect();
    if start + needle.len() > chars.len() {
        return false;
    }
    chars[start..start + needle.len()]
        .iter()
        .zip(needle.iter())
        .all(|(actual, expected)| actual.eq_ignore_ascii_case(expected))
}

/// Case-sensitive fixed needle match at `start`.
fn starts_with(chars: &[char], start: usize, needle: &str) -> bool {
    let needle: Vec<char> = needle.chars().collect();
    if start + needle.len() > chars.len() {
        return false;
    }
    chars[start..start + needle.len()] == needle[..]
}

/// `[-\s]+`: consume one or more hyphens or whitespace, returning the end.
fn skip_separator(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start;
    while index < chars.len() && (chars[index] == '-' || chars[index].is_whitespace()) {
        index += 1;
    }
    if index > start {
        Some(index)
    } else {
        None
    }
}

/// `\s+` only.
fn skip_whitespace(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    if index > start {
        Some(index)
    } else {
        None
    }
}

/// `deepseek[-\s]+v4.1[-\s]+flash(?:[-\s]+1214)?`, matched at `start`.
fn match_ds_v41_flash(chars: &[char], start: usize) -> Option<usize> {
    if !starts_with_ci(chars, start, "deepseek") {
        return None;
    }
    let mut index = skip_separator(chars, start + "deepseek".len())?;
    if !starts_with_ci(chars, index, "v4.1") {
        return None;
    }
    index = skip_separator(chars, index + "v4.1".len())?;
    if !starts_with_ci(chars, index, "flash") {
        return None;
    }
    index += "flash".len();
    if let Some(sep_end) = skip_separator(chars, index) {
        if starts_with_ci(chars, sep_end, "1214") {
            return Some(sep_end + "1214".len());
        }
    }
    Some(index)
}

/// `deepseek[-\s]+flash(?:\s+1214)?`, matched at `start`.
fn match_ds_flash(chars: &[char], start: usize) -> Option<usize> {
    if !starts_with_ci(chars, start, "deepseek") {
        return None;
    }
    let mut index = skip_separator(chars, start + "deepseek".len())?;
    if !starts_with_ci(chars, index, "flash") {
        return None;
    }
    index += "flash".len();
    if let Some(space_end) = skip_whitespace(chars, index) {
        if starts_with_ci(chars, space_end, "1214") {
            return Some(space_end + "1214".len());
        }
    }
    Some(index)
}

/// `flash(?:[-\s]+1214)?`, matched at `start`.
fn match_flash(chars: &[char], start: usize) -> Option<usize> {
    if !starts_with_ci(chars, start, "flash") {
        return None;
    }
    let index = start + "flash".len();
    if let Some(sep_end) = skip_separator(chars, index) {
        if starts_with_ci(chars, sep_end, "1214") {
            return Some(sep_end + "1214".len());
        }
    }
    Some(index)
}

/// Applies one replacement pass, mirroring `re.sub` left-to-right scanning.
fn replace_pass<F>(chars: &[char], mut matcher: F, replacement: &str) -> Vec<char>
where
    F: FnMut(&[char], usize) -> Option<usize>,
{
    let mut out = Vec::with_capacity(chars.len());
    let mut index = 0;
    while index < chars.len() {
        match matcher(chars, index) {
            Some(end) => {
                out.extend(replacement.chars());
                index = end;
            }
            None => {
                out.push(chars[index]);
                index += 1;
            }
        }
    }
    out
}

/// Python `abbrev_ds`: name DeepSeek V4.1 Flash 1214 `ds-1214` in display text.
pub fn abbrev_ds(text: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    chars = replace_pass(&chars, match_ds_v41_flash, "ds-1214");
    chars = replace_pass(&chars, match_ds_flash, "ds-1214");
    chars = replace_pass(&chars, match_flash, "ds-1214");
    chars = replace_pass(
        &chars,
        |input, start| {
            if starts_with_ci(input, start, "deepseek") {
                Some(start + "deepseek".len())
            } else {
                None
            }
        },
        "ds",
    );
    let mut index = 0;
    let mut out = Vec::with_capacity(chars.len());
    while index < chars.len() {
        let word_boundary = index == 0 || !is_word_char(chars[index - 1]);
        let mut matched = false;
        if word_boundary && starts_with(&chars, index, "ds-1214-") {
            let tail_start = index + "ds-1214-".len();
            for suffix in ["free", "eco"] {
                if starts_with(&chars, tail_start, suffix) {
                    let end = tail_start + suffix.len();
                    if end == chars.len() || !is_word_char(chars[end]) {
                        out.extend(format!("1214-{suffix}").chars());
                        index = end;
                        matched = true;
                        break;
                    }
                }
            }
        }
        if matched {
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    chars = out;
    let mut index = 0;
    let mut out = Vec::with_capacity(chars.len());
    while index < chars.len() {
        let word_boundary = index == 0 || !is_word_char(chars[index - 1]);
        if word_boundary && starts_with(&chars, index, "gemini-helium-") {
            let letters_start = index + "gemini-helium-".len();
            let mut letters = String::new();
            let mut cursor = letters_start;
            while cursor < chars.len() && chars[cursor].is_ascii_lowercase() {
                letters.push(chars[cursor]);
                cursor += 1;
            }
            if !letters.is_empty() && (cursor == chars.len() || !is_word_char(chars[cursor])) {
                out.extend(letters.chars());
                index = cursor;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out.iter().collect()
}

/// Python's `\b(\w{3} \d{2}:\d{2} \w+)\b` clock search on the Toronto stamp.
fn clock_stamp(toronto: &str) -> Option<String> {
    let chars: Vec<char> = toronto.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let boundary = index == 0 || !is_word_char(chars[index - 1]);
        if boundary {
            let mut word_end = index;
            while word_end < chars.len() && is_word_char(chars[word_end]) {
                word_end += 1;
            }
            let date_start = word_end + 1;
            if word_end - index == 3
                && chars.get(word_end) == Some(&' ')
                && date_start + 6 <= chars.len()
                && chars[date_start].is_ascii_digit()
                && chars[date_start + 1].is_ascii_digit()
                && chars[date_start + 2] == ':'
                && chars[date_start + 3].is_ascii_digit()
                && chars[date_start + 4].is_ascii_digit()
                && chars[date_start + 5] == ' '
            {
                let zone_start = date_start + 6;
                let mut zone_end = zone_start;
                while zone_end < chars.len() && is_word_char(chars[zone_end]) {
                    zone_end += 1;
                }
                if zone_end > zone_start {
                    return Some(chars[index..zone_end].iter().collect());
                }
            }
        }
        index += 1;
    }
    None
}

/// Phone-width cards: one compact block per lane instead of the wide table.
pub fn render_mobile(
    state: &State,
    width: u16,
    plain: bool,
    color: bool,
    details: bool,
    debug: bool,
) -> String {
    let width = usize::from(width).max(20);
    let rows = assemble_rows(state, debug);
    let ff_limits = state.free_flash.limits.as_ref();
    let mut out: Vec<String> = Vec::new();

    let alerts: Vec<&crate::types::Warning> = state
        .warnings
        .iter()
        .filter(|warning| !warning.text.starts_with("THROTTLE "))
        .collect();
    if !alerts.is_empty() {
        out.push(paint(
            &format!("{} Critical", icon("\u{26a0}\u{fe0f}", "!", plain)),
            Some("bold"),
            plain,
            color,
        ));
        for warning in alerts {
            for line in wrap_text(&warning.text, width, "  ") {
                out.push(paint(&line, Some("yellow"), plain, color));
            }
        }
        out.push(String::new());
    }

    let bullet = "\u{b7}";
    let table_icon = icon("\u{1f4ca}", "#", plain);
    let head = match clock_stamp(&state.toronto) {
        Some(stamp) => format!("{table_icon} Quota {bullet} {stamp}"),
        None => format!("{table_icon} Quota {bullet} {}", state.toronto),
    };
    let head = if dwidth(&head) > width {
        format!("{table_icon} Quota")
    } else {
        head
    };
    out.push(paint(&head, Some("bold"), plain, color));

    let rule = paint(
        &(if plain { "-" } else { "\u{2500}" }).repeat(width),
        Some("dim"),
        plain,
        color,
    );

    for row in &rows {
        out.push(rule.clone());
        let assembled = match row {
            Assembled::Divider(label) => {
                out.push(paint(
                    &format!(
                        "{} back off {bullet} {label}",
                        icon("\u{1f525}", "!", plain)
                    ),
                    Some("red"),
                    plain,
                    color,
                ));
                continue;
            }
            Assembled::Row(row) => row,
        };
        let lane = assembled.lane;
        let status = assembled.status.as_str();
        let glyph = if plain { "" } else { status_glyph(status) };
        let name = abbrev_ds(&asc(lane.name(), plain));
        let burn = assembled.pace_burn;
        let label = match burn {
            None => status_text(status),
            Some(burn) if burn < 0.85 => pace_advice(Some(burn)).expect("advice for burn"),
            Some(burn) if burn <= 1.25 => pace_text(Some(burn)),
            Some(burn) => format!("{} {bullet} ease off", pace_text(Some(burn))),
        };
        let head_name = if glyph.is_empty() {
            name
        } else {
            format!("{glyph} {name}")
        };
        let mut head_tokens = vec![head_name, label];
        let use_now = match lane {
            LaneRef::Lane(lane) => lane_use_now(lane, state),
            LaneRef::Free => DASH.to_string(),
        };
        if use_now != DASH && use_now != "-" {
            head_tokens.push(format!("\u{2192} {}", abbrev_ds(&use_now)));
        }
        for line in wrap_tokens(&head_tokens, width, "", "  ", BULLET) {
            out.push(paint(
                &line,
                Some(status_color(status).unwrap_or("bold")),
                plain,
                color,
            ));
        }

        let left_style = if assembled.left_min >= 50.0 {
            "green"
        } else if assembled.left_min >= 20.0 {
            "yellow"
        } else {
            "red"
        };
        let tokens: Vec<String> = if lane.provider() == "opendesign" {
            let LaneRef::Lane(lane) = lane else {
                unreachable!("opendesign lanes are real lanes")
            };
            let window = &lane.windows[0];
            let mut tokens = vec![format!("{} {:.0}%", window.label, window.remaining_pct)];
            if let Some(sustain) = window.sustain_pct_day {
                tokens.push(allowance_text(sustain));
            }
            let resets = assembled.resets.first().cloned().unwrap_or_default();
            if !resets.is_empty() && resets != DASH && resets != "-" {
                tokens.push(format!("reset {}", asc(&resets, plain)));
            }
            tokens
        } else if lane.provider() == "opencode-free" {
            let mut tokens = vec![asc(&assembled.left[0], plain)];
            if let Some(pace) = assembled.pace.first() {
                tokens.push(asc(pace, plain));
            }
            let resets = assembled.resets.first().cloned().unwrap_or_default();
            if !resets.is_empty() && resets != DASH && resets != "-" {
                tokens.push(format!("reset {}", asc(&resets, plain)));
            }
            tokens
        } else {
            let LaneRef::Lane(lane) = lane else {
                unreachable!("other lanes are real lanes")
            };
            let mut tokens = Vec::new();
            for metric in window_budget(lane) {
                let mut token = format!("{} {:.0}%", metric.label, metric.remaining_pct);
                let reset = reset_display(metric);
                if !reset.is_empty() && reset != DASH && reset != "-" {
                    token += &format!(" ({})", asc(&reset, plain));
                }
                tokens.push(token);
                tokens.push(asc(&window_pace_text(metric), plain));
            }
            if let Some(daily) = lane_daily_allowance(lane) {
                tokens.push(allowance_text(daily));
            }
            tokens
        };
        for line in wrap_tokens(&tokens, width, "  ", "  ", BULLET) {
            out.push(paint(&line, Some(left_style), plain, color));
        }
    }

    if details {
        out.push(String::new());
        out.push(paint("Details", Some("bold"), plain, color));
        for line in detail_lines(state, &state.free_pool, ff_limits) {
            if line.trim().is_empty() {
                out.push(String::new());
            } else {
                out.extend(wrap_text(line.trim(), width, "  "));
            }
        }
    }
    if debug {
        let painter = |text: &str, _style: Option<&str>| text.to_string();
        let kimi_lines = crate::bench::render_kimi(state, false, true, false, &painter);
        if !kimi_lines.is_empty() {
            out.push(String::new());
            for line in &kimi_lines {
                if line.trim().is_empty() {
                    out.push(String::new());
                } else {
                    out.extend(wrap_text(line.trim(), width, "  "));
                }
            }
        }
    }

    let text = abbrev_ds(&out.join("\n"));
    if color && !plain {
        text.split('\n')
            .map(|line| format!("{TERMINAL_BASE}{line}{TERMINAL_RESET}"))
            .collect::<Vec<String>>()
            .join("\n")
    } else {
        text
    }
}
