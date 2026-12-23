//! Colors, heat-scale mixing and the background painter for the table
//! renderer. Split out of `render.rs` by card `split-render` with no behavior
//! change.

use crate::width::dwidth;

use super::lookup;
use super::text::strip_ansi;

pub(super) const TERMINAL_BASE: &str = "\x1b[38;2;230;237;243m";
pub(super) const TERMINAL_RESET: &str = "\x1b[0m";

const ANSI: [(&str, &str); 7] = [
    ("green", "38;2;57;211;83"),
    ("yellow", "38;2;227;179;65"),
    ("orange", "38;2;255;150;60"),
    ("red", "38;2;255;107;107"),
    ("cyan", "38;2;88;166;255"),
    ("dim", "38;2;139;148;158"),
    ("bold", "1;38;2;230;237;243"),
];

pub(super) const STATUS_COLOR: [(&str, &str); 11] = [
    ("USE NOW (EXPIRING)", "green"),
    ("SURPLUS", "green"),
    ("ON PACE", "green"),
    ("THROTTLE", "red"),
    ("INFO", "cyan"),
    ("NO DATA", "yellow"),
    ("UNKNOWN", "yellow"),
    ("FREE", "green"),
    ("EXHAUSTED", "red"),
    ("DISABLED", "yellow"),
    ("BUFFER", "yellow"),
];

const SCALE_STOPS: [(f64, &str); 4] = [
    (0.0, "red"),
    (0.30, "orange"),
    (0.55, "yellow"),
    (1.0, "green"),
];

const PACE_GREEN_ROOM: f64 = 2.0;
const PACE_MAX_ROOM: f64 = 64.0;
const PACE_TOP_GREEN: &str = "38;2;40;255;100";

const DURATION_UNITS: [(char, f64); 3] = [('d', 24.0), ('h', 1.0), ('m', 1.0 / 60.0)];

/// ANSI style name to raw SGR fragment; unknown styles pass through unchanged.
fn ansi_code(style: &str) -> &str {
    lookup(&ANSI, style).copied().unwrap_or(style)
}

/// Python `paint`: color a fragment and reopen the terminal background color.
pub(super) fn paint(text: &str, style: Option<&str>, plain: bool, color: bool) -> String {
    match style {
        Some(style) if !plain && color && !style.is_empty() => format!(
            "\x1b[{}m{text}{TERMINAL_RESET}{TERMINAL_BASE}",
            ansi_code(style)
        ),
        _ => text.to_owned(),
    }
}

/// Python `style_rgb`: truecolor channels of a style name or raw SGR fragment.
fn style_rgb(style: &str) -> [f64; 3] {
    let code = ansi_code(style);
    let parts: Vec<&str> = code.split(';').collect();
    let channels = parts[parts.len().saturating_sub(3)..]
        .iter()
        .map(|part| part.parse::<f64>().unwrap_or(0.0))
        .collect::<Vec<f64>>();
    [
        *channels.first().unwrap_or(&0.0),
        *channels.get(1).unwrap_or(&0.0),
        *channels.get(2).unwrap_or(&0.0),
    ]
}

/// Python `mix_style`: blend two palette styles; 0 keeps `style0`, 1 gives `style1`.
fn mix_style(style0: &str, style1: &str, frac: f64) -> String {
    let frac = frac.clamp(0.0, 1.0);
    let rgb0 = style_rgb(style0);
    let rgb1 = style_rgb(style1);
    let channels: Vec<String> = (0..3)
        .map(|channel| {
            let mixed = rgb0[channel] + (rgb1[channel] - rgb0[channel]) * frac;
            format!("{:.0}", mixed)
        })
        .collect();
    format!("38;2;{};{};{}", channels[0], channels[1], channels[2])
}

/// Python `scale_style`: a spreadsheet-style heat scale, highest value green.
pub(super) fn scale_style(
    value: Option<f64>,
    low: Option<f64>,
    high: Option<f64>,
    fallback: Option<&'static str>,
) -> Option<String> {
    let (value, low, high) = match (value, low, high) {
        (Some(value), Some(low), Some(high)) => (value, low, high),
        _ => return fallback.map(str::to_owned),
    };
    if high <= low {
        return fallback.map(str::to_owned);
    }
    let pos = ((value - low) / (high - low)).clamp(0.0, 1.0);
    for (index, (pos1, style1)) in SCALE_STOPS.iter().enumerate().skip(1) {
        if pos <= *pos1 {
            let (pos0, style0) = SCALE_STOPS[index - 1];
            let span = pos1 - pos0;
            let frac = if span <= 0.0 {
                0.0
            } else {
                (pos - pos0) / span
            };
            return Some(mix_style(style0, style1, frac));
        }
    }
    Some(ansi_code("green").to_owned())
}

/// Python `pace_color`.
pub(super) fn pace_color(burn: Option<f64>) -> Option<&'static str> {
    let burn = burn?;
    if burn < 0.85 {
        Some("green")
    } else if burn <= 1.25 {
        Some("yellow")
    } else {
        Some("red")
    }
}

/// Python `pace_cell_color`: colour a Pace cell by headroom, not raw rank.
/// `push Nx` is spare capacity: hold (N <= 1x) is yellow and the gradient
/// reaches full green by `push 2.0x`, then keeps brightening on a log scale
/// up to `push 64x`, so `push 75x` reads far greener than `push 2.0x` and no
/// push can turn an ordinary lane red. Over-pace (`Nx fast`) stays red.
pub(super) fn pace_cell_color(text: &str, burn: Option<f64>) -> Option<String> {
    if matches!(burn, Some(burn) if burn > 1.25) {
        return Some("red".to_owned());
    }
    let lowered = text.to_lowercase();
    if lowered.contains("full headroom") {
        return Some(PACE_TOP_GREEN.to_owned());
    }
    if lowered.contains("push") {
        if let Some(room) = cell_x(text) {
            if room <= PACE_GREEN_ROOM {
                return Some(mix_style(
                    "yellow",
                    "green",
                    (room - 1.0) / (PACE_GREEN_ROOM - 1.0),
                ));
            }
            // Log-compress the spare-capacity tail so each further multiple
            // still visibly brightens instead of flatlining at the palette
            // green.
            return Some(mix_style(
                "green",
                PACE_TOP_GREEN,
                (room / PACE_GREEN_ROOM).ln() / (PACE_MAX_ROOM / PACE_GREEN_ROOM).ln(),
            ));
        }
    }
    pace_color(burn).map(str::to_owned)
}

/// Python `cell_pct`: first percentage written in a cell.
pub(super) fn cell_pct(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b'.' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
        }
        if bytes.get(index) == Some(&b'%') {
            return text[start..index].parse().ok();
        }
    }
    None
}

/// Python `cell_x`: first multiple written in a cell, as in `push 34x`.
pub(super) fn cell_x(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b'.' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
        }
        let mut after = index;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        if bytes.get(after) == Some(&b'x') {
            return text[start..index].parse().ok();
        }
    }
    None
}

/// Python `cell_duration_hours`: `5d 4h` -> 124.0 hours.
pub(super) fn cell_duration_hours(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut total = 0.0;
    let mut found = false;
    while index < bytes.len() {
        if !bytes[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b'.' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
        }
        let mut unit_at = index;
        while unit_at < bytes.len() && bytes[unit_at].is_ascii_whitespace() {
            unit_at += 1;
        }
        let unit = bytes.get(unit_at).copied().and_then(|byte| {
            DURATION_UNITS
                .iter()
                .find_map(|(unit, factor)| (byte == *unit as u8).then_some(*factor))
        });
        if let Some(factor) = unit {
            if let Ok(value) = text[start..index].parse::<f64>() {
                total += value * factor;
                found = true;
                index = unit_at + 1;
                continue;
            }
        }
    }
    found.then_some(total)
}

/// Python `paint_background_line`: pad a rendered watch line to `width` cells.
pub fn paint_background_line(line: &str, width: usize) -> String {
    let visible = dwidth(&strip_ansi(line));
    let padding = " ".repeat(width.saturating_sub(visible));
    if let Some(body) = line
        .strip_prefix(TERMINAL_BASE)
        .and_then(|rest| rest.strip_suffix(TERMINAL_RESET))
    {
        return format!("{TERMINAL_BASE}{body}{padding}{TERMINAL_RESET}");
    }
    format!("{TERMINAL_BASE}{line}{padding}{TERMINAL_RESET}")
}
