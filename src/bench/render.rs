//! `render_kimi` and its line helpers, ported from
//! `dot_local/bin/ai_pace_benchmark.py`.
//!
//! Owned by card `split-bench`. The public path stays
//! `ai_pace_rust::bench::render_kimi` through the re-export in `bench::mod`.

use std::collections::BTreeMap;

use crate::types::{Guardrail, PlanWindow, PlanWindows, Plans, State, Tokens, UsageWindow};

use super::{zero_spend, KIMI_MODEL, KIMI_RATES, MINIMAX_M4, MINIMAX_RATES};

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
