//! Wide dashboard table and the `render` width selector, ported from
//! `lane_pace` through `paint_background_line` in
//! `dot_local/bin/executable_ai-pace`.
//! owned by card render-table

use crate::types::{FlashLimits, FreePool, Lane, LaneWindow, State};
use crate::width::{dwidth, pad};

const TERMINAL_BASE: &str = "\x1b[38;2;230;237;243m";
const TERMINAL_RESET: &str = "\x1b[0m";

const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
const OPENDESIGN_ECO: &str = "opendesign/deepseek-v4.1-flash-eco";
const ZAI: &str = "zai-coding-plan/glm-5.4";
const OPENDESIGN_POOL_7D_USD: f64 = 74.0;

const EM_DASH: &str = "\u{2014}";
const FIRE: &str = "\u{1F525}";

/// Python `SESSION_IDS`: windows measured in hours, ranked by `%/h`.
const SESSION_IDS: [&str; 5] = [
    "five_hour",
    "rolling",
    "gemini_5h",
    "claude_gpt_5h",
    "gemini_argon_5h",
];

/// Python `WINDOW_DAYS`: window length in days for `%/day` allowances.
const WINDOW_DAYS: [(&str, f64); 7] = [
    ("seven_day", 7.0),
    ("weekly", 7.0),
    ("monthly", 30.0),
    ("window:720h", 30.0),
    ("gemini_weekly", 7.0),
    ("claude_gpt_weekly", 7.0),
    ("gemini_argon_weekly", 7.0),
];

/// Python `SEVERITY`, defaulting to `2` for an unknown status.
const SEVERITY: [(&str, u8); 4] = [
    ("USE NOW (EXPIRING)", 0),
    ("SURPLUS", 1),
    ("ON PACE", 2),
    ("THROTTLE", 3),
];

const STATUS_TEXT: [(&str, &str); 12] = [
    ("USE NOW (EXPIRING)", "Use now"),
    ("SURPLUS", "Surplus"),
    ("ON PACE", "On pace"),
    ("THROTTLE", "Throttle"),
    ("INFO", "Info"),
    ("NO DATA", "No data"),
    ("UNKNOWN", "Unknown"),
    ("FREE", "Use first"),
    ("EXHAUSTED", "Exhausted"),
    ("DISABLED", "Disabled"),
    ("BUFFER", "Buffer"),
    ("FULL", "Full"),
];

const STATUS_COLOR: [(&str, &str); 11] = [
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

const ANSI: [(&str, &str); 7] = [
    ("green", "38;2;57;211;83"),
    ("yellow", "38;2;227;179;65"),
    ("orange", "38;2;255;150;60"),
    ("red", "38;2;255;107;107"),
    ("cyan", "38;2;88;166;255"),
    ("dim", "38;2;139;148;158"),
    ("bold", "1;38;2;230;237;243"),
];

const BEST_FOR: [(&str, &str); 6] = [
    ("claude", "Planning"),
    ("zai", "Vision"),
    ("opencode-go", "Editor / overflow"),
    ("opendesign", "swarm"),
    ("codex", "Backup"),
    ("agy", "Helium"),
];

const THROTTLE_ORDER: [(&str, usize); 4] = [
    ("opencode-go", 0),
    ("codex", 1),
    ("zai", 2),
    ("opendesign", 3),
];

const TRACK_LABELS: [(&str, &str); 3] = [
    ("ON_TRACK", "on track"),
    ("BUFFER", "buffer reached"),
    ("UNKNOWN", "unknown (no limit history yet)"),
];

const LANE_MODEL_PREFIX: [(&str, &str); 5] = [
    ("claude", "claude"),
    ("zai", "zai-coding-plan"),
    ("opencode-go", "opencode-go"),
    ("opendesign", "opendesign"),
    ("codex", "openai"),
];

const SCALE_STOPS: [(f64, &str); 4] = [
    (0.0, "red"),
    (0.30, "orange"),
    (0.55, "yellow"),
    (1.0, "green"),
];

const PACE_GREEN_ROOM: f64 = 2.0;

const DURATION_UNITS: [(char, f64); 3] = [('d', 24.0), ('h', 1.0), ('m', 1.0 / 60.0)];

/// Table lookup on a `&[(&str, T)]`, standing in for the Python dicts.
fn lookup<'a, T>(table: &'a [(&str, T)], key: &str) -> Option<&'a T> {
    table
        .iter()
        .find_map(|(name, value)| (*name == key).then_some(value))
}

/// ANSI style name to raw SGR fragment; unknown styles pass through unchanged.
fn ansi_code(style: &str) -> &str {
    lookup(&ANSI, style).copied().unwrap_or(style)
}

/// Python `paint`: color a fragment and reopen the terminal background color.
fn paint(text: &str, style: Option<&str>, plain: bool, color: bool) -> String {
    match style {
        Some(style) if !plain && color && !style.is_empty() => format!(
            "\x1b[{}m{text}{TERMINAL_RESET}{TERMINAL_BASE}",
            ansi_code(style)
        ),
        _ => text.to_owned(),
    }
}

/// Strips `\x1b[<digits and semicolons>m` sequences, Python's `ANSI_RE`.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("\x1b[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .bytes()
            .position(|byte| !(byte.is_ascii_digit() || byte == b';'))
            .unwrap_or(after.len());
        if after.as_bytes().get(end) == Some(&b'm') {
            rest = &after[end + 1..];
        } else {
            out.push_str("\x1b[");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Python `abbrev_ds`: human-facing DeepSeek model names become `ds-1214`.
///
/// The six `re.sub` passes run in the same order as the Python source, so
/// `deepseek-v4.1-flash-eco` collapses to `1214-eco` exactly as it does there.
pub fn abbrev_ds(text: &str) -> String {
    let mut text = text.to_owned();
    text = scan_replace(&text, match_deepseek_v41_flash);
    text = scan_replace(&text, match_deepseek_flash);
    text = scan_replace(&text, match_flash);
    text = scan_replace(&text, match_deepseek);
    text = scan_replace(&text, match_free_eco);
    scan_replace(&text, match_gemini_helium)
}

/// Replaces every left-to-right match; `matcher` returns the end byte and
/// replacement text for a match starting at the given byte.
fn scan_replace(text: &str, matcher: fn(&str, usize) -> Option<(usize, String)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        match matcher(text, index) {
            Some((end, replacement)) => {
                out.push_str(&replacement);
                index = end;
            }
            None => {
                let ch = text[index..].chars().next().expect("non-empty slice");
                out.push(ch);
                index += ch.len_utf8();
            }
        }
    }
    out
}

fn starts_with_ci(text: &str, index: usize, literal: &str) -> bool {
    text.get(index..index + literal.len())
        .is_some_and(|slice| slice.eq_ignore_ascii_case(literal))
}

fn is_sep(byte: u8) -> bool {
    byte == b'-' || byte.is_ascii_whitespace()
}

/// Greedy `[-\s]+` from `index`; returns the end index when at least one
/// separator is present.
fn sep_run(text: &str, index: usize, whitespace_only: bool) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut end = index;
    while end < bytes.len()
        && if whitespace_only {
            bytes[end].is_ascii_whitespace()
        } else {
            is_sep(bytes[end])
        }
    {
        end += 1;
    }
    (end > index).then_some(end)
}

fn match_deepseek_v41_flash(text: &str, index: usize) -> Option<(usize, String)> {
    let after = index + "deepseek".len();
    if !starts_with_ci(text, index, "deepseek") {
        return None;
    }
    let after_sep = sep_run(text, after, false)?;
    if !starts_with_ci(text, after_sep, "v4.1") {
        return None;
    }
    let flash_at = after_sep + "v4.1".len();
    let after_sep = sep_run(text, flash_at, false)?;
    if !starts_with_ci(text, after_sep, "flash") {
        return None;
    }
    let flash_end = after_sep + "flash".len();
    let end = match sep_run(text, flash_end, false) {
        Some(after_flash) if starts_with_ci(text, after_flash, "1214") => {
            after_flash + "1214".len()
        }
        _ => flash_end,
    };
    Some((end, "ds-1214".to_owned()))
}

fn match_deepseek_flash(text: &str, index: usize) -> Option<(usize, String)> {
    if !starts_with_ci(text, index, "deepseek") {
        return None;
    }
    let after_sep = sep_run(text, index + "deepseek".len(), false)?;
    if !starts_with_ci(text, after_sep, "flash") {
        return None;
    }
    let flash_end = after_sep + "flash".len();
    let end = match sep_run(text, flash_end, true) {
        Some(after_flash) if starts_with_ci(text, after_flash, "1214") => {
            after_flash + "1214".len()
        }
        _ => flash_end,
    };
    Some((end, "ds-1214".to_owned()))
}

fn match_flash(text: &str, index: usize) -> Option<(usize, String)> {
    if !starts_with_ci(text, index, "flash") {
        return None;
    }
    let flash_end = index + "flash".len();
    let end = match sep_run(text, flash_end, false) {
        Some(after_flash) if starts_with_ci(text, after_flash, "1214") => {
            after_flash + "1214".len()
        }
        _ => flash_end,
    };
    Some((end, "ds-1214".to_owned()))
}

fn match_deepseek(text: &str, index: usize) -> Option<(usize, String)> {
    starts_with_ci(text, index, "deepseek").then(|| (index + "deepseek".len(), "ds".to_owned()))
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn word_boundary_after(text: &str, index: usize) -> bool {
    text.as_bytes()
        .get(index)
        .is_none_or(|byte| !is_word(*byte))
}

fn word_boundary_before(text: &str, index: usize) -> bool {
    index > 0 && !is_word(text.as_bytes()[index - 1]) || index == 0
}

fn match_free_eco(text: &str, index: usize) -> Option<(usize, String)> {
    if !word_boundary_before(text, index) || !text[index..].starts_with("ds-1214-") {
        return None;
    }
    let after_dash = index + "ds-1214-".len();
    for suffix in ["free", "eco"] {
        let end = after_dash + suffix.len();
        if text.get(after_dash..end) == Some(suffix) && word_boundary_after(text, end) {
            return Some((end, format!("1214-{suffix}")));
        }
    }
    None
}

fn match_gemini_helium(text: &str, index: usize) -> Option<(usize, String)> {
    if !word_boundary_before(text, index) {
        return None;
    }
    let after = index + "gemini-helium-".len();
    if !text[index..].starts_with("gemini-helium-") {
        return None;
    }
    let bytes = text.as_bytes();
    let mut end = after;
    while end < bytes.len() && bytes[end].is_ascii_lowercase() {
        end += 1;
    }
    if end == after || !word_boundary_after(text, end) {
        return None;
    }
    Some((end, text[after..end].to_owned()))
}

/// Python `%g`: six significant digits, trailing zeros trimmed.
fn fmt_g(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let exponent = value.abs().log10().floor() as i32;
    if !(-4..6).contains(&exponent) {
        let mantissa = value / 10_f64.powi(exponent);
        let mut text = format!("{:.5}", mantissa);
        trim_zeros(&mut text);
        return format!(
            "{}e{}{:02}",
            text,
            if value < 0.0 { "-" } else { "+" },
            exponent.abs()
        );
    }
    let decimals = (5 - exponent).max(0) as usize;
    let mut text = format!("{:.*}", decimals, value);
    trim_zeros(&mut text);
    text
}

fn trim_zeros(text: &mut String) {
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
}

/// Python `"{:,.0f}"`: round half to even, then group every three digits.
fn commas(value: f64) -> String {
    let rounded = format!("{:.0}", value);
    let (sign, digits) = match rounded.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", rounded.as_str()),
    };
    let mut out = String::with_capacity(rounded.len() + rounded.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    sign.to_owned() + &out
}

/// Python `pct_per_hour`: hourly equivalent of a `%/day` allowance.
fn pct_per_hour(daily_pct: f64) -> String {
    let hourly = daily_pct / 24.0;
    if hourly >= 1.0 {
        format!("{hourly:.1}")
    } else if hourly >= 0.01 {
        format!("{hourly:.2}")
    } else {
        format!("{hourly:.3}")
    }
}

/// Python `allowance_text`: `0.9%/d \u00b7 0.04%/h`.
pub fn allowance_text(daily_pct: f64) -> String {
    format!("{daily_pct:.1}%/d \u{b7} {}%/h", pct_per_hour(daily_pct))
}

fn hour_cell(metric: &LaneWindow) -> String {
    match metric.sustain_pct_day {
        Some(sustain) => format!("{}%/h", pct_per_hour(sustain)),
        None => EM_DASH.to_owned(),
    }
}

fn day_cell(metric: &LaneWindow) -> String {
    match metric.sustain_pct_day {
        Some(sustain) => format!("{sustain:.1}%/d"),
        None => EM_DASH.to_owned(),
    }
}

/// Python `rate_cells`: one `Burn` cell and burn value per window.
fn rate_cells(metrics: &[&LaneWindow]) -> (Vec<String>, Vec<Option<f64>>) {
    let mut rates = vec![String::new(); metrics.len()];
    let mut burns = vec![None; metrics.len()];
    for (index, metric) in metrics.iter().enumerate() {
        if metric.sustain_pct_day.is_none() {
            continue;
        }
        rates[index] = if SESSION_IDS.contains(&metric.id.as_str()) {
            hour_cell(metric)
        } else {
            day_cell(metric)
        };
        burns[index] = metric.burn_multiple;
    }
    (rates, burns)
}

/// First element with the greatest key, matching Python's `max` on ties.
fn max_first<T, K: PartialOrd + Copy>(items: Vec<T>, key: impl Fn(&T) -> K) -> Option<T> {
    let mut best: Option<(T, K)> = None;
    for item in items {
        let value = key(&item);
        match &best {
            Some((_, best_key)) if value <= *best_key => {}
            _ => best = Some((item, value)),
        }
    }
    best.map(|(item, _)| item)
}

/// Python `allowance_window`: the lane's longest window.
fn allowance_window<'a>(metrics: &[&'a LaneWindow]) -> Option<&'a LaneWindow> {
    let candidates: Vec<&LaneWindow> = metrics
        .iter()
        .copied()
        .filter(|metric| {
            lookup(&WINDOW_DAYS, &metric.id).is_some()
                && metric.days_left.is_some()
                && metric.sustain_pct_day.is_some()
        })
        .collect();
    max_first(candidates, |metric| {
        *lookup(&WINDOW_DAYS, &metric.id).unwrap()
    })
}

/// Python `lane_daily_allowance`: remaining `%/day` for the longest window.
pub fn lane_daily_allowance(lane: &Lane) -> Option<f64> {
    let visible: Vec<&LaneWindow> = lane
        .windows
        .iter()
        .filter(|window| window.status != "INFO")
        .collect();
    allowance_window(&visible).and_then(|window| window.sustain_pct_day)
}

/// Python `pace_text`.
pub fn pace_text(burn: Option<f64>) -> String {
    match burn {
        None => EM_DASH.to_owned(),
        Some(burn) if burn < 0.85 => format!("slow {burn:.1}x"),
        Some(burn) if burn <= 1.25 => format!("on pace {burn:.1}x"),
        Some(burn) if burn < 10.0 => format!("{burn:.1}x fast"),
        Some(burn) => format!("{burn:.0}x fast"),
    }
}

/// Python `pace_advice`.
pub fn pace_advice(burn: Option<f64>) -> Option<String> {
    let burn = burn?;
    if burn < 0.85 {
        if burn <= 0.0 {
            return Some("full headroom".to_owned());
        }
        let room = 1.0 / burn;
        let room_text = if room < 10.0 {
            format!("{room:.1}x")
        } else {
            format!("{room:.0}x")
        };
        return Some("push ".to_owned() + &room_text);
    }
    if burn <= 1.25 {
        return Some("hold".to_owned());
    }
    Some("ease off".to_owned())
}

/// Python `window_pace_text`.
pub fn window_pace_text(metric: &LaneWindow) -> String {
    let burn = metric.burn_multiple;
    if let Some(burn) = burn {
        if burn < 0.85 {
            return pace_advice(Some(burn)).unwrap_or_else(|| pace_text(Some(burn)));
        }
    }
    pace_text(burn)
}

/// Python `pace_color`.
fn pace_color(burn: Option<f64>) -> Option<&'static str> {
    let burn = burn?;
    if burn < 0.85 {
        Some("green")
    } else if burn <= 1.25 {
        Some("yellow")
    } else {
        Some("red")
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

/// Python `pace_cell_color`: colour a Pace cell by headroom, not raw rank.
/// `push Nx` is spare capacity: hold (N <= 1x) is yellow and the gradient
/// reaches full green by `push 2.0x`, so a lane's large multiples cannot
/// turn an ordinary push red. Over-pace (`Nx fast`) stays red.
fn pace_cell_color(text: &str, burn: Option<f64>) -> Option<String> {
    if matches!(burn, Some(burn) if burn > 1.25) {
        return Some("red".to_owned());
    }
    let lowered = text.to_lowercase();
    if lowered.contains("full headroom") {
        return Some("green".to_owned());
    }
    if lowered.contains("push") {
        if let Some(room) = cell_x(text) {
            return Some(mix_style(
                "yellow",
                "green",
                (room - 1.0) / (PACE_GREEN_ROOM - 1.0),
            ));
        }
    }
    pace_color(burn).map(str::to_owned)
}

/// Python `scale_style`: a spreadsheet-style heat scale, highest value green.
fn scale_style(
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

/// Python `cell_pct`: first percentage written in a cell.
fn cell_pct(text: &str) -> Option<f64> {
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
fn cell_x(text: &str) -> Option<f64> {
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
fn cell_duration_hours(text: &str) -> Option<f64> {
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

/// Python `limiting_window`: the visible window with the worst status.
pub fn limiting_window(lane: &Lane) -> Option<&LaneWindow> {
    let visible: Vec<&LaneWindow> = lane
        .windows
        .iter()
        .filter(|window| window.status != "INFO")
        .collect();
    let pool = if visible.is_empty() {
        lane.windows.iter().collect::<Vec<&LaneWindow>>()
    } else {
        visible
    };
    max_first(pool, |window| {
        lookup(&SEVERITY, &window.status).copied().unwrap_or(2)
    })
}

/// Python `short_model`: drop the provider prefix when it is the lane's own.
pub fn short_model(model: &str, provider: &str) -> String {
    match lookup(&LANE_MODEL_PREFIX, provider) {
        Some(prefix) if model.starts_with(&format!("{prefix}/")) => {
            model[prefix.len() + 1..].to_owned()
        }
        _ => model.to_owned(),
    }
}

/// Python `lane_use_now`: the harness command that lane prefers right now.
pub fn lane_use_now(lane: &Lane, state: &State) -> String {
    let model = match lane.provider.as_str() {
        "claude" => {
            if state.roles.planning.command.contains("opus") {
                "claude/opus".to_owned()
            } else {
                "claude/sonnet".to_owned()
            }
        }
        "zai" => ZAI.to_owned(),
        "opencode-go" => GO_FLASH.to_owned(),
        "opendesign" => OPENDESIGN_ECO.to_owned(),
        "codex" => match state.codex.model.as_deref() {
            Some(model) if !model.is_empty() => model.to_owned(),
            _ => "codex".to_owned(),
        },
        "agy" => "gemini-helium-low".to_owned(),
        _ => return EM_DASH.to_owned(),
    };
    short_model(&model, &lane.provider)
}

/// Python `lane_pace`: the deepest burn across the lane's visible windows.
pub fn lane_pace(lane: &Lane) -> Option<f64> {
    lane.windows
        .iter()
        .filter(|window| window.status != "INFO")
        .filter_map(|window| window.burn_multiple)
        .fold(None, |best: Option<f64>, burn| match best {
            Some(best) if burn <= best => Some(best),
            _ => Some(burn),
        })
}

/// Python `window_budget`: the limit windows a row prints, ordered for reading.
pub fn window_budget(lane: &Lane) -> Vec<&LaneWindow> {
    let mut wins: Vec<&LaneWindow> = lane
        .windows
        .iter()
        .filter(|window| window.status != "INFO")
        .collect();
    if wins.is_empty() {
        return wins;
    }
    if lane.status == "THROTTLE" {
        wins.sort_by(|left, right| {
            let key = |window: &LaneWindow| {
                (
                    window.burn_multiple.is_none(),
                    -(window.burn_multiple.unwrap_or(0.0)),
                    !SESSION_IDS.contains(&window.id.as_str()),
                    window.remaining_pct,
                )
            };
            cmp_tuple(&key(left), &key(right))
        });
    } else {
        wins.sort_by(|left, right| {
            let key = |window: &LaneWindow| {
                (
                    !SESSION_IDS.contains(&window.id.as_str()),
                    window.remaining_pct,
                )
            };
            cmp_tuple(&key(left), &key(right))
        });
    }
    wins
}

fn cmp_tuple<T: PartialOrd>(left: &T, right: &T) -> std::cmp::Ordering {
    left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
}

/// Python `reset_display`: drop the `in ` prefix so cells fit.
pub fn reset_display(metric: &LaneWindow) -> String {
    if metric.resets_in == EM_DASH {
        return metric.resets_in.clone();
    }
    metric
        .resets_in
        .strip_prefix("in ")
        .unwrap_or(&metric.resets_in)
        .to_owned()
}

/// Python `fmt_sustain`: the per-day rate of a window's remaining allowance.
pub fn fmt_sustain(metric: &LaneWindow) -> String {
    if SESSION_IDS.contains(&metric.id.as_str()) {
        return "-".to_owned();
    }
    if let Some(absolute) = metric.sustain_abs_day {
        return if metric.unit.as_deref() == Some("$") {
            format!("${absolute:.2}/day")
        } else {
            format!("{} cr/day", commas(absolute))
        };
    }
    match metric.sustain_pct_day {
        Some(pct) => format!("{pct:.1}%/day"),
        None => "-".to_owned(),
    }
}

/// Python `_fmt_tokens_short`: compact token counts for table cells.
fn fmt_tokens_short(value: i64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1000 {
        format!("{}k", value / 1000)
    } else {
        value.to_string()
    }
}

/// Python `_fmt_token_count`: `%g`-scaled token counts for limit summaries.
fn fmt_token_count(value: Option<i64>) -> Option<String> {
    let value = value?;
    if value >= 1_000_000 && value % 1_000_000 == 0 {
        return Some(fmt_g(value as f64 / 1_000_000.0) + "M");
    }
    if value >= 1000 {
        return Some(fmt_g(value as f64 / 1000.0) + "k");
    }
    Some(value.to_string())
}

fn track_label(track: &str) -> &str {
    lookup(&TRACK_LABELS, track).copied().unwrap_or(track)
}

/// Python `free_table_pace`: 24h free-Flash token usage for the `Pace` cell.
pub fn free_table_pace(pool: &FreePool) -> String {
    let used = fmt_tokens_short(pool.tokens_24h);
    if let Some(estimate) = &pool.limit_estimate {
        return format!("{used}/{}", fmt_tokens_short(estimate.tokens_24h));
    }
    if pool.tokens_24h == 0 && !pool.checked {
        return EM_DASH.to_owned();
    }
    format!("{used} tok/24h")
}

/// Python `free_flash_limits_summary`.
pub fn free_flash_limits_summary(limits: Option<&FlashLimits>) -> Option<String> {
    let limits = limits?;
    let context = fmt_token_count(limits.context);
    let output = fmt_token_count(limits.output);
    let mut parts = Vec::new();
    if let Some(context) = context {
        parts.push(format!("{context} ctx"));
    }
    if let Some(output) = output {
        parts.push(format!("{output} out"));
    }
    if parts.is_empty() {
        return Some("no published rate cap".to_owned());
    }
    Some(parts.join(" / ") + "; no published rate cap")
}

/// Python `free_track_line`: the 24h track cell of the details block.
pub fn free_track_line(pool: &FreePool) -> String {
    let mut text = track_label(&pool.track).to_owned();
    let estimate = pool.limit_estimate.as_ref();
    if matches!(pool.track.as_str(), "ON_TRACK" | "BUFFER") {
        if let Some(estimate) = estimate {
            text += &format!(
                " ({} / {} tok 24h used; 30m buffer {} tok / {} steps)",
                fmt_tokens_short(pool.tokens_24h),
                fmt_tokens_short(estimate.tokens_24h),
                fmt_tokens_short(pool.buffer_tokens_30m),
                pool.buffer_steps_30m
            );
        }
    }
    text
}

/// Python `free_pool_line`: the free pool state in the details block.
pub fn free_pool_line(pool: &FreePool) -> String {
    let head = match pool.status.as_str() {
        "FREE" => "open".to_owned(),
        "EXHAUSTED" => format!(
            "empty, resets in {}",
            pool.resets_in.as_deref().unwrap_or("?")
        ),
        "BUFFER" => "buffer reached, using paid Go".to_owned(),
        _ => "disabled".to_owned(),
    };
    let mut line = format!(
        "{head} ({} tok/24h, {} limit hits/24h)",
        fmt_tokens_short(pool.tokens_24h),
        pool.hits_24h
    );
    if !pool.track.is_empty() {
        line += &format!("; 24h track: {}", track_label(&pool.track));
    }
    line
}

/// One dashboard row, shared by the wide table and the mobile cards.
#[derive(Clone)]
pub struct Row {
    pub name: String,
    pub provider: String,
    pub best: Vec<String>,
    pub use_now: Vec<String>,
    pub left: Vec<String>,
    pub resets: Vec<String>,
    pub pace: Vec<String>,
    pub rate: Vec<String>,
    pub rate_burns: Vec<Option<f64>>,
    pub pace_burn: Option<f64>,
    pub left_min: f64,
    pub status: String,
    pub throttle: bool,
}

/// A lane row, or the `Back off` divider that starts a throttled section.
///
/// The divider is a two-word marker, so the size gap between the variants is
/// deliberate: boxing every row would cost an allocation per lane for nothing.
#[allow(clippy::large_enum_variant)]
pub enum RowItem {
    Row(Row),
    Divider(&'static str),
}

/// Python `assemble_rows` result: the ordered rows plus the free pool.
pub struct AssembledRows {
    pub all_rows: Vec<RowItem>,
    pub pool: FreePool,
}

fn best_for(provider: &str, default: &str) -> String {
    lookup(&BEST_FOR, provider)
        .copied()
        .unwrap_or(default)
        .to_owned()
}

/// Builds one row from the caller's already formatted cells.
///
/// Python passes the same ten positional fields to `dict(...)`; keeping the
/// arguments explicit mirrors that call site instead of inventing a builder.
#[allow(clippy::too_many_arguments)]
fn row_of(
    lane: &Lane,
    best: Vec<String>,
    use_now: Vec<String>,
    left: Vec<String>,
    resets: Vec<String>,
    pace: Vec<String>,
    rate: Vec<String>,
    rate_burns: Vec<Option<f64>>,
    pace_burn: Option<f64>,
    left_min: f64,
) -> Row {
    Row {
        name: lane.name.clone(),
        provider: lane.provider.clone(),
        best,
        use_now,
        left,
        resets,
        pace,
        rate,
        rate_burns,
        pace_burn,
        left_min,
        status: lane.status.clone(),
        throttle: lane.status == "THROTTLE",
    }
}

fn push_key(row: &Row) -> (bool, f64, usize) {
    (
        row.pace_burn.is_none(),
        row.pace_burn.unwrap_or(0.0),
        lookup(&THROTTLE_ORDER, &row.provider)
            .copied()
            .unwrap_or(THROTTLE_ORDER.len()),
    )
}

/// Python `assemble_rows`: ordered rows shared by both renderers.
pub fn assemble_rows(state: &State, _plain: bool, debug: bool) -> AssembledRows {
    let go = &state.opencode_go;
    let mut rows = Vec::new();

    for lane in &state.lanes {
        if !lane.available {
            continue;
        }
        if lane.provider == "opendesign" {
            let Some(window) = lane.windows.first() else {
                continue;
            };
            let burn = window.burn_multiple;
            let pace_lines = vec![window_pace_text(window)];
            rows.push(row_of(
                lane,
                vec![best_for("opendesign", "swarm")],
                vec![lane_use_now(lane, state)],
                vec![format!("{} {:.0}%", window.label, window.remaining_pct)],
                vec![reset_display(window)],
                pace_lines,
                vec![day_cell(window)],
                vec![burn],
                burn,
                window.remaining_pct,
            ));
            continue;
        }
        let budget = window_budget(lane);
        if budget.is_empty() {
            continue;
        }
        let burn = lane_pace(lane);
        let low = budget
            .iter()
            .copied()
            .fold(None, |best: Option<&LaneWindow>, window| match best {
                Some(best) if best.remaining_pct <= window.remaining_pct => Some(best),
                _ => Some(window),
            })
            .expect("non-empty budget");
        let best = if lane.provider == "opencode-go" && state.free_pool.status == "FREE" {
            "Paid fallback".to_owned()
        } else {
            best_for(&lane.provider, EM_DASH)
        };
        let left = budget
            .iter()
            .map(|window| format!("{} {:.0}%", window.label, window.remaining_pct))
            .collect();
        let mut pace: Vec<String> = budget
            .iter()
            .map(|window| window_pace_text(window))
            .collect();
        let (rate, rate_burns) = rate_cells(&budget);
        if lane.provider == "opencode-go"
            && debug
            && go.daily_burn_pct.is_some_and(|burn| burn > 3.3)
        {
            pace.push("rolling 24h model spend".to_owned());
        }
        let resets = budget.iter().map(|window| reset_display(window)).collect();
        rows.push(row_of(
            lane,
            vec![best],
            vec![lane_use_now(lane, state)],
            left,
            resets,
            pace,
            rate,
            rate_burns,
            burn,
            low.remaining_pct,
        ));
    }

    let pool = &state.free_pool;
    let is_free = pool.status == "FREE";
    let free_exhausted = !is_free;
    let left_status = if is_free {
        "24h open"
    } else if matches!(pool.status.as_str(), "EXHAUSTED" | "BUFFER") {
        "24h 0%"
    } else {
        "off"
    };
    let free_row = Row {
        name: "oc-free".to_owned(),
        provider: "opencode-free".to_owned(),
        best: vec!["free".to_owned()],
        use_now: vec![(if is_free { "ds-1214-free" } else { EM_DASH }).to_owned()],
        left: vec![left_status.to_owned()],
        resets: vec![pool
            .resets_in
            .as_deref()
            .filter(|text| !text.is_empty())
            .unwrap_or(EM_DASH)
            .to_owned()],
        pace: vec![free_table_pace(pool)],
        rate: vec![EM_DASH.to_owned()],
        rate_burns: vec![None],
        pace_burn: None,
        left_min: if is_free { 100.0 } else { 0.0 },
        status: if pool.status == "BUFFER" {
            "EXHAUSTED".to_owned()
        } else {
            pool.status.clone()
        },
        throttle: false,
    };

    let mut usable: Vec<Row> = rows.iter().filter(|row| !row.throttle).cloned().collect();
    let mut throttled: Vec<Row> = rows.into_iter().filter(|row| row.throttle).collect();
    usable.sort_by(|left, right| cmp_tuple(&push_key(left), &push_key(right)));
    throttled.sort_by(|left, right| cmp_tuple(&push_key(left), &push_key(right)));

    let mut all_rows = Vec::new();
    if !free_exhausted {
        all_rows.push(RowItem::Row(free_row.clone()));
    }
    all_rows.extend(usable.into_iter().map(RowItem::Row));
    if !throttled.is_empty() {
        all_rows.push(RowItem::Divider("throttled"));
        all_rows.extend(throttled.into_iter().map(RowItem::Row));
    }
    if free_exhausted {
        all_rows.push(RowItem::Divider("exhausted"));
        all_rows.push(RowItem::Row(free_row));
    }

    AssembledRows {
        all_rows,
        pool: state.free_pool.clone(),
    }
}

/// Python `detail_lines`: the `--details` block of the wide table.
pub fn detail_lines(state: &State) -> Vec<String> {
    let pool = &state.free_pool;
    let ff_limits = state.free_flash.limits.as_ref();
    let mut out = Vec::new();
    let last_hit = pool
        .last_hit_iso
        .as_deref()
        .map(|stamp| format!("; last hit {stamp}"))
        .unwrap_or_default();
    out.push(format!(
        "  oc-free pool: {}{last_hit}",
        free_pool_line(pool)
    ));
    out.push(format!("  oc-free 24h track: {}", free_track_line(pool)));
    if let Some(limits) = ff_limits {
        let promo = if limits.promo.is_empty() {
            String::new()
        } else {
            format!("; {}", limits.promo)
        };
        out.push(format!(
            "  Free Flash 1214: {}{promo}",
            free_flash_limits_summary(Some(limits)).unwrap_or_else(|| "limits unknown".to_owned())
        ));
    }
    for lane in &state.lanes {
        if !lane.available {
            continue;
        }
        out.push(format!("  {} ({})", lane.name, lane.status));
        if lane.provider == "opendesign" {
            let disc = &state.opendesign;
            out.push(format!(
                "    role: Primary swarm / ds-1214 \u{b7} model {OPENDESIGN_ECO}"
            ));
            out.push(
                "    plan: US$290/mo Coding Plan \u{b7} US$74/7d Eco pool \u{b7} no 5h rolling cap \u{b7} 20 concurrent"
                    .to_owned(),
            );
            out.push("    top credits: US$20/mo window-free separate wallet".to_owned());
            out.push(
                "    cost: US$16 mo1 (CA$23.99 billed) / US$20 reg (CA$29.99 billed)".to_owned(),
            );
            let pool_7d = if disc.pool_7d_usd == 0.0 {
                OPENDESIGN_POOL_7D_USD
            } else {
                disc.pool_7d_usd
            };
            out.push(format!(
                "    local 7d opendesign/* spend: ${:.2}/${:.0} (manual check; local estimate, not server %)",
                disc.spend_7d_usd,
                pool_7d,
            ));
            continue;
        }
        for window in &lane.windows {
            let extra = match window.spent.as_deref() {
                Some(spent) if !spent.is_empty() => format!(" [{spent}]"),
                _ => String::new(),
            };
            let resets_at = window.resets_at.as_deref().unwrap_or(EM_DASH);
            out.push(format!(
                "    {:<7} {:>3.0}%  {:<9} {:<28} {:<22} {}{extra}",
                window.label,
                window.remaining_pct,
                window.resets_in,
                fmt_sustain(window),
                pace_text(window.burn_multiple),
                resets_at,
            ));
        }
    }
    out
}

fn status_text(status: &str) -> &str {
    lookup(&STATUS_TEXT, status).copied().unwrap_or(status)
}

fn asc(value: &str, plain: bool) -> String {
    if plain {
        value.replace(EM_DASH, "-")
    } else {
        value.to_owned()
    }
}

fn span_of(values: Vec<f64>) -> (Option<f64>, Option<f64>) {
    let mut low: Option<f64> = None;
    let mut high: Option<f64> = None;
    for value in values {
        low = Some(low.map_or(value, |best| best.min(value)));
        high = Some(high.map_or(value, |best| best.max(value)));
    }
    (low, high)
}

/// Python `render_wide`: the aligned table with optional details and bench.
pub fn render_wide(
    state: &State,
    plain: bool,
    color: bool,
    details: bool,
    debug: bool,
    compact: bool,
) -> String {
    let icon = |glyph: &str, fallback: &str| -> String {
        if plain {
            fallback.to_owned()
        } else {
            glyph.to_owned()
        }
    };
    let box_char = if plain { "-" } else { "\u{2500}" };
    let mut out: Vec<String> = Vec::new();

    let mut alerts: Vec<&str> = Vec::new();
    for warning in &state.warnings {
        if warning.text.starts_with("THROTTLE ") {
            continue;
        }
        alerts.push(&warning.text);
    }
    if !alerts.is_empty() {
        out.push(paint(
            &format!("{} Critical", icon("\u{26a0}\u{fe0f}", "!")),
            Some("bold"),
            plain,
            color,
        ));
        for text in alerts {
            let glyph = icon("\u{26a0}\u{fe0f}", "!");
            out.push(format!(
                "  {}",
                paint(
                    &(pad(&glyph, 2, false) + " " + text),
                    Some("yellow"),
                    plain,
                    color
                )
            ));
        }
        out.push(String::new());
    }

    let heads: [&[&str]; 8] = [
        &["Lane"],
        &["Best for"],
        &["Use now"],
        &["Left"],
        &["Resets"],
        &["Pace", "tok/24h"],
        &["Burn"],
        &["Status"],
    ];
    let gap = if compact { " " } else { "  " };
    let assembled = assemble_rows(state, plain, debug);
    let all_rows = &assembled.all_rows;

    let mut cells: Vec<[Vec<String>; 8]> = Vec::new();
    for item in all_rows {
        let RowItem::Row(row) = item else {
            continue;
        };
        let advance = |line: &str| abbrev_ds(&asc(line, plain));
        cells.push([
            vec![advance(&row.name)],
            row.best.iter().map(|line| advance(line)).collect(),
            row.use_now.iter().map(|line| advance(line)).collect(),
            row.left.iter().map(|line| advance(line)).collect(),
            row.resets.iter().map(|line| advance(line)).collect(),
            row.pace.iter().map(|line| advance(line)).collect(),
            row.rate.iter().map(|line| advance(line)).collect(),
            vec![status_text(&row.status).to_owned()],
        ]);
    }

    let mut widths: Vec<usize> = Vec::with_capacity(heads.len());
    for (index, head) in heads.iter().enumerate() {
        let mut candidates: Vec<&str> = head.to_vec();
        for row in &cells {
            candidates.extend(row[index].iter().map(String::as_str));
        }
        widths.push(candidates.into_iter().map(dwidth).max().unwrap_or(0));
    }

    let value_rows: Vec<&Row> = all_rows
        .iter()
        .filter_map(|item| match item {
            RowItem::Row(row) => Some(row),
            RowItem::Divider(_) => None,
        })
        .collect();
    let (left_lo, left_hi) = span_of(
        value_rows
            .iter()
            .flat_map(|row| row.left.iter().filter_map(|line| cell_pct(line)))
            .collect(),
    );
    let (burn_lo, burn_hi) = span_of(
        value_rows
            .iter()
            .flat_map(|row| row.rate.iter().filter_map(|line| cell_pct(line)))
            .collect(),
    );
    let (reset_lo, reset_hi) = span_of(
        value_rows
            .iter()
            .flat_map(|row| {
                row.resets
                    .iter()
                    .filter_map(|line| cell_duration_hours(line))
            })
            .collect(),
    );

    let head_height = heads.iter().map(|head| head.len()).max().unwrap_or(0);
    for line_index in 0..head_height {
        let mut line = String::from("  ");
        line += &heads
            .iter()
            .enumerate()
            .map(|(index, head)| {
                pad(
                    head.get(line_index).copied().unwrap_or(""),
                    widths[index],
                    false,
                )
            })
            .collect::<Vec<String>>()
            .join(gap);
        out.push(paint(line.trim_end(), Some("dim"), plain, color));
    }
    let divider = String::from("  ")
        + &widths
            .iter()
            .map(|width| box_char.repeat(*width))
            .collect::<Vec<String>>()
            .join(gap);
    out.push(paint(&divider, Some("dim"), plain, color));

    let divider_width = widths.iter().sum::<usize>() + gap.chars().count() * (widths.len() - 1);
    let mut row_cells = cells.iter();
    for item in all_rows {
        let row = match item {
            RowItem::Row(row) => row,
            RowItem::Divider(section) => {
                let label = format!(" {} Back off {} {section} ", icon(FIRE, "!"), box_char);
                let remaining = divider_width.saturating_sub(dwidth(&label));
                let left_dash = remaining / 2;
                let right_dash = remaining - left_dash;
                out.push(
                    String::from("  ")
                        + &paint(
                            &(box_char.repeat(left_dash) + &label + &box_char.repeat(right_dash)),
                            Some("red"),
                            plain,
                            color,
                        ),
                );
                continue;
            }
        };
        let specs = row_cells.next().expect("one spec per value row");
        let left_style = if row.left_min >= 50.0 {
            "green"
        } else if row.left_min >= 20.0 {
            "yellow"
        } else {
            "red"
        };
        let status_color = lookup(&STATUS_COLOR, &row.status).copied();
        let rate_burns: &[Option<f64>] = if row.rate_burns.is_empty() {
            &[None]
        } else {
            &row.rate_burns
        };
        let row_height = specs.iter().map(Vec::len).max().unwrap_or(0);
        for line_index in 0..row_height {
            let mut line_cells: Vec<String> = Vec::new();
            for (index, cells) in specs.iter().enumerate() {
                let text = cells.get(line_index).map(String::as_str).unwrap_or("");
                let pad_len = widths[index].saturating_sub(dwidth(text));
                let padding = " ".repeat(pad_len);
                let style = if !plain && color && !text.is_empty() {
                    let burn = rate_burns.get(line_index).copied().flatten();
                    match index {
                        3 => scale_style(cell_pct(text), left_lo, left_hi, Some(left_style)),
                        4 => scale_style(cell_duration_hours(text), reset_lo, reset_hi, None),
                        5 => pace_cell_color(text, burn.or(row.pace_burn)),
                        6 => scale_style(cell_pct(text), burn_lo, burn_hi, pace_color(burn)),
                        7 => status_color.map(str::to_owned),
                        _ => None,
                    }
                } else {
                    None
                };
                match style {
                    Some(style) => {
                        line_cells.push(paint(text, Some(style.as_str()), plain, color) + &padding)
                    }
                    None => line_cells.push(text.to_owned() + &padding),
                }
            }
            out.push(
                (String::from("  ") + &line_cells.join(gap))
                    .trim_end()
                    .to_owned(),
            );
        }
    }

    if details {
        out.push(String::new());
        out.push(paint("Details", Some("bold"), plain, color));
        out.extend(detail_lines(state));
    }

    if debug {
        let painter = |text: &str, style: Option<&str>| paint(text, style, plain, color);
        let kimi_lines = crate::bench::render_kimi(state, false, plain, color, &painter);
        if !kimi_lines.is_empty() {
            out.push(String::new());
            out.extend(kimi_lines);
        }
    }

    let text = abbrev_ds(&out.join("\n"));
    if color && !plain {
        return text
            .split('\n')
            .map(|line| format!("{TERMINAL_BASE}{line}{TERMINAL_RESET}"))
            .collect::<Vec<String>>()
            .join("\n");
    }
    text
}

/// Python `render`: the wide table when it fits, else compact, else phone cards.
pub fn render(
    state: &State,
    plain: bool,
    color: bool,
    details: bool,
    debug: bool,
    width: Option<u16>,
) -> String {
    let text = render_wide(state, plain, color, details, debug, false);
    let longest = |rendered: &str| {
        rendered
            .split('\n')
            .map(|line| dwidth(&strip_ansi(line)))
            .max()
            .unwrap_or(0)
    };
    if let Some(width) = width.filter(|width| *width != 0) {
        let width = width as usize;
        if longest(&text) > width {
            let compact = render_wide(state, plain, color, details, debug, true);
            if longest(&compact) <= width {
                return compact;
            }
            return crate::mobile::render_mobile(state, width as u16, plain, color, details, debug);
        }
    }
    text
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
