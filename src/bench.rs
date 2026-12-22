//! Model benchmark and its rendered lines, ported from
//! `dot_local/bin/ai_pace_benchmark.py`.
//!
//! `build_kimi_bench` reads the recorded workload/quota payloads; it never
//! touches a database. `render_kimi` keeps Python's strings, separators and
//! 120-column wrapping.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use serde_json::Value;

use crate::types::{
    BenchSession, BenchmarkReplay, Fx, Guardrail, GuardrailThresholds, KimiBench, MinimaxBench,
    Plan, PlanReplayKimi, PlanReplayMinimax, PlanWindow, PlanWindows, Plans, QuotaRemaining, Rates,
    RollingCaps, Spend, State, Tokens, UsageWindow, Workload,
};

pub const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
pub const FREE_FLASH: &str = "opencode/deepseek-v4.1-flash-free";
pub const KIMI_MODEL: &str = "opencode-go/kimi-k3.1-pro";
pub const MINIMAX_M4: &str = "opencode-go/minimax-m4";

const KIMI_RATES: Rates = Rates {
    input: 2.00,
    cache_read: 0.20,
    cache_write: 2.00,
    output: 10.00,
};
const MINIMAX_RATES: Rates = Rates {
    input: 0.80,
    cache_read: 0.05,
    cache_write: 0.80,
    output: 3.10,
};
const DEEPSEEK_FLASH_RATES: Rates = Rates {
    input: 0.15,
    cache_read: 0.003,
    cache_write: 0.15,
    output: 0.60,
};
const USD_CAD_FX: f64 = 1.4425;
const HST_RATE: f64 = 0.13;

const KIMI_SESSIONS: [(&str, i64, f64); 3] = [
    ("15-turn slice", 58_000, 0.29),
    ("25-turn interactive", 84_000, 0.53),
    ("50-turn marathon", 149_000, 1.36),
];
const MINIMAX_SESSIONS: [(&str, i64, f64); 3] = [
    ("15-turn slice", 58_000, 0.08),
    ("25-turn interactive", 84_000, 0.15),
    ("50-turn marathon", 149_000, 0.39),
];

/// One subscription plan's static economics.
struct PlanSpec {
    name: &'static str,
    monthly_usd: f64,
    cad_monthly: f64,
    monthly_pool_usd: f64,
    weekly_pool_usd: f64,
    five_hour_pool_usd: f64,
    daily_ceiling_usd: f64,
    monthly_requests: i64,
    weekly_requests: i64,
    five_hour_requests: i64,
    upgrade_cad: Option<f64>,
}

/// Python `round(value, digits)` by way of decimal formatting.
fn py_round(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap_or(value)
}

/// Python `a // b` for floats: CPython corrects rounding with `fmod` before
/// flooring, so `12.0 // 0.08` is `149`, not `150`.
fn py_floor_div(a: f64, b: f64) -> f64 {
    let modulo = a % b;
    let mut div = (a - modulo) / b;
    if modulo != 0.0 && (b < 0.0) != (modulo < 0.0) {
        div -= 1.0;
    }
    let floor = div.floor();
    if div != 0.0 && div - floor > 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

fn kimi_specs() -> [PlanSpec; 2] {
    let cad_go = py_round(10.00 * USD_CAD_FX * (1.0 + HST_RATE), 2);
    let cad_plus = py_round(40.00 * USD_CAD_FX * (1.0 + HST_RATE), 2);
    let upgrade = py_round(cad_plus - cad_go, 2);
    [
        PlanSpec {
            name: "Go",
            monthly_usd: 10.00,
            cad_monthly: cad_go,
            monthly_pool_usd: 60.00,
            weekly_pool_usd: 30.00,
            five_hour_pool_usd: 12.00,
            daily_ceiling_usd: 2.00,
            monthly_requests: 588,
            weekly_requests: 294,
            five_hour_requests: 158,
            upgrade_cad: None,
        },
        PlanSpec {
            name: "Go Plus",
            monthly_usd: 40.00,
            cad_monthly: cad_plus,
            monthly_pool_usd: 120.00,
            weekly_pool_usd: 60.00,
            five_hour_pool_usd: 24.00,
            daily_ceiling_usd: 4.00,
            monthly_requests: 1180,
            weekly_requests: 590,
            five_hour_requests: 318,
            upgrade_cad: Some(upgrade),
        },
    ]
}

fn minimax_specs() -> [PlanSpec; 2] {
    let cad_go = py_round(10.00 * USD_CAD_FX * (1.0 + HST_RATE), 2);
    let cad_plus = py_round(40.00 * USD_CAD_FX * (1.0 + HST_RATE), 2);
    let upgrade = py_round(cad_plus - cad_go, 2);
    [
        PlanSpec {
            name: "Go",
            monthly_usd: 10.00,
            cad_monthly: cad_go,
            monthly_pool_usd: 15.00,
            weekly_pool_usd: 7.50,
            five_hour_pool_usd: 3.00,
            daily_ceiling_usd: 0.50,
            monthly_requests: 3950,
            weekly_requests: 1975,
            five_hour_requests: 790,
            upgrade_cad: None,
        },
        PlanSpec {
            name: "Go Plus",
            monthly_usd: 40.00,
            cad_monthly: cad_plus,
            monthly_pool_usd: 60.00,
            weekly_pool_usd: 30.00,
            five_hour_pool_usd: 12.00,
            daily_ceiling_usd: 2.00,
            monthly_requests: 15800,
            weekly_requests: 7900,
            five_hour_requests: 3160,
            upgrade_cad: Some(upgrade),
        },
    ]
}

/// Python `_new_spend()` finished with zero rates: the default spend a
/// missing `model_spend_24h` entry falls back to.
fn zero_spend() -> Spend {
    Spend {
        tokens: Tokens {
            input: 0,
            cache_read: 0,
            cache_write: 0,
            output: 0,
            reasoning: 0,
        },
        steps: 0,
        db_cost: 0.0,
        total_tokens: 0,
        cost_usd: 0.0,
    }
}

/// Python `_quota_remaining` plus the raw provider payload used by
/// `_cycle_burn`.
fn quota_remaining(quota: &Value) -> (QuotaRemaining, Option<Value>) {
    let provider = quota
        .get("providers")
        .and_then(Value::as_array)
        .and_then(|providers| {
            providers.iter().find(|item| {
                item.get("provider").and_then(Value::as_str) == Some("opencode-go")
            })
        })
        .cloned();
    let windows = provider
        .as_ref()
        .and_then(|provider| provider.get("windows"))
        .and_then(Value::as_array)
        .map(|windows| windows.as_slice())
        .unwrap_or(&[]);

    let remaining = |ids: &[&str]| -> Option<f64> {
        let window = windows
            .iter()
            .find(|item| item.get("id").and_then(Value::as_str).is_some_and(|id| ids.contains(&id)))?;
        window.get("percentRemaining").and_then(Value::as_f64)
    };
    (
        QuotaRemaining {
            five_hour: remaining(&["rolling", "five_hour"]),
            seven_day: remaining(&["weekly", "seven_day"]),
            thirty_day: remaining(&["monthly", "thirty_day"]),
        },
        provider,
    )
}

/// Python `_parse_ts`: ISO timestamps, Z treated as UTC.
fn parse_ts(value: Option<&str>) -> Option<f64> {
    let value = value.filter(|value| !value.is_empty())?;
    let normal = value.replace('Z', "+00:00");
    if let Ok(parsed) = DateTime::parse_from_rfc3339(&normal) {
        return Some(parsed.timestamp() as f64);
    }
    NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|naive| Utc.from_utc_datetime(&naive).timestamp() as f64)
}

/// Python `_cycle_burn`: monthly-cycle burn percent and its USD equivalents.
fn cycle_burn(
    now: f64,
    provider: Option<&Value>,
    monthly_pools: [f64; 2],
) -> (Option<f64>, [Option<f64>; 2]) {
    let window = provider
        .and_then(|provider| provider.get("windows"))
        .and_then(Value::as_array)
        .and_then(|windows| {
            windows.iter().find(|item| {
                matches!(
                    item.get("id").and_then(Value::as_str),
                    Some("monthly") | Some("thirty_day")
                )
            })
        });
    let mut burn_pct = None;
    if let Some(window) = window {
        if let Some(percent) = window.get("percentRemaining").and_then(Value::as_f64) {
            if let Some(reset_ts) = parse_ts(window.get("resetsAt").and_then(Value::as_str))
                .filter(|ts| *ts != 0.0)
            {
                let days_left = ((reset_ts - now) / 86_400.0).max(0.05);
                let elapsed = 30.0 - days_left;
                if elapsed > 0.05 {
                    burn_pct = Some((100.0 - percent) / elapsed);
                }
            }
        }
    }
    let burn_usd = monthly_pools.map(|pool| burn_pct.map(|pct| pct / 100.0 * pool));
    (burn_pct, burn_usd)
}

/// Python `_fill_plan_windows` for one plan.
fn fill_windows(
    spec: &PlanSpec,
    sessions: &[(&str, i64, f64)],
    remaining: &QuotaRemaining,
    blend_primary: Option<f64>,
) -> PlanWindows {
    let windows = [
        (
            "5h",
            spec.five_hour_pool_usd,
            remaining.five_hour,
            Some(spec.five_hour_requests),
        ),
        ("7d", spec.weekly_pool_usd, remaining.seven_day, None),
        ("30d", spec.monthly_pool_usd, remaining.thirty_day, None),
    ];
    let mut built = Vec::new();
    for (name, pool, pct, requests) in windows {
        let remaining_usd = pct.map(|pct| pool * pct / 100.0);
        let headroom_m = match (remaining_usd, blend_primary) {
            (Some(usd), Some(blend)) if blend != 0.0 => Some(usd / blend),
            _ => None,
        };
        let session_counts: BTreeMap<String, Option<i64>> = sessions
            .iter()
            .map(|(label, _context, cost)| {
                (
                    (*label).to_string(),
                    remaining_usd.map(|usd| py_floor_div(usd, *cost) as i64),
                )
            })
            .collect();
        let remaining_requests = match (name, pct, requests) {
            ("5h", Some(pct), Some(requests)) => {
                Some((requests as f64 * pct / 100.0) as i64)
            }
            _ => None,
        };
        built.push((
            name,
            PlanWindow {
                pool_usd: pool,
                remaining_pct: pct,
                remaining_requests,
                remaining_usd: remaining_usd.map(|usd| py_round(usd, 2)),
                token_headroom_m: headroom_m.map(|headroom| py_round(headroom, 3)),
                sessions: session_counts,
            },
        ));
    }
    PlanWindows {
        five_hour: built[0].1.clone(),
        seven_day: built[1].1.clone(),
        thirty_day: built[2].1.clone(),
    }
}

/// Python `_fill_plan_replay` values, already rounded.
struct ReplayValues {
    tokens_primary: Option<f64>,
    tokens_hybrid: Option<f64>,
    copies_primary: Option<f64>,
    copies_hybrid: Option<f64>,
}

fn replay_values(
    monthly_pool: f64,
    cad: f64,
    blend_primary: Option<f64>,
    blend_hybrid: Option<f64>,
    cost_primary: f64,
    cost_hybrid: f64,
) -> ReplayValues {
    let copies_primary = (cost_primary > 0.0).then(|| py_round(monthly_pool / cost_primary, 2));
    let copies_hybrid = (cost_hybrid > 0.0).then(|| py_round(monthly_pool / cost_hybrid, 2));
    let tokens_primary = blend_primary
        .filter(|blend| *blend != 0.0)
        .map(|blend| py_round(monthly_pool / blend / cad, 2));
    let tokens_hybrid = blend_hybrid
        .filter(|blend| *blend != 0.0)
        .map(|blend| py_round(monthly_pool / blend / cad, 2));
    ReplayValues {
        tokens_primary,
        tokens_hybrid,
        copies_primary,
        copies_hybrid,
    }
}

/// Python `_new_plans` for the Kimi payload.
#[allow(clippy::too_many_arguments)]
fn kimi_plans(
    specs: &[PlanSpec; 2],
    sessions: &[(&str, i64, f64)],
    remaining: &QuotaRemaining,
    blend_primary: Option<f64>,
    blend_hybrid: Option<f64>,
    cost_primary: f64,
    cost_hybrid: f64,
) -> Plans<PlanReplayKimi> {
    let build = |spec: &PlanSpec| Plan {
        name: spec.name.to_string(),
        monthly_usd: spec.monthly_usd,
        cad_monthly: spec.cad_monthly,
        daily_ceiling_usd: spec.daily_ceiling_usd,
        monthly_pool_usd: spec.monthly_pool_usd,
        five_hour_pool_usd: spec.five_hour_pool_usd,
        weekly_pool_usd: spec.weekly_pool_usd,
        monthly_requests: spec.monthly_requests,
        five_hour_requests: spec.five_hour_requests,
        weekly_requests: spec.weekly_requests,
        upgrade_cad: spec.upgrade_cad,
        replay: {
            let values = replay_values(
                spec.monthly_pool_usd,
                spec.cad_monthly,
                blend_primary,
                blend_hybrid,
                cost_primary,
                cost_hybrid,
            );
            PlanReplayKimi {
                usable_m_tokens_per_cad_hybrid: values.tokens_hybrid,
                usable_m_tokens_per_cad_kimi: values.tokens_primary,
                copies_per_month_hybrid: values.copies_hybrid,
                copies_per_month_100pct_kimi: values.copies_primary,
            }
        },
        windows: fill_windows(spec, sessions, remaining, blend_primary),
    };
    Plans {
        go: build(&specs[0]),
        go_plus: build(&specs[1]),
    }
}

/// Python `_new_plans` for the MiniMax payload.
#[allow(clippy::too_many_arguments)]
fn minimax_plans(
    specs: &[PlanSpec; 2],
    sessions: &[(&str, i64, f64)],
    remaining: &QuotaRemaining,
    blend_primary: Option<f64>,
    blend_hybrid: Option<f64>,
    cost_primary: f64,
    cost_hybrid: f64,
) -> Plans<PlanReplayMinimax> {
    let build = |spec: &PlanSpec| Plan {
        name: spec.name.to_string(),
        monthly_usd: spec.monthly_usd,
        cad_monthly: spec.cad_monthly,
        daily_ceiling_usd: spec.daily_ceiling_usd,
        monthly_pool_usd: spec.monthly_pool_usd,
        five_hour_pool_usd: spec.five_hour_pool_usd,
        weekly_pool_usd: spec.weekly_pool_usd,
        monthly_requests: spec.monthly_requests,
        five_hour_requests: spec.five_hour_requests,
        weekly_requests: spec.weekly_requests,
        upgrade_cad: spec.upgrade_cad,
        replay: {
            let values = replay_values(
                spec.monthly_pool_usd,
                spec.cad_monthly,
                blend_primary,
                blend_hybrid,
                cost_primary,
                cost_hybrid,
            );
            PlanReplayMinimax {
                usable_m_tokens_per_cad_hybrid: values.tokens_hybrid,
                usable_m_tokens_per_cad_minimax: values.tokens_primary,
                copies_per_month_hybrid: values.copies_hybrid,
                copies_per_month_100pct_minimax: values.copies_primary,
            }
        },
        windows: fill_windows(spec, sessions, remaining, blend_primary),
    };
    Plans {
        go: build(&specs[0]),
        go_plus: build(&specs[1]),
    }
}

/// Python `_spend_for`: the model's rolling 24h spend, defaulting to zero
/// spend while the workload is available and `None` while it is not.
fn spend_for(workload: &Workload, model: &str) -> Option<Spend> {
    if !workload.available {
        return None;
    }
    Some(
        workload
            .model_spend_24h
            .get(model)
            .cloned()
            .unwrap_or_else(zero_spend),
    )
}

/// Python `_guardrail`.
#[allow(clippy::too_many_arguments)]
fn guardrail(
    model: &str,
    specs: &[PlanSpec; 2],
    remaining: &QuotaRemaining,
    spend: Option<&Spend>,
    burn_pct: Option<f64>,
    burn_usd: [Option<f64>; 2],
    fallback: &str,
) -> Guardrail {
    let mut reasons = Vec::new();
    if let Some(five_hour) = remaining.five_hour {
        if five_hour < 25.0 {
            reasons.push(format!("5h remaining {five_hour:.0}% < 25%"));
        }
    }
    let rolling_usd = spend.map(|spend| spend.cost_usd);
    if let Some(rolling_usd) = rolling_usd {
        for spec in specs {
            if rolling_usd > spec.daily_ceiling_usd {
                reasons.push(format!(
                    "{model} rolling 24h spend ${rolling_usd:.2} > ${:.2}/day {} cap",
                    spec.daily_ceiling_usd, spec.name
                ));
            }
        }
    }

    let (switch_to, advice) = if fallback == "minimax" {
        let switch_to = vec![FREE_FLASH.to_string(), GO_FLASH.to_string()];
        let advice = if reasons.is_empty() {
            format!("Hold oc ({MINIMAX_M4}, low)")
        } else {
            format!("Use ocf ({FREE_FLASH}) -> ocd ({GO_FLASH}, $100/$200 cap)")
        };
        (switch_to, advice)
    } else {
        let switch_to = vec![
            FREE_FLASH.to_string(),
            GO_FLASH.to_string(),
            MINIMAX_M4.to_string(),
        ];
        let advice = if reasons.is_empty() {
            format!("Hold {KIMI_MODEL} for bounded escalation")
        } else {
            format!("Use ocf ({FREE_FLASH}) -> ocd ({GO_FLASH}) -> oc ({MINIMAX_M4}, low)")
        };
        (switch_to, advice)
    };

    Guardrail {
        triggered: !reasons.is_empty(),
        spend_available: spend.is_some(),
        thresholds: GuardrailThresholds {
            daily_burn_pct: 3.3,
            rolling_24h_usd: RollingCaps {
                go: specs[0].daily_ceiling_usd,
                go_plus: specs[1].daily_ceiling_usd,
            },
            five_hour_remaining_pct: 25,
        },
        rolling_24h_spend_usd: rolling_usd,
        daily_burn_pct: burn_pct.map(|pct| py_round(pct, 2)),
        daily_burn_usd_go: burn_usd[0].map(|usd| py_round(usd, 2)),
        daily_burn_usd_go_plus: burn_usd[1].map(|usd| py_round(usd, 2)),
        five_hour_remaining_pct: remaining.five_hour,
        reasons,
        switch_to,
        advice,
    }
}

/// Python `build_kimi_bench`. `local` is accepted for signature parity but,
/// like Python, unused.
pub fn build_kimi_bench(
    now: f64,
    _local: &DateTime<Tz>,
    quota: &Value,
    workload: &Workload,
) -> KimiBench {
    let (remaining, provider) = quota_remaining(quota);
    let window_3d = workload.windows.get("3d");
    let total_3d = window_3d.map(|window| window.total_tokens).unwrap_or(0);
    let cost_kimi = window_3d.map(|window| window.kimi_cost_usd).unwrap_or(0.0);
    let cost_minimax = window_3d
        .map(|window| window.minimax_cost_usd)
        .unwrap_or(0.0);
    let cost_deepseek = window_3d
        .map(|window| window.deepseek_cost_usd)
        .unwrap_or(0.0);
    let cost_hybrid = window_3d
        .and_then(|window| window.hybrid_cost_usd)
        .unwrap_or(0.0);
    let blend = |cost: f64| {
        (total_3d != 0).then(|| cost / total_3d as f64 * 1_000_000.0)
    };
    let blend_kimi = blend(cost_kimi);
    let blend_minimax = blend(cost_minimax);
    let blend_hybrid = blend(cost_hybrid);

    let kimi_specs = kimi_specs();
    let minimax_specs = minimax_specs();
    let kimi_plans = kimi_plans(
        &kimi_specs,
        &KIMI_SESSIONS,
        &remaining,
        blend_kimi,
        blend_hybrid,
        cost_kimi,
        cost_hybrid,
    );
    let minimax_plans = minimax_plans(
        &minimax_specs,
        &MINIMAX_SESSIONS,
        &remaining,
        blend_minimax,
        blend_hybrid,
        cost_minimax,
        cost_hybrid,
    );
    let (kimi_burn_pct, kimi_burn_usd) = cycle_burn(
        now,
        provider.as_ref(),
        [kimi_specs[0].monthly_pool_usd, kimi_specs[1].monthly_pool_usd],
    );
    let (minimax_burn_pct, minimax_burn_usd) = cycle_burn(
        now,
        provider.as_ref(),
        [
            minimax_specs[0].monthly_pool_usd,
            minimax_specs[1].monthly_pool_usd,
        ],
    );
    let model_spend = if workload.available {
        workload.model_spend_24h.clone()
    } else {
        BTreeMap::new()
    };
    let kimi_spend = spend_for(workload, KIMI_MODEL);
    let minimax_spend = spend_for(workload, MINIMAX_M4);
    let kimi_guard = guardrail(
        KIMI_MODEL,
        &kimi_specs,
        &remaining,
        kimi_spend.as_ref(),
        kimi_burn_pct,
        kimi_burn_usd,
        "kimi",
    );
    let minimax_guard = guardrail(
        MINIMAX_M4,
        &minimax_specs,
        &remaining,
        minimax_spend.as_ref(),
        minimax_burn_pct,
        minimax_burn_usd,
        "minimax",
    );
    let rounded = |value: Option<f64>| value.filter(|value| *value != 0.0).map(|value| py_round(value, 4));

    KimiBench {
        primary_model: MINIMAX_M4.to_string(),
        model: KIMI_MODEL.to_string(),
        rates_usd_per_million: KIMI_RATES,
        deepseek_flash_rates_usd_per_million: DEEPSEEK_FLASH_RATES,
        fx: Fx {
            usd_cad: USD_CAD_FX,
            hst: HST_RATE,
        },
        quota_remaining_pct: remaining,
        sessions: KIMI_SESSIONS
            .iter()
            .map(|(label, context, cost)| BenchSession {
                label: (*label).to_string(),
                end_context_tokens: *context,
                cost_usd: *cost,
            })
            .collect(),
        plans: kimi_plans,
        minimax: MinimaxBench {
            model: MINIMAX_M4.to_string(),
            rates_usd_per_million: MINIMAX_RATES,
            sessions: MINIMAX_SESSIONS
                .iter()
                .map(|(label, context, cost)| BenchSession {
                    label: (*label).to_string(),
                    end_context_tokens: *context,
                    cost_usd: *cost,
                })
                .collect(),
            plans: minimax_plans,
        },
        workload: workload.clone(),
        replay: BenchmarkReplay {
            period_days: 3,
            blended_rate_kimi_usd_per_m: rounded(blend_kimi),
            blended_rate_minimax_usd_per_m: rounded(blend_minimax),
            blended_rate_hybrid_usd_per_m: rounded(blend_hybrid),
            cost_3d_kimi_usd: py_round(cost_kimi, 4),
            cost_3d_minimax_usd: py_round(cost_minimax, 4),
            cost_3d_deepseek_usd: py_round(cost_deepseek, 4),
            cost_3d_hybrid_usd: py_round(cost_hybrid, 4),
            hybrid_modeled: window_3d
                .and_then(|window| window.hybrid_modeled)
                .unwrap_or(false),
            tokens_3d: total_3d,
        },
        model_spend_24h: model_spend,
        kimi_spend_so_far: workload.kimi_spend.clone(),
        guardrail: kimi_guard,
        minimax_guardrail: minimax_guard,
    }
}

/// Python `render_kimi`'s line wrapper: wrap only lines over 120 columns,
/// keep the first line's indentation, and indent continuations by four more.
fn wrap_line(line: &str) -> Vec<String> {
    if line.chars().count() <= 120 {
        return vec![line.to_string()];
    }
    let indent = line.len() - line.trim_start().len();
    let leading = &line[..indent];
    let continuation = " ".repeat(indent + 4);
    let mut out = Vec::new();
    let mut current = leading.to_string();
    let mut has_word = false;
    for token in line[indent..].split(' ') {
        if token.is_empty() {
            continue;
        }
        if !has_word {
            current.push_str(token);
            has_word = true;
        } else if current.chars().count() + 1 + token.chars().count() <= 120 {
            current.push(' ');
            current.push_str(token);
        } else {
            out.push(current);
            current = format!("{continuation}{token}");
        }
    }
    out.push(current);
    out
}

/// Python `render_kimi`. `paint` receives `(text, style)` where style is
/// `bold`, `yellow`, `red` or `None`, matching the callback Python is given.
pub fn render_kimi(
    state: &State,
    detailed: bool,
    plain: bool,
    color: bool,
    paint: &dyn Fn(&str, Option<&str>) -> String,
) -> Vec<String> {
    let benchmark = &state.kimi_bench;
    let dash = if plain { "-" } else { "\u{2014}" };
    let separator = if plain { " | " } else { " \u{b7} " };
    let arrow = if plain { "->" } else { "\u{2192}" };

    let num = |value: Option<f64>, decimals: Option<usize>| -> String {
        match (value, decimals) {
            (None, _) => dash.to_string(),
            (Some(value), None) => format!("{value}"),
            (Some(value), Some(decimals)) => format!("{value:.decimals$}"),
        }
    };
    let num_count = |value: Option<i64>| -> String {
        value.map_or_else(|| dash.to_string(), |value| value.to_string())
    };
    let num_pct = |value: Option<f64>| -> String {
        value.map_or_else(|| dash.to_string(), |value| format!("{value:.0}%"))
    };

    let remaining = &benchmark.quota_remaining_pct;
    let kimi_plans = &benchmark.plans;
    let minimax = &benchmark.minimax;
    let minimax_plans = &minimax.plans;
    let workload = &benchmark.workload;
    let window_3d = workload.windows.get("3d");
    let window_24h = workload.windows.get("24h");
    let replay = &benchmark.replay;
    let mut out: Vec<String> = Vec::new();

    let title = "MiniMax M4 daily driver + Kimi K3.1 Pro: Go ($10) vs Go Plus ($40)";
    out.push(paint(
        &format!("{}{title}", if plain { "# " } else { "\u{1f4ca} " }),
        Some("bold"),
    ));

    if detailed {
        let rows = [
            ("MiniMax M4", MINIMAX_M4, &MINIMAX_RATES, plan_headers(minimax_plans)),
            ("Kimi K3.1 Pro", KIMI_MODEL, &KIMI_RATES, plan_headers(kimi_plans)),
        ];
        for (label, model, rates, plans) in rows {
            out.push(format!(
                "  {label} rates ({model}): ${:.2}/1M uncached in{separator}${:.2}/1M cached in{separator}${:.2}/1M out",
                rates.input, rates.cache_read, rates.output
            ));
            for (
                name,
                monthly_usd,
                cad_monthly,
                upgrade_cad,
                monthly_pool_usd,
                monthly_requests,
                weekly_pool_usd,
                weekly_requests,
                five_hour_pool_usd,
                five_hour_requests,
                daily_ceiling_usd,
            ) in plans
            {
                let upgrade = upgrade_cad
                    .map(|cad| format!(" (+C${cad:.2}/mo upgrade)"))
                    .unwrap_or_default();
                let approx = if plain { "~" } else { "\u{2248}" };
                out.push(format!(
                    "    {name}: US${monthly_usd:.0}/mo {approx} C${cad_monthly:.2}/mo at {:.4} FX + 13% HST{upgrade}",
                    benchmark.fx.usd_cad
                ));
                out.push(format!(
                    "      monthly ${monthly_pool_usd:.2} (~{monthly_requests} req){separator}weekly 50% ${weekly_pool_usd:.2} (~{weekly_requests} req)"
                ));
                out.push(format!(
                    "      5h 20% ${five_hour_pool_usd:.2} (~{five_hour_requests} req){separator}daily ${daily_ceiling_usd:.2}/day"
                ));
            }
        }
    }

    out.push(format!(
        "  Live OpenCode Go remaining: 5h {}{separator}7d {}{separator}30d {}",
        num_pct(remaining.five_hour),
        num_pct(remaining.seven_day),
        num_pct(remaining.thirty_day)
    ));

    if workload.available {
        let window_3d = window_3d.cloned().unwrap_or_else(empty_window);
        let window_24h = window_24h.cloned().unwrap_or_else(empty_window);
        out.push(format!(
            "  3d replay: {} steps / {:.2}M tok = ${:.2} MiniMax / ${:.2} Kimi",
            window_3d.steps,
            window_3d.total_tokens as f64 / 1e6,
            window_3d.minimax_cost_usd,
            window_3d.kimi_cost_usd
        ));
        if detailed {
            out.push(format!(
                "    token mix: in {:.2}M, cached {:.2}M, out+reasoning {:.2}M",
                (window_3d.tokens.input + window_3d.tokens.cache_write) as f64 / 1e6,
                window_3d.tokens.cache_read as f64 / 1e6,
                (window_3d.tokens.output + window_3d.tokens.reasoning) as f64 / 1e6
            ));
        }
        out.push(format!(
            "  24h observed: {} steps / {:.2}M tok",
            window_24h.steps,
            window_24h.total_tokens as f64 / 1e6
        ));
        for (label, model) in [("MiniMax M4", MINIMAX_M4), ("Kimi K3.1 Pro", KIMI_MODEL)] {
            let spend = benchmark.model_spend_24h.get(model).cloned().unwrap_or_else(zero_spend);
            out.push(format!(
                "  Rolling 24h {label}: ${:.2} rate-adjusted ({} steps{separator}raw DB ${:.4})",
                spend.cost_usd, spend.steps, spend.db_cost
            ));
        }
        if detailed {
            let spend = benchmark.kimi_spend_so_far.clone().unwrap_or_else(zero_spend);
            out.push(format!(
                "  All-time Kimi record: ${:.2} rate-adjusted ({} steps, {:.2}M tok{separator}raw DB ${:.4})",
                spend.cost_usd,
                spend.steps,
                spend.total_tokens as f64 / 1e6,
                spend.db_cost
            ));
        }
    } else {
        out.push(format!(
            "  Workload: {}",
            workload.error.as_deref().unwrap_or("unavailable")
        ));
    }

    let window_names: &[&str] = if detailed { &["5h", "7d", "30d"] } else { &["5h"] };
    let plan_rows = [
        ("MiniMax", plan_views(minimax_plans)),
        ("Kimi", plan_views(kimi_plans)),
    ];
    for (label, plans) in plan_rows {
        for plan in plans {
            for window_name in window_names {
                let window = plan_window(&plan.windows, window_name);
                let capacity = format!(
                    "{}/{}/{}",
                    num_count(window.sessions.get("15-turn slice").copied().flatten()),
                    num_count(window.sessions.get("25-turn interactive").copied().flatten()),
                    num_count(window.sessions.get("50-turn marathon").copied().flatten())
                );
                let mut line = format!(
                    "  {label} {} {window_name} {}: ${} / {}M tok",
                    plan.name,
                    num_pct(window.remaining_pct),
                    num(window.remaining_usd, Some(2)),
                    num(window.token_headroom_m, Some(1))
                );
                if *window_name == "5h" {
                    line.push_str(&format!(
                        " / ~{} steps",
                        num_count(window.remaining_requests)
                    ));
                }
                out.push(line + " / " + &capacity + " sessions");
            }
        }
    }
    out.push(
        "  Session order: 15-turn / 25-turn / 50-turn; steps are estimated requests.".to_string(),
    );

    if detailed {
        for (label, sessions) in [
            ("MiniMax", &minimax.sessions),
            ("Kimi", &benchmark.sessions),
        ] {
            out.push(format!("  {label} session models (15-turn / 25-turn / 50-turn):"));
            for session in sessions {
                out.push(format!(
                    "    {:<22} ~{}k end ctx, ${:.2}/session",
                    session.label,
                    session.end_context_tokens / 1000,
                    session.cost_usd
                ));
            }
        }
    }

    if replay.tokens_3d != 0 {
        let mode = if replay.hybrid_modeled {
            "modeled 30% MiniMax + 70% DeepSeek"
        } else {
            "observed MiniMax day + DeepSeek overnight"
        };
        out.push(format!("  3d Replay/mo: {mode}"));
        for key in ["go", "go_plus"] {
            let mini = if key == "go" { &minimax_plans.go } else { &minimax_plans.go_plus };
            let kimi = if key == "go" { &kimi_plans.go } else { &kimi_plans.go_plus };
            out.push(format!(
                "    {}: {}x MiniMax / {}x Kimi / {}x Hybrid",
                mini.name,
                num(mini.replay.copies_per_month_100pct_minimax, Some(2)),
                num(kimi.replay.copies_per_month_100pct_kimi, Some(2)),
                num(mini.replay.copies_per_month_hybrid, Some(2))
            ));
            out.push(format!(
                "      M tok/C$: {} MiniMax / {} Kimi / {} Hybrid",
                num(mini.replay.usable_m_tokens_per_cad_minimax, Some(1)),
                num(kimi.replay.usable_m_tokens_per_cad_kimi, Some(1)),
                num(mini.replay.usable_m_tokens_per_cad_hybrid, Some(1))
            ));
        }
    }

    let render_guard = |label: &str, guard: &Guardrail, primary: bool, out: &mut Vec<String>| {
        if !guard.spend_available {
            let mut status = "rolling 24h spend unavailable".to_string();
            if !guard.reasons.is_empty() {
                status.push_str("; ");
                status.push_str(&guard.reasons.join("; "));
                status.push_str(&format!(" {arrow} {}", guard.advice));
            } else {
                status.push_str("; 5h check only");
            }
            let prefix = if plain { "  PARTIAL" } else { "  \u{26a0}\u{fe0f}" };
            out.push(paint(
                &format!("{prefix} {label} guardrail: {status}"),
                (color && !plain).then_some("yellow"),
            ));
            return;
        }
        if guard.triggered {
            let advice = if detailed {
                guard.advice.clone()
            } else if primary {
                "use ocf -> ocd".to_string()
            } else {
                "use ocf -> ocd -> oc".to_string()
            };
            let prefix = if plain { "  WARNING" } else { "  \u{26a0}\u{fe0f}" };
            out.push(paint(
                &format!(
                    "{prefix} {label} guardrail: {} {arrow} {advice}",
                    guard.reasons.join("; ")
                ),
                (color && !plain).then_some("red"),
            ));
        } else if detailed || primary {
            let prefix = if plain { "  OK" } else { "  \u{2705}" };
            out.push(format!("{prefix} {label} guardrail: {}", guard.advice));
        }
    };

    render_guard("MiniMax", &benchmark.minimax_guardrail, true, &mut out);
    if detailed {
        render_guard("Kimi", &benchmark.guardrail, false, &mut out);
        for (label, guard) in [
            ("MiniMax", &benchmark.minimax_guardrail),
            ("Kimi", &benchmark.guardrail),
        ] {
            out.push(format!(
                "  {label} thresholds: rolling 24h <= ${:.2}/day Go / ${:.2}/day Go Plus; 5h remaining >= 25%",
                guard.thresholds.rolling_24h_usd.go, guard.thresholds.rolling_24h_usd.go_plus
            ));
            if let Some(burn) = guard.daily_burn_pct {
                out.push(format!(
                    "    informational cycle burn: {burn:.2}%/day (${:.2}/day Go, ${:.2}/day Go Plus); not a throttle trigger",
                    guard.daily_burn_usd_go.unwrap_or(0.0),
                    guard.daily_burn_usd_go_plus.unwrap_or(0.0)
                ));
            }
            let commands: &[&str] = if label == "MiniMax" { &["ocf", "ocd"] } else { &["ocf", "ocd", "oc"] };
            let fallback = commands
                .iter()
                .zip(guard.switch_to.iter())
                .map(|(command, model)| format!("{command} ({model})"))
                .collect::<Vec<_>>()
                .join(" -> ");
            out.push(format!("    fallback order: {fallback}"));
        }
    }

    out.iter().flat_map(|line| wrap_line(line)).collect()
}

fn empty_window() -> UsageWindow {
    UsageWindow {
        tokens: Tokens {
            input: 0,
            cache_read: 0,
            cache_write: 0,
            output: 0,
            reasoning: 0,
        },
        steps: 0,
        models: BTreeMap::new(),
        total_tokens: 0,
        kimi_cost_usd: 0.0,
        minimax_cost_usd: 0.0,
        deepseek_cost_usd: 0.0,
        hybrid_cost_usd: None,
        hybrid_modeled: None,
        hybrid_day_tokens: None,
        hybrid_night_tokens: None,
    }
}

fn plan_window<'a>(windows: &'a PlanWindows, name: &str) -> &'a PlanWindow {
    match name {
        "5h" => &windows.five_hour,
        "7d" => &windows.seven_day,
        _ => &windows.thirty_day,
    }
}

/// Base plan figures used by `render_kimi`'s detailed cost rows.
type PlanHeader = (
    String,
    f64,
    f64,
    Option<f64>,
    f64,
    i64,
    f64,
    i64,
    f64,
    i64,
    f64,
);

fn plan_headers<Replay>(plans: &Plans<Replay>) -> Vec<PlanHeader> {
    [&plans.go, &plans.go_plus]
        .into_iter()
        .map(|plan| {
            (
                plan.name.clone(),
                plan.monthly_usd,
                plan.cad_monthly,
                plan.upgrade_cad,
                plan.monthly_pool_usd,
                plan.monthly_requests,
                plan.weekly_pool_usd,
                plan.weekly_requests,
                plan.five_hour_pool_usd,
                plan.five_hour_requests,
                plan.daily_ceiling_usd,
            )
        })
        .collect()
}

/// Per-plan windows used by `render_kimi`'s capacity rows.
struct PlanView {
    name: String,
    windows: PlanWindows,
}

fn plan_views<Replay>(plans: &Plans<Replay>) -> Vec<PlanView> {
    [&plans.go, &plans.go_plus]
        .into_iter()
        .map(|plan| PlanView {
            name: plan.name.clone(),
            windows: plan.windows.clone(),
        })
        .collect()
}
