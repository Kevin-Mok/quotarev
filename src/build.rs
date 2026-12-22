//! State assembly, ported from Python `build` in `executable_ai-pace`.
//!
//! The Python function loads its inputs itself; this port takes them as
//! [`BuildInputs`] so the golden tests can replay recorded loader output without
//! touching a database. Every constant, lane order, rounding and default
//! follows the Python body exactly.

use std::collections::BTreeMap;

use chrono::{DateTime, Offset, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde_json::Value;

use crate::bench;
use crate::pace::{self, TORONTO};
use crate::types::{
    Codex, FreeFlash, Lane, LaneLocalSpend, LaneWindow, OpenCodeGo, OpenDesign,
    RecommendationArchitecture, RecommendationEditor, RecommendationFeatureSlice,
    RecommendationFirstmate, RecommendationOpenDesignGoPlus, RecommendationPrimarySwarm,
    RecommendationVision, Recommendations, RoleEditor, RoleOverflow, RolePlanning,
    RolePrimarySwarm, RoleVision, Roles, State, Thresholds, UsageData, Warning, ZenFree,
};

pub const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
pub const OPENDESIGN_ECO: &str = "opendesign/deepseek-v4.1-flash-eco";
pub const OPENDESIGN_POOL_7D_USD: f64 = 74.0;
pub const FREE_FLASH: &str = "opencode/deepseek-v4.1-flash-free";
pub const FREE_VISION: &str = "opencode/nemotron-3.5-super-vl-free";
pub const ZAI: &str = "zai-coding-plan/glm-5.4";

const DASH: &str = "\u{2014}";

/// One lane definition: provider, display name, unit and its window ids.
struct LaneSpec {
    provider: &'static str,
    name: &'static str,
    unit: Option<&'static str>,
    windows: &'static [(&'static str, &'static str, Option<f64>)],
}

/// Python `LANES` order is what the state emits, so keep it as a plain array.
const LANES: [LaneSpec; 6] = [
    LaneSpec {
        provider: "claude",
        name: "claude",
        unit: None,
        windows: &[
            ("five_hour", "5h", None),
            ("seven_day", "7d", None),
            ("extra_usage", "extra $", Some(20.0)),
        ],
    },
    LaneSpec {
        provider: "zai",
        name: "z.ai",
        unit: Some("cr"),
        windows: &[("five_hour", "5h", Some(2000.0)), ("weekly", "7d", Some(10000.0))],
    },
    LaneSpec {
        provider: "opencode-go",
        name: "oc",
        unit: Some("$"),
        windows: &[
            ("rolling", "5h", Some(20.0)),
            ("weekly", "7d", Some(50.0)),
            ("monthly", "30d", Some(100.0)),
        ],
    },
    LaneSpec {
        provider: "opendesign",
        name: "od",
        unit: Some("$"),
        windows: &[("rolling_7d", "7d", Some(OPENDESIGN_POOL_7D_USD))],
    },
    LaneSpec {
        provider: "codex",
        name: "codex",
        unit: None,
        windows: &[
            ("five_hour", "5h", None),
            ("weekly", "7d", None),
            ("window:720h", "720h", None),
        ],
    },
    LaneSpec {
        provider: "agy",
        name: "agy",
        unit: None,
        windows: &[
            ("gemini_5h", "Gemini 5h", None),
            ("gemini_weekly", "Gemini 7d", None),
            ("claude_gpt_5h", "Claude/GPT 5h", None),
            ("claude_gpt_weekly", "Claude/GPT 7d", None),
            ("gemini_argon_5h", "Argon 5h", None),
            ("gemini_argon_weekly", "Argon 7d", None),
        ],
    },
];

/// Python `SEVERITY.get(status, 2)`.
fn severity(status: &str) -> i32 {
    match status {
        "USE NOW (EXPIRING)" => 0,
        "SURPLUS" => 1,
        "ON PACE" => 2,
        "THROTTLE" => 3,
        _ => 2,
    }
}

/// Python `round(value, digits)` by way of decimal formatting.
fn round_to(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap_or(value)
}

/// Everything Python `build` would have loaded for itself.
pub struct BuildInputs {
    /// Unix seconds, the Python `now` argument.
    pub now: f64,
    /// `now` in `America/Toronto`.
    pub local: DateTime<Tz>,
    /// The quota payload.
    pub quota: Value,
    /// `free_flash_guard` output; `None` uses the direct-build default.
    pub free_flash: Option<Value>,
    /// Loader outputs recorded by the fixture generator.
    pub usage: UsageData,
    /// `codex_model()` output.
    pub codex_model: Option<String>,
}

/// Python `build`: quota + local usage -> the complete state payload.
pub fn build(inputs: &BuildInputs) -> State {
    let now = inputs.now;
    let free_flash = match &inputs.free_flash {
        Some(value) => serde_json::from_value::<FreeFlash>(value.clone())
            .unwrap_or_else(|err| panic!("build: free_flash is not a guard payload: {err}")),
        None => FreeFlash {
            enabled: true,
            source: "default".to_string(),
            reason: Some("free Flash enabled (direct build)".to_string()),
            limits: None,
            quota: None,
            catalog_source: None,
        },
    };
    let free_enabled = free_flash.enabled;

    let go_usage = &inputs.usage.go_flash;
    let go_flash_available = go_usage.available;
    let opendesign_usage = &inputs.usage.opendesign;
    let opendesign_spend = opendesign_usage.spend_7d_usd;
    let claude_usage = &inputs.usage.claude;

    let mut lanes: Vec<Lane> = Vec::new();
    let mut by_provider: BTreeMap<&'static str, Option<Value>> = BTreeMap::new();

    for spec in &LANES {
        if spec.provider == "opendesign" {
            let eco_remaining =
                (100.0 * (OPENDESIGN_POOL_7D_USD - opendesign_spend) / OPENDESIGN_POOL_7D_USD)
                    .max(0.0);
            let eco_days_left = 7.0;
            let eco_sustain = eco_remaining / eco_days_left;
            let eco_rate = (100.0 - eco_remaining) / eco_days_left;
            let eco_burn = if eco_sustain > 0.0 {
                Some(eco_rate / eco_sustain)
            } else {
                None
            };
            let mut eco_reset_ts = opendesign_usage
                .events
                .iter()
                .map(|event| event[0])
                .reduce(f64::min);
            if let Some(ts) = eco_reset_ts {
                eco_reset_ts = Some(ts + 7.0 * 86_400.0);
            }
            if eco_reset_ts.is_some_and(|ts| ts <= now) {
                eco_reset_ts = None;
            }
            by_provider.insert(spec.provider, None);

            let eco_status = if eco_burn.is_some_and(|burn| burn < 0.85) {
                "SURPLUS"
            } else if eco_burn.is_some_and(|burn| burn > 1.25) {
                "THROTTLE"
            } else {
                "ON PACE"
            };
            let eco_window = LaneWindow {
                id: "rolling_7d".to_string(),
                label: "7d".to_string(),
                remaining_pct: round_to(eco_remaining, 6),
                resets_in: match eco_reset_ts {
                    Some(ts) => format!("in {}", pace::human_duration(Some(ts - now))),
                    None => DASH.to_string(),
                },
                resets_in_seconds: eco_reset_ts.map(|ts| (ts - now) as i64),
                resets_at: eco_reset_ts.map(toronto_iso),
                days_left: Some(eco_days_left),
                sustain_pct_day: Some(round_to(eco_sustain, 6)),
                sustain_abs_day: Some(round_to(
                    (OPENDESIGN_POOL_7D_USD - opendesign_spend) / eco_days_left,
                    6,
                )),
                unit: Some("$".to_string()),
                burn_multiple: eco_burn,
                pool: Some(OPENDESIGN_POOL_7D_USD),
                resets_ts: None,
                status: eco_status.to_string(),
                local_spend_usd: Some(round_to(opendesign_spend, 6)),
                manual_check: Some(true),
                pace_source: Some("local-opendesign".to_string()),
                spent: None,
                projected_remaining_pct: None,
            };
            lanes.push(Lane {
                provider: spec.provider.to_string(),
                name: spec.name.to_string(),
                available: true,
                windows: vec![eco_window],
                status: eco_status.to_string(),
                exhausted_before_reset: None,
                local_spend: Some(LaneLocalSpend {
                    available: opendesign_usage.available,
                    spend_7d_usd: round_to(opendesign_spend, 6),
                    pool_7d_usd: OPENDESIGN_POOL_7D_USD,
                    events: opendesign_usage.events.len() as i64,
                    manual_check: true,
                }),
            });
            continue;
        }

        let provider = inputs
            .quota
            .get("providers")
            .and_then(Value::as_array)
            .and_then(|providers| {
                providers
                    .iter()
                    .find(|item| item.get("provider").and_then(Value::as_str) == Some(spec.provider))
            })
            .cloned();
        by_provider.insert(spec.provider, provider.clone());
        let mut lane = Lane {
            provider: spec.provider.to_string(),
            name: spec.name.to_string(),
            available: provider.is_some(),
            windows: Vec::new(),
            status: String::new(),
            exhausted_before_reset: None,
            local_spend: None,
        };

        if let Some(provider) = provider {
            let semantics = provider
                .get("quotaSemantics")
                .and_then(|semantics| semantics.get("effectiveAvailability"))
                .and_then(Value::as_array);
            let projected: Vec<&Value> = semantics
                .map(|items| {
                    items
                        .iter()
                        .filter(|item| {
                            item.get("runway")
                                .and_then(|runway| runway.get("status"))
                                .and_then(Value::as_str)
                                == Some("projected_exhaustion")
                        })
                        .collect()
                })
                .unwrap_or_default();
            let early_ids: Vec<&str> = projected
                .iter()
                .filter(|item| {
                    item.get("projectionConfidence").and_then(Value::as_str) == Some("early")
                })
                .filter_map(|item| item.get("limitingWindowId").and_then(Value::as_str))
                .collect();
            let exhausted_ids: Vec<&str> = projected
                .iter()
                .filter(|item| {
                    item.get("projectionConfidence").and_then(Value::as_str) != Some("early")
                })
                .filter_map(|item| item.get("limitingWindowId").and_then(Value::as_str))
                .collect();

            let windows = provider
                .get("windows")
                .and_then(Value::as_array)
                .map(|windows| windows.as_slice())
                .unwrap_or(&[]);
            for win in windows {
                let wid = win.get("id").and_then(Value::as_str);
                let (label, pool) = if spec.provider == "agy"
                    && wid.is_some_and(|wid| wid.starts_with("model:"))
                {
                    let wid = wid.expect("checked above");
                    let label = win
                        .get("label")
                        .and_then(Value::as_str)
                        .filter(|label| !label.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| wid["model:".len()..].to_string());
                    (label, None)
                } else if let Some((_, label, pool)) = spec
                    .windows
                    .iter()
                    .find(|(id, _, _)| Some(*id) == wid)
                {
                    (label.to_string(), *pool)
                } else {
                    continue;
                };

                let Some(mut metric) = pace::window_metric(win, &label, pool, spec.unit, now)
                else {
                    continue;
                };

                let early_projection = win
                    .get("pace")
                    .and_then(|pace| pace.get("projectionConfidence"))
                    .and_then(Value::as_str)
                    == Some("early");
                if early_ids.iter().any(|id| Some(*id) == wid) || early_projection {
                    let damped = pace::early_burn_multiple(win, &metric, now);
                    metric.burn_multiple = damped;
                }
                if let Some(spent) = win
                    .get("spentUsd")
                    .filter(|value| !value.is_null())
                    .and_then(Value::as_f64)
                {
                    let limit = win.get("limitUsd").and_then(Value::as_f64).unwrap_or(0.0);
                    metric.spent = Some(format!("${spent:.2}/${limit:.0} spent"));
                }
                if spec.provider == "opencode-go" && go_flash_available {
                    if let Some(burn) = pace::go_flash_burn_multiple(&metric, &go_usage.events, now)
                    {
                        if metric.burn_multiple.is_none_or(|quota_burn| burn >= quota_burn) {
                            metric.burn_multiple = Some(round_to(burn, 4));
                            metric.pace_source = Some("1214".to_string());
                        } else {
                            metric.pace_source = Some("quota".to_string());
                        }
                    }
                }
                if spec.provider == "claude"
                    && metric.burn_multiple.is_none()
                    && claude_usage.available
                {
                    if let Some(pace) =
                        pace::claude_local_pace(&metric, &claude_usage.events, now)
                    {
                        metric.burn_multiple = Some(round_to(pace.burn_multiple, 4));
                        metric.projected_remaining_pct =
                            Some(round_to(pace.projected_remaining_pct, 1));
                        metric.pace_source = Some("local-claude".to_string());
                    }
                }
                if metric.resets_in == DASH && wid == Some("extra_usage") {
                    metric.status = "INFO".to_string();
                } else {
                    let exhausted = metric.remaining_pct <= 0.0
                        || wid.is_some_and(|wid| exhausted_ids.contains(&wid));
                    metric.status = pace::classify(&metric, exhausted);
                }
                lane.windows.push(metric);
            }

            let visible: Vec<&LaneWindow> = lane
                .windows
                .iter()
                .filter(|metric| metric.status != "INFO")
                .collect();
            if visible.iter().any(|metric| metric.status == "THROTTLE") {
                lane.status = "THROTTLE".to_string();
            } else if !visible.is_empty() || !lane.windows.is_empty() {
                let candidates: Vec<&LaneWindow> = if visible.is_empty() {
                    lane.windows.iter().collect()
                } else {
                    visible
                };
                let key = |metric: &LaneWindow| {
                    (
                        metric.burn_multiple.is_some(),
                        metric.burn_multiple.unwrap_or(0.0),
                        severity(&metric.status),
                    )
                };
                let mut worst = candidates[0];
                let mut worst_key = key(worst);
                for candidate in &candidates[1..] {
                    let candidate_key = key(candidate);
                    if candidate_key > worst_key {
                        worst = candidate;
                        worst_key = candidate_key;
                    }
                }
                lane.status = worst.status.clone();
            } else {
                lane.status = "UNKNOWN".to_string();
            }
            lane.exhausted_before_reset = Some(
                lane.windows
                    .iter()
                    .any(|metric| exhausted_ids.contains(&metric.id.as_str())),
            );
        } else {
            lane.status = "UNKNOWN".to_string();
        }
        lanes.push(lane);
    }

    let zai_five_hour = provider_remaining(&by_provider, "zai", "five_hour");
    let zai_weekly = provider_remaining(&by_provider, "zai", "weekly");
    let go_month = lane_metric(&lanes, "opencode-go", "monthly");
    let go_free = go_month.is_some_and(|metric| metric.remaining_pct < 15.0);
    let peak = pace::is_zai_peak(&inputs.local);
    let zai_ok = !peak
        && zai_five_hour.is_some_and(|remaining| remaining > 30.0)
        && zai_weekly.is_none_or(|remaining| remaining > 15.0);

    let go_burn = go_month.and_then(|metric| {
        metric.days_left?;
        let elapsed = pace::calendar_month_elapsed_days(metric, now)
            .unwrap_or(30.0 - metric.days_left.unwrap_or(0.0));
        if elapsed > 0.05 {
            Some((100.0 - metric.remaining_pct) / elapsed)
        } else {
            None
        }
    });
    let go_throttled = lanes
        .iter()
        .any(|lane| lane.provider == "opencode-go" && lane.status == "THROTTLE");
    let go_month_remaining = go_month.map(|metric| metric.remaining_pct);
    let prefer_opendesign = go_throttled
        || go_month_remaining.is_some_and(|remaining| remaining < 20.0);
    let go_pressure = if go_throttled {
        Some("throttled".to_string())
    } else if go_month_remaining.is_some_and(|remaining| remaining < 20.0) {
        Some("below 20% 30d remaining".to_string())
    } else {
        None
    };

    let text_model = if free_enabled {
        FREE_FLASH
    } else if zai_ok {
        ZAI
    } else {
        GO_FLASH
    };
    let vision_model = if zai_ok { ZAI } else { FREE_VISION };
    let fm_text = text_model;
    let editor = (OPENDESIGN_ECO, "oc");

    let claude_weekly = provider_remaining(&by_provider, "claude", "seven_day");
    let planning_cmd = if claude_weekly.is_some_and(|remaining| remaining < 15.0) {
        "opencode run --model zai-coding-plan/glm-5.4 --variant high"
    } else if inputs.local.hour() < 15 {
        "claude --model opus --effort high -p"
    } else {
        "claude --model sonnet --effort low -p (or glm-5.4 high single-shot)"
    };
    let planning_model = if planning_cmd.contains("glm") {
        GO_FLASH
    } else if planning_cmd.contains("sonnet") {
        "claude/sonnet"
    } else {
        "claude/opus"
    };
    let overflow_model = OPENDESIGN_ECO;

    let roles = Roles {
        primary_swarm: RolePrimarySwarm {
            model: OPENDESIGN_ECO.to_string(),
            role: "Primary swarm / ds-1214".to_string(),
            command: format!("opencode --model {OPENDESIGN_ECO}"),
            recommended: prefer_opendesign,
            reason: go_pressure.clone(),
        },
        editor: RoleEditor {
            model: editor.0.to_string(),
            abbr: editor.1.to_string(),
            command: format!("opencode --model {}", editor.0),
        },
        planning: RolePlanning {
            model: planning_model.to_string(),
            command: planning_cmd.to_string(),
        },
        vision: RoleVision {
            model: vision_model.to_string(),
            command: format!(
                "opencode run --model {vision_model}{}",
                if vision_model == ZAI { " --variant low" } else { "" }
            ),
        },
        overflow: RoleOverflow {
            model: overflow_model.to_string(),
            command: format!("opencode --model {overflow_model}"),
        },
    };

    let warnings: Vec<Warning> = lanes
        .iter()
        .filter(|lane| lane.status == "THROTTLE")
        .map(|lane| Warning {
            text: format!("THROTTLE {}", lane.name),
        })
        .collect();

    let kimi_bench =
        bench::build_kimi_bench(now, &inputs.local, &inputs.quota, &inputs.usage.workload);

    let free_pool = pace::free_pool_summary(&free_flash, now);

    State {
        schema_version: 3,
        generated_at: pace::iso_ts(now),
        generated_ts: now,
        toronto: inputs.local.format("%a %Y-%m-%d %H:%M %Z").to_string(),
        zai_window: if peak {
            "peak (1x)"
        } else {
            "off-peak (0.5x)"
        }
        .to_string(),
        zai_offpeak: !peak,
        zai_eligible: zai_ok,
        thresholds: Thresholds {
            zai_5h_rem_pct: 30,
            zai_weekly_rem_pct: 15,
            go_free_tier_below_monthly_pct: 15,
            go_daily_burn_pct: 3.3,
        },
        opencode_go: OpenCodeGo {
            monthly_remaining_pct: go_month_remaining,
            daily_burn_pct: go_burn,
            sustainable_pct_day: go_month.and_then(|metric| metric.sustain_pct_day),
            sustainable_usd_day: go_month.and_then(|metric| metric.sustain_abs_day),
            free_tier: go_free,
            throttled: go_throttled,
            interactive_model: editor.0.to_string(),
        },
        opendesign: OpenDesign {
            model: OPENDESIGN_ECO.to_string(),
            role: "Primary swarm / ds-1214".to_string(),
            monthly_plan_usd: 290.0,
            eco_pool_7d_usd: OPENDESIGN_POOL_7D_USD,
            no_5h_rolling_cap: true,
            concurrency: 20,
            top_credits_monthly_usd: 20.0,
            top_credits_window_free: true,
            top_credits_separate_wallet: true,
            cost_first_month_usd: 16.0,
            cost_first_month_cad_billed: 23.99,
            cost_regular_usd: 20.0,
            cost_regular_cad_billed: 29.99,
            spend_7d_usd: round_to(opendesign_spend, 6),
            pool_7d_usd: OPENDESIGN_POOL_7D_USD,
            spend_source: "local opencode.db (rolling 7d)".to_string(),
            manual_check: true,
            recommended: prefer_opendesign,
            reason: go_pressure.clone(),
        },
        kimi_bench,
        codex: Codex {
            model: inputs.codex_model.clone(),
        },
        lanes,
        zen_free: ZenFree {
            text: FREE_FLASH.to_string(),
            vision: FREE_VISION.to_string(),
            cost: "$0".to_string(),
            limits: free_flash.limits.clone(),
            quota: free_flash.quota.clone(),
        },
        free_flash,
        free_pool,
        roles,
        recommendations: Recommendations {
            editor_quick_coding: RecommendationEditor {
                abbr: editor.1.to_string(),
                model: editor.0.to_string(),
            },
            feature_slice: RecommendationFeatureSlice {
                model: text_model.to_string(),
                note: "<=15 turns, <50k ctx; Z.ai only off-peak with 5h>30% and weekly>15%"
                    .to_string(),
            },
            vision: RecommendationVision {
                model: vision_model.to_string(),
                note: "never opencode-go/gemini-4-argon for resumes".to_string(),
            },
            architecture: RecommendationArchitecture {
                model: planning_cmd.to_string(),
            },
            firstmate: RecommendationFirstmate {
                text_model: text_model.to_string(),
                vision_model: vision_model.to_string(),
                text_command: fm_text.to_string(),
            },
            primary_swarm: RecommendationPrimarySwarm {
                model: if prefer_opendesign {
                    OPENDESIGN_ECO
                } else {
                    GO_FLASH
                }
                .to_string(),
                recommended_model: OPENDESIGN_ECO.to_string(),
                role: "Primary swarm / ds-1214".to_string(),
                recommended: prefer_opendesign,
                reason: go_pressure.clone(),
                note: format!(
                    "Use {OPENDESIGN_ECO} when oc is throttled or below 20% 30d remaining"
                ),
            },
            opendesign_go_plus: RecommendationOpenDesignGoPlus {
                model: OPENDESIGN_ECO.to_string(),
                recommended: prefer_opendesign,
                reason: go_pressure,
            },
        },
        warnings,
    }
}

/// Python `rem(pid, wid)`: the raw `percentRemaining` of a quota window.
fn provider_remaining(
    by_provider: &BTreeMap<&'static str, Option<Value>>,
    provider: &str,
    window: &str,
) -> Option<f64> {
    by_provider
        .get(provider)
        .and_then(|provider| provider.as_ref())
        .and_then(|provider| provider.get("windows"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("id").and_then(Value::as_str) == Some(window))
        .find_map(|item| item.get("percentRemaining").and_then(Value::as_f64))
}

/// Python `lane_metric(pid, wid)`: the first matching lane window.
fn lane_metric<'a>(lanes: &'a [Lane], provider: &str, window: &str) -> Option<&'a LaneWindow> {
    lanes
        .iter()
        .filter(|lane| lane.provider == provider)
        .flat_map(|lane| lane.windows.iter())
        .find(|metric| metric.id == window)
}

/// `datetime.fromtimestamp(ts, TORONTO).isoformat()`.
fn toronto_iso(ts: f64) -> String {
    let seconds = ts.floor() as i64;
    let nanos = ((ts - seconds as f64) * 1_000_000_000.0).round() as u32;
    let timestamp = Utc
        .timestamp_opt(seconds, nanos.min(999_999_999))
        .single()
        .unwrap_or_else(|| panic!("toronto_iso: {ts} is out of range"));
    let local = timestamp.with_timezone(&TORONTO);
    let naive = local.naive_local();
    let offset = local.offset().fix().local_minus_utc();
    let micros = naive.nanosecond() / 1_000;
    let base = if micros == 0 {
        naive.format("%Y-%m-%dT%H:%M:%S").to_string()
    } else {
        naive.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
    };
    let sign = if offset < 0 { '-' } else { '+' };
    let offset = offset.abs();
    format!("{base}{sign}{:02}:{:02}", offset / 3_600, (offset % 3_600) / 60)
}
