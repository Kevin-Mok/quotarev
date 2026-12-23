//! Row assembly, lane and window helpers, and the `--details` block for the
//! table renderer. Split out of `render.rs` by card `split-render` with no
//! behavior change.

use crate::types::{FlashLimits, FreePool, Lane, LaneWindow, State};

use super::lookup;
use super::text::{commas, fmt_g, pct_per_hour, EM_DASH};

const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
const OPENDESIGN_ECO: &str = "opendesign/deepseek-v4.1-flash-eco";
const ZAI: &str = "zai-coding-plan/glm-5.4";
const OPENDESIGN_POOL_7D_USD: f64 = 74.0;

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

pub(super) fn status_text(status: &str) -> &str {
    lookup(&STATUS_TEXT, status).copied().unwrap_or(status)
}

pub(super) fn span_of(values: Vec<f64>) -> (Option<f64>, Option<f64>) {
    let mut low: Option<f64> = None;
    let mut high: Option<f64> = None;
    for value in values {
        low = Some(low.map_or(value, |best| best.min(value)));
        high = Some(high.map_or(value, |best| best.max(value)));
    }
    (low, high)
}
