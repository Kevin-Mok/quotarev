//! Row assembly and card helpers for the phone-width renderer, split out of
//! `src/mobile.rs` by card `split-mobile`.

use std::cmp::Ordering;

use super::{BULLET, DASH, TERMINAL_BASE, TERMINAL_RESET};
use crate::types::{FreePool, Lane, LaneWindow, State};

/// Model ids the routing rows name.
pub(super) const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
pub(super) const ZAI: &str = "zai-coding-plan/glm-5.4";
pub(super) const OPENDESIGN_ECO: &str = "opendesign/deepseek-v4.1-flash-eco";
pub(super) const OPENDESIGN_POOL_7D_USD: f64 = 74.0;

/// Session windows are every non-weekly quota window.
pub(super) const SESSION_IDS: [&str; 5] = [
    "five_hour",
    "rolling",
    "gemini_5h",
    "claude_gpt_5h",
    "gemini_argon_5h",
];

/// Truecolor SGR fragment for a style name, or the raw fragment unchanged.
pub(super) fn ansi(style: &str) -> &str {
    match style {
        "green" => "38;2;57;211;83",
        "yellow" => "38;2;227;179;65",
        "orange" => "38;2;255;150;60",
        "red" => "38;2;255;107;107",
        "cyan" => "38;2;88;166;255",
        "dim" => "38;2;139;148;158",
        "bold" => "1;38;2;230;237;243",
        _ => style,
    }
}

/// Python `paint`: an empty or absent style stays plain.
pub(super) fn paint(text: &str, style: Option<&str>, plain: bool, color: bool) -> String {
    match style {
        Some(style) if !plain && color && !style.is_empty() => {
            format!(
                "\x1b[{}m{}{}{}",
                ansi(style),
                text,
                TERMINAL_RESET,
                TERMINAL_BASE
            )
        }
        _ => text.to_string(),
    }
}

pub(super) fn icon<'a>(glyph: &'a str, fallback: &'a str, plain: bool) -> &'a str {
    if plain {
        fallback
    } else {
        glyph
    }
}

pub(super) fn asc(value: &str, plain: bool) -> String {
    if plain {
        value.replace(DASH, "-")
    } else {
        value.to_string()
    }
}

pub(super) fn status_text(status: &str) -> String {
    match status {
        "USE NOW (EXPIRING)" => "Use now",
        "SURPLUS" => "Surplus",
        "ON PACE" => "On pace",
        "THROTTLE" => "Throttle",
        "INFO" => "Info",
        "NO DATA" => "No data",
        "UNKNOWN" => "Unknown",
        "FREE" => "Use first",
        "EXHAUSTED" => "Exhausted",
        "DISABLED" => "Disabled",
        "BUFFER" => "Buffer",
        other => other,
    }
    .to_lowercase()
}

pub(super) fn status_glyph(status: &str) -> &'static str {
    match status {
        "USE NOW (EXPIRING)" => "\u{1f7e2}",
        "SURPLUS" => "\u{1f4b0}",
        "ON PACE" => "\u{1f7e9}",
        "THROTTLE" => "\u{1f525}",
        "INFO" => "\u{2139}\u{fe0f}",
        "NO DATA" | "UNKNOWN" => "\u{2754}",
        "FREE" => "\u{1f193}",
        "EXHAUSTED" => "\u{26d4}",
        "DISABLED" => "\u{2754}",
        "BUFFER" => "\u{26a0}\u{fe0f}",
        _ => "",
    }
}

pub(super) fn status_color(status: &str) -> Option<&'static str> {
    match status {
        "USE NOW (EXPIRING)" | "SURPLUS" | "ON PACE" | "FREE" => Some("green"),
        "THROTTLE" | "EXHAUSTED" => Some("red"),
        "INFO" => Some("cyan"),
        "NO DATA" | "UNKNOWN" | "DISABLED" | "BUFFER" => Some("yellow"),
        _ => None,
    }
}

/// Python `%g` for the handful of token counts the details block prints.
pub(super) fn fmt_g(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let exp = value.abs().log10().floor() as i32;
    if (-4..6).contains(&exp) {
        let precision = (5 - exp).max(0) as usize;
        let mut text = format!("{value:.precision$}");
        if text.contains('.') {
            text = text.trim_end_matches('0').trim_end_matches('.').to_string();
        }
        return text;
    }
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
    let exponent: i32 = exponent.parse().unwrap_or(0);
    format!(
        "{mantissa}e{}{:02}",
        if exponent < 0 { '-' } else { '+' },
        exponent.abs()
    )
}

/// Python `_fmt_token_count`: `None` stays `None`, 2M prints `2M`, 131072 `131.072k`.
pub(super) fn fmt_token_count(value: Option<i64>) -> Option<String> {
    let value = value?;
    if value >= 1_000_000 && value % 1_000_000 == 0 {
        return Some(format!("{}M", fmt_g(value as f64 / 1_000_000.0)));
    }
    if value >= 1000 {
        return Some(format!("{}k", fmt_g(value as f64 / 1000.0)));
    }
    Some(value.to_string())
}

/// Python `_fmt_tokens_short`: `1.2M`, floored `12k`, or the raw count.
pub(super) fn fmt_tokens_short(value: i64) -> String {
    if value >= 1_000_000 {
        return format!("{:.1}M", value as f64 / 1_000_000.0);
    }
    if value >= 1000 {
        return format!("{}k", value.div_euclid(1000));
    }
    value.to_string()
}

/// Python `"{:,.0f}"`: round first, then group the integer digits.
pub(super) fn fmt_grouped0(value: f64) -> String {
    let rounded = format!("{value:.0}");
    let negative = rounded.starts_with('-');
    let digits = rounded.trim_start_matches('-');
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    if negative {
        format!("-{grouped}")
    } else {
        grouped
    }
}

/// Hourly equivalent of a %/day allowance, precision scaled to size.
pub(super) fn pct_per_hour(daily_pct: f64) -> String {
    let hourly = daily_pct / 24.0;
    if hourly >= 1.0 {
        format!("{hourly:.1}")
    } else if hourly >= 0.01 {
        format!("{hourly:.2}")
    } else {
        format!("{hourly:.3}")
    }
}

/// Daily allowance with its hourly equivalent: `0.9%/d · 0.04%/h`.
pub(super) fn allowance_text(daily_pct: f64) -> String {
    format!("{daily_pct:.1}%/d{BULLET}{}%/h", pct_per_hour(daily_pct))
}

/// Python `pace_text`: `slow 0.4x`, `on pace 1.1x`, `2.5x fast`.
pub(super) fn pace_text(burn: Option<f64>) -> String {
    let Some(burn) = burn else {
        return DASH.to_string();
    };
    if burn < 0.85 {
        return format!("slow {burn:.1}x");
    }
    if burn <= 1.25 {
        return format!("on pace {burn:.1}x");
    }
    if burn < 10.0 {
        format!("{burn:.1}x fast")
    } else {
        format!("{burn:.0}x fast")
    }
}

/// Python `pace_advice`: `full headroom`, `push 3.9x`, `hold`, `ease off`.
pub(super) fn pace_advice(burn: Option<f64>) -> Option<String> {
    let burn = burn?;
    if burn < 0.85 {
        if burn <= 0.0 {
            return Some("full headroom".to_string());
        }
        let room = 1.0 / burn;
        let room_text = if room < 10.0 {
            format!("{room:.1}x")
        } else {
            format!("{room:.0}x")
        };
        return Some(format!("push {room_text}"));
    }
    if burn <= 1.25 {
        return Some("hold".to_string());
    }
    Some("ease off".to_string())
}

/// Per-window push rate: `push 3.9x`, `full headroom`, or `2.5x fast`.
pub(super) fn window_pace_text(metric: &LaneWindow) -> String {
    let burn = metric.burn_multiple;
    if burn.is_some() && burn.unwrap_or(0.0) < 0.85 {
        return pace_advice(burn).unwrap_or_else(|| DASH.to_string());
    }
    pace_text(burn)
}

/// Python `reset_display`: drop the `in ` prefix so the cell reads `2h 4m`.
pub(super) fn reset_display(metric: &LaneWindow) -> String {
    match metric.resets_in.strip_prefix("in ") {
        Some(rest) => rest.to_string(),
        None => metric.resets_in.clone(),
    }
}

/// Python `lane_pace`: the lane's worst non-INFO burn multiple.
pub(super) fn lane_pace(lane: &Lane) -> Option<f64> {
    lane.windows
        .iter()
        .filter(|metric| metric.status != "INFO")
        .filter_map(|metric| metric.burn_multiple)
        .fold(None, |worst, burn| {
            Some(worst.map_or(burn, |current: f64| current.max(burn)))
        })
}

/// Python `WINDOW_DAYS`.
pub(super) fn window_days(id: &str) -> Option<f64> {
    match id {
        "seven_day" | "weekly" | "gemini_weekly" | "claude_gpt_weekly" | "gemini_argon_weekly" => {
            Some(7.0)
        }
        "monthly" | "window:720h" => Some(30.0),
        _ => None,
    }
}

/// Python `allowance_window`: the lane's longest window that has a budget.
pub(super) fn allowance_window<'a>(metrics: &[&'a LaneWindow]) -> Option<&'a LaneWindow> {
    let mut best: Option<&LaneWindow> = None;
    for metric in metrics {
        let Some(days) = window_days(&metric.id) else {
            continue;
        };
        if metric.days_left.is_none() || metric.sustain_pct_day.is_none() {
            continue;
        }
        match best {
            Some(current) if window_days(&current.id).unwrap_or(0.0) >= days => {}
            _ => best = Some(metric),
        }
    }
    best
}

/// Remaining %/day budget for the lane's longest window until reset.
pub(super) fn lane_daily_allowance(lane: &Lane) -> Option<f64> {
    let visible: Vec<&LaneWindow> = lane
        .windows
        .iter()
        .filter(|metric| metric.status != "INFO")
        .collect();
    allowance_window(&visible).and_then(|window| window.sustain_pct_day)
}

/// Python `short_model`: drop the provider prefix when it is the lane's own.
pub(super) fn short_model(model: &str, provider: &str) -> String {
    let prefix = match provider {
        "claude" => "claude",
        "zai" => "zai-coding-plan",
        "opencode-go" => "opencode-go",
        "opendesign" => "opendesign",
        "codex" => "openai",
        _ => return model.to_string(),
    };
    match model.strip_prefix(&format!("{prefix}/")) {
        Some(rest) => rest.to_string(),
        None => model.to_string(),
    }
}

/// Python `lane_use_now`: the model a lane would switch to right now.
pub(super) fn lane_use_now(lane: &Lane, state: &State) -> String {
    let model = match lane.provider.as_str() {
        "claude" => {
            if state.roles.planning.command.contains("opus") {
                "claude/opus"
            } else {
                "claude/sonnet"
            }
        }
        "zai" => ZAI,
        "opencode-go" => GO_FLASH,
        "opendesign" => OPENDESIGN_ECO,
        "codex" => state.codex.model.as_deref().unwrap_or("codex"),
        "agy" => "gemini-helium-low",
        _ => return DASH.to_string(),
    };
    short_model(model, &lane.provider)
}

/// Python `window_budget`: session windows first, throttled lanes deepest burn first.
pub(super) fn window_budget(lane: &Lane) -> Vec<&LaneWindow> {
    let mut wins: Vec<&LaneWindow> = lane
        .windows
        .iter()
        .filter(|metric| metric.status != "INFO")
        .collect();
    if wins.is_empty() {
        return wins;
    }
    if lane.status == "THROTTLE" {
        wins.sort_by(|left, right| {
            let left_burn = left.burn_multiple;
            let right_burn = right.burn_multiple;
            left_burn
                .is_none()
                .cmp(&right_burn.is_none())
                .then(
                    (-left_burn.unwrap_or(0.0))
                        .partial_cmp(&-right_burn.unwrap_or(0.0))
                        .unwrap_or(Ordering::Equal),
                )
                .then((!is_session(&left.id)).cmp(&!is_session(&right.id)))
                .then(
                    left.remaining_pct
                        .partial_cmp(&right.remaining_pct)
                        .unwrap_or(Ordering::Equal),
                )
        });
    } else {
        wins.sort_by(|left, right| {
            (!is_session(&left.id)).cmp(&!is_session(&right.id)).then(
                left.remaining_pct
                    .partial_cmp(&right.remaining_pct)
                    .unwrap_or(Ordering::Equal),
            )
        });
    }
    wins
}

/// Python `SESSION_IDS` membership.
pub(super) fn is_session(id: &str) -> bool {
    SESSION_IDS.contains(&id)
}

/// Python `THROTTLE_ORDER.get(provider, len(THROTTLE_ORDER))`.
pub(super) fn throttle_order(provider: &str) -> usize {
    match provider {
        "opencode-go" => 0,
        "codex" => 1,
        "zai" => 2,
        "opendesign" => 3,
        _ => THROTTLE_ORDER_LEN,
    }
}

pub(super) const THROTTLE_ORDER_LEN: usize = 4;

/// Python `TRACK_LABELS`.
pub(super) fn track_label(track: &str) -> &str {
    match track {
        "ON_TRACK" => "on track",
        "BUFFER" => "buffer reached",
        "UNKNOWN" => "unknown (no limit history yet)",
        other => other,
    }
}

/// Python `free_table_pace`: `1.2M/3M`, `12k tok/24h`, or `—`.
pub(super) fn free_table_pace(pool: &FreePool) -> String {
    let used = fmt_tokens_short(pool.tokens_24h);
    if let Some(estimate) = &pool.limit_estimate {
        return format!("{used}/{}", fmt_tokens_short(estimate.tokens_24h));
    }
    if pool.tokens_24h == 0 && !pool.checked {
        return DASH.to_string();
    }
    format!("{used} tok/24h")
}

/// Python `free_flash_limits_summary`; `None` limits are handled by the caller.
pub(super) fn free_flash_limits_summary(limits: &crate::types::FlashLimits) -> String {
    let mut parts = Vec::new();
    if let Some(context) = fmt_token_count(limits.context) {
        parts.push(format!("{context} ctx"));
    }
    if let Some(output) = fmt_token_count(limits.output) {
        parts.push(format!("{output} out"));
    }
    if parts.is_empty() {
        "no published rate cap".to_string()
    } else {
        format!("{}; no published rate cap", parts.join(" / "))
    }
}

/// Python `free_track_line`: the 24h track state plus tokens used.
pub(super) fn free_track_line(pool: &FreePool) -> String {
    let mut text = track_label(&pool.track).to_string();
    let tracked = pool.track == "ON_TRACK" || pool.track == "BUFFER";
    if let (true, Some(estimate)) = (tracked, pool.limit_estimate.as_ref()) {
        text += &format!(
            " ({} / {} tok 24h used; 30m buffer {} tok / {} steps)",
            fmt_tokens_short(pool.tokens_24h),
            fmt_tokens_short(estimate.tokens_24h),
            fmt_tokens_short(pool.buffer_tokens_30m),
            pool.buffer_steps_30m
        );
    }
    text
}

/// Python `free_pool_line`: open / empty / buffer / disabled, plus track.
pub(super) fn free_pool_line(pool: &FreePool) -> String {
    let head = match pool.status.as_str() {
        "FREE" => "open".to_string(),
        "EXHAUSTED" => format!(
            "empty, resets in {}",
            pool.resets_in
                .as_deref()
                .filter(|text| !text.is_empty())
                .unwrap_or("?")
        ),
        "BUFFER" => "buffer reached, using paid Go".to_string(),
        _ => "disabled".to_string(),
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

/// Python `fmt_sustain`: the window's sustainable budget next to its reset.
pub(super) fn fmt_sustain(metric: &LaneWindow) -> String {
    if is_session(&metric.id) {
        return "-".to_string();
    }
    if let Some(absolute) = metric.sustain_abs_day {
        return match metric.unit.as_deref() {
            Some("$") => format!("${absolute:.2}/day"),
            _ => format!("{} cr/day", fmt_grouped0(absolute)),
        };
    }
    match metric.sustain_pct_day {
        None => "-".to_string(),
        Some(pct) => format!("{pct:.1}%/day"),
    }
}

/// The lane behind a card row; the free pool is a synthetic `oc-free` lane.
#[derive(Clone, Copy)]
pub(super) enum LaneRef<'a> {
    Lane(&'a Lane),
    Free,
}

impl LaneRef<'_> {
    pub(super) fn provider(&self) -> &str {
        match self {
            LaneRef::Lane(lane) => &lane.provider,
            LaneRef::Free => "opencode-free",
        }
    }

    pub(super) fn name(&self) -> &str {
        match self {
            LaneRef::Lane(lane) => &lane.name,
            LaneRef::Free => "oc-free",
        }
    }
}

/// One dashboard row, trimmed to the fields the mobile card reads.
pub(super) struct Row<'a> {
    pub(super) lane: LaneRef<'a>,
    pub(super) left: Vec<String>,
    pub(super) resets: Vec<String>,
    pub(super) pace: Vec<String>,
    pub(super) pace_burn: Option<f64>,
    pub(super) left_min: f64,
    pub(super) status: String,
    pub(super) throttle: bool,
}

/// A row or the divider that starts the back-off section.
pub(super) enum Assembled<'a> {
    Divider(&'static str),
    Row(Row<'a>),
}

/// Python `push_key`: lowest burn first, then provider throttle order.
pub(super) fn push_key(row: &Row<'_>) -> (bool, f64, usize) {
    (
        row.pace_burn.is_none(),
        row.pace_burn.unwrap_or(0.0),
        throttle_order(row.lane.provider()),
    )
}

/// Python `assemble_rows`, trimmed to the fields `render_mobile` reads.
pub(super) fn assemble_rows<'a>(state: &'a State, debug: bool) -> Vec<Assembled<'a>> {
    let mut rows: Vec<Row<'a>> = Vec::new();
    for lane in &state.lanes {
        if !lane.available {
            continue;
        }
        if lane.provider == "opendesign" {
            let window = &lane.windows[0];
            rows.push(Row {
                lane: LaneRef::Lane(lane),
                left: vec![format!("{} {:.0}%", window.label, window.remaining_pct)],
                resets: vec![reset_display(window)],
                pace: vec![window_pace_text(window)],
                pace_burn: window.burn_multiple,
                left_min: window.remaining_pct,
                status: lane.status.clone(),
                throttle: lane.status == "THROTTLE",
            });
            continue;
        }
        let budget = window_budget(lane);
        if budget.is_empty() {
            continue;
        }
        let burn = lane_pace(lane);
        let low = budget.iter().copied().fold(budget[0], |lowest, metric| {
            if metric.remaining_pct < lowest.remaining_pct {
                metric
            } else {
                lowest
            }
        });
        let mut pace = budget
            .iter()
            .map(|metric| window_pace_text(metric))
            .collect::<Vec<String>>();
        if lane.provider == "opencode-go"
            && debug
            && state
                .opencode_go
                .daily_burn_pct
                .map(|burn| burn > 3.3)
                .unwrap_or(false)
        {
            pace.push("rolling 24h model spend".to_string());
        }
        rows.push(Row {
            lane: LaneRef::Lane(lane),
            left: budget
                .iter()
                .map(|metric| format!("{} {:.0}%", metric.label, metric.remaining_pct))
                .collect(),
            resets: budget.iter().map(|metric| reset_display(metric)).collect(),
            pace,
            pace_burn: burn,
            left_min: low.remaining_pct,
            status: lane.status.clone(),
            throttle: lane.status == "THROTTLE",
        });
    }

    let pool = &state.free_pool;
    let is_free = pool.status == "FREE";
    let free_exhausted = !is_free;
    let free_left = if is_free {
        "24h open"
    } else if pool.status == "EXHAUSTED" || pool.status == "BUFFER" {
        "24h 0%"
    } else {
        "off"
    };
    let free_row = Row {
        lane: LaneRef::Free,
        left: vec![free_left.to_string()],
        resets: vec![match &pool.resets_in {
            Some(text) if !text.is_empty() => text.clone(),
            _ => DASH.to_string(),
        }],
        pace: vec![free_table_pace(pool)],
        pace_burn: None,
        left_min: if is_free { 100.0 } else { 0.0 },
        status: if pool.status == "BUFFER" {
            "EXHAUSTED".to_string()
        } else {
            pool.status.clone()
        },
        throttle: false,
    };

    let mut free_row = Some(free_row);
    let mut usable: Vec<Row<'a>> = rows
        .iter()
        .filter(|row| !row.throttle)
        .map(clone_row)
        .collect();
    let mut throttled: Vec<Row<'a>> = rows
        .iter()
        .filter(|row| row.throttle)
        .map(clone_row)
        .collect();
    usable.sort_by(|left, right| {
        push_key(left)
            .partial_cmp(&push_key(right))
            .unwrap_or(Ordering::Equal)
    });
    throttled.sort_by(|left, right| {
        push_key(left)
            .partial_cmp(&push_key(right))
            .unwrap_or(Ordering::Equal)
    });

    let mut all_rows: Vec<Assembled<'a>> = Vec::new();
    if !free_exhausted {
        all_rows.push(Assembled::Row(
            free_row.take().expect("free row built above"),
        ));
    }
    all_rows.extend(usable.into_iter().map(Assembled::Row));
    if !throttled.is_empty() {
        all_rows.push(Assembled::Divider("throttled"));
        all_rows.extend(throttled.into_iter().map(Assembled::Row));
    }
    if free_exhausted {
        all_rows.push(Assembled::Divider("exhausted"));
        all_rows.push(Assembled::Row(
            free_row.take().expect("free row built above"),
        ));
    }
    all_rows
}

/// Clones a row so the sorted lists can own it while the source stays intact.
pub(super) fn clone_row<'a>(row: &Row<'a>) -> Row<'a> {
    Row {
        lane: row.lane,
        left: row.left.clone(),
        resets: row.resets.clone(),
        pace: row.pace.clone(),
        pace_burn: row.pace_burn,
        left_min: row.left_min,
        status: row.status.clone(),
        throttle: row.throttle,
    }
}

/// Python `detail_lines`: the `--details` block, trimmed for the card.
pub(super) fn detail_lines(
    state: &State,
    pool: &FreePool,
    ff_limits: Option<&crate::types::FlashLimits>,
) -> Vec<String> {
    let mut out = Vec::new();
    out.push(format!(
        "  oc-free pool: {}{}",
        free_pool_line(pool),
        match &pool.last_hit_iso {
            Some(last_hit) => format!("; last hit {last_hit}"),
            None => String::new(),
        }
    ));
    out.push(format!("  oc-free 24h track: {}", free_track_line(pool)));
    if let Some(limits) = ff_limits {
        out.push(format!(
            "  Free Flash 1214: {}{}",
            free_flash_limits_summary(limits),
            if limits.promo.is_empty() {
                String::new()
            } else {
                format!("; {}", limits.promo)
            }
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
                "    plan: US$290/mo Coding Plan \u{b7} US$74/7d Eco pool \u{b7} \
                 no 5h rolling cap \u{b7} 20 concurrent"
                    .to_string(),
            );
            out.push("    top credits: US$20/mo window-free separate wallet".to_string());
            out.push(
                "    cost: US$16 mo1 (CA$23.99 billed) / US$20 reg (CA$29.99 billed)".to_string(),
            );
            let spend = if disc.spend_7d_usd != 0.0 {
                disc.spend_7d_usd
            } else {
                0.0
            };
            let pool_usd = if disc.pool_7d_usd != 0.0 {
                disc.pool_7d_usd
            } else {
                OPENDESIGN_POOL_7D_USD
            };
            out.push(format!(
                "    local 7d opendesign/* spend: ${spend:.2}/${pool_usd:.0} \
                 (manual check; local estimate, not server %)"
            ));
            continue;
        }
        for metric in &lane.windows {
            let extra = match &metric.spent {
                Some(spent) => format!(" [{spent}]"),
                None => String::new(),
            };
            out.push(format!(
                "    {:<7} {:>3.0}%  {:<9} {:<28} {:<22} {}{}",
                metric.label,
                metric.remaining_pct,
                metric.resets_in,
                fmt_sustain(metric),
                pace_text(metric.burn_multiple),
                metric.resets_at.as_deref().unwrap_or(DASH),
                extra
            ));
        }
    }
    out
}
