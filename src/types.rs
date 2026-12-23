//! Rust mirrors of the JSON state and loader outputs produced by
//! `dot_local/bin/executable_ai-pace` and its helper modules.
//!
//! The shapes follow the Python implementation exactly, including keys that
//! Python omits when a piece of data is unavailable.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Token counters used by workload and usage rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tokens {
    pub input: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub output: i64,
    pub reasoning: i64,
}

/// One SQL `LIKE` probe over raw `session_message` data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawFlags {
    /// `lower(data) like '%free usage limit%'`
    pub free_usage_limit: bool,
    /// `data like '%FreeLimit%'`
    pub free_limit: bool,
    /// `data like '%FreeUsageLimit%'`
    pub free_usage_limit_marker: bool,
    /// `data like '%kimi-k3.1-pro%'`
    pub kimi_k3_1_pro: bool,
    /// `data like '%deepseek-v4.1-flash%'`
    pub deepseek_v4_1_flash: bool,
    /// `data like '%opendesign%'`
    pub opendesign: bool,
    /// `data like '%deepseek-v4.1-flash-free%'`
    pub deepseek_v4_1_flash_free: bool,
}

/// One `session_message` row with its parsed model, tokens and LIKE flags.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    pub id: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// `providerID/id`, `?/?` when the row has no model object.
    pub model: String,
    /// Token counters; zero when the row carries no `tokens` object.
    pub tokens: Tokens,
    /// `true` only when `data.tokens` parsed as an object, so a reducer can
    /// skip rows that Python's loaders skip.
    pub tokens_present: bool,
    pub cost: f64,
    /// `data.finish` when it is a string; quota detection only counts
    /// `stop`/`tool-calls`/`length`.
    pub finish: Option<String>,
    /// JSON text of `data.error`, empty when the row has none.
    pub error: String,
    pub raw_flags: RawFlags,
}

/// A `[timestamp_seconds, cost_usd]` pair.
pub type Event = [f64; 2];

/// `load_claude_usage` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClaudeUsage {
    pub available: bool,
    pub events: Vec<Event>,
}

/// `_finish_spend` output for a model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spend {
    pub tokens: Tokens,
    pub steps: i64,
    pub db_cost: f64,
    pub total_tokens: i64,
    pub cost_usd: f64,
}

/// One `24h` or `3d` workload window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    pub tokens: Tokens,
    pub steps: i64,
    pub models: BTreeMap<String, i64>,
    pub total_tokens: i64,
    pub kimi_cost_usd: f64,
    pub minimax_cost_usd: f64,
    pub deepseek_cost_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hybrid_cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hybrid_modeled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hybrid_day_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hybrid_night_tokens: Option<i64>,
}

/// `load_opencode_workload` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workload {
    pub db_path: String,
    pub available: bool,
    pub windows: BTreeMap<String, UsageWindow>,
    pub model_spend_24h: BTreeMap<String, Spend>,
    pub kimi_spend: Option<Spend>,
    pub error: Option<String>,
}

/// `load_go_flash_spend` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoFlashUsage {
    pub available: bool,
    pub events: Vec<Event>,
    pub error: Option<String>,
}

/// `load_opendesign_spend` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenDesignUsage {
    pub available: bool,
    pub events: Vec<Event>,
    pub spend_7d: f64,
    pub spend_7d_usd: f64,
    pub error: Option<String>,
}

/// The `inputs` object of a Python golden case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageData {
    pub claude: ClaudeUsage,
    #[serde(rename = "opencode")]
    pub workload: Workload,
    pub go_flash: GoFlashUsage,
    pub opendesign: OpenDesignUsage,
}

/// Published free-tier model limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlashLimits {
    pub context: Option<i64>,
    pub output: Option<i64>,
    pub rate_limit: Option<String>,
    pub promo: String,
}

/// Free Flash limit estimate from observed history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LimitEstimate {
    pub tokens_24h: i64,
    pub steps_24h: i64,
}

/// `detect_free_quota` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlashQuota {
    pub steps_24h: i64,
    pub tokens_24h: i64,
    pub hits_24h: i64,
    pub exhausted: bool,
    pub checked: bool,
    pub track: String,
    pub reason: String,
    pub limit_estimate: Option<LimitEstimate>,
    pub buffer_tokens_30m: i64,
    pub buffer_steps_30m: i64,
    pub buffer_reached: bool,
    pub buffer_until: Option<f64>,
    pub buffer_until_iso: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_tokens: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining_steps: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_hit_iso: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_iso: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Free Flash guard state (`free_flash` in the state payload).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FreeFlash {
    pub enabled: bool,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<FlashLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<FlashQuota>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_source: Option<String>,
}

/// `free_pool_summary` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FreePool {
    pub status: String,
    pub model: String,
    pub track: String,
    pub limit_estimate: Option<LimitEstimate>,
    pub remaining_tokens: Option<i64>,
    pub remaining_steps: Option<i64>,
    pub buffer_tokens_30m: i64,
    pub buffer_steps_30m: i64,
    pub buffer_reached: bool,
    pub until_iso: Option<String>,
    pub resets_in: Option<String>,
    pub steps_24h: i64,
    pub tokens_24h: i64,
    pub hits_24h: i64,
    pub checked: bool,
    pub last_hit_iso: Option<String>,
    pub reason: Option<String>,
}

/// `zen_free` block of the state payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ZenFree {
    pub text: String,
    pub vision: String,
    pub cost: String,
    pub limits: Option<FlashLimits>,
    pub quota: Option<FlashQuota>,
}

/// Local spend summary for a lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaneLocalSpend {
    pub available: bool,
    pub spend_7d_usd: f64,
    pub pool_7d_usd: f64,
    pub events: i64,
    pub manual_check: bool,
}

/// One quota or local-spend window inside a lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaneWindow {
    pub id: String,
    pub label: String,
    pub remaining_pct: f64,
    pub resets_in: String,
    pub resets_in_seconds: Option<i64>,
    pub resets_at: Option<String>,
    pub days_left: Option<f64>,
    pub sustain_pct_day: Option<f64>,
    pub sustain_abs_day: Option<f64>,
    pub unit: Option<String>,
    pub burn_multiple: Option<f64>,
    pub pool: Option<f64>,
    pub resets_ts: Option<f64>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_spend_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_check: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projected_remaining_pct: Option<f64>,
}

/// One provider lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub provider: String,
    pub name: String,
    pub available: bool,
    pub windows: Vec<LaneWindow>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exhausted_before_reset: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_spend: Option<LaneLocalSpend>,
}

/// `codex` block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Codex {
    pub model: Option<String>,
}

/// Traffic-light thresholds in the state payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thresholds {
    pub zai_5h_rem_pct: i64,
    pub zai_weekly_rem_pct: i64,
    pub go_free_tier_below_monthly_pct: i64,
    pub go_daily_burn_pct: f64,
}

/// `opencode_go` summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenCodeGo {
    pub monthly_remaining_pct: Option<f64>,
    pub daily_burn_pct: Option<f64>,
    pub sustainable_pct_day: Option<f64>,
    pub sustainable_usd_day: Option<f64>,
    pub free_tier: bool,
    pub throttled: bool,
    pub interactive_model: String,
}

/// `opendesign` plan summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenDesign {
    pub model: String,
    pub role: String,
    pub monthly_plan_usd: f64,
    pub eco_pool_7d_usd: f64,
    pub no_5h_rolling_cap: bool,
    pub concurrency: i64,
    pub top_credits_monthly_usd: f64,
    pub top_credits_window_free: bool,
    pub top_credits_separate_wallet: bool,
    pub cost_first_month_usd: f64,
    pub cost_first_month_cad_billed: f64,
    pub cost_regular_usd: f64,
    pub cost_regular_cad_billed: f64,
    pub spend_7d_usd: f64,
    pub pool_7d_usd: f64,
    pub spend_source: String,
    pub manual_check: bool,
    pub recommended: bool,
    pub reason: Option<String>,
}

/// Model rates in USD per million tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    pub input: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub output: f64,
}

/// FX assumptions used by the benchmark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fx {
    pub usd_cad: f64,
    pub hst: f64,
}

/// One interactive session replay entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchSession {
    pub label: String,
    pub end_context_tokens: i64,
    pub cost_usd: f64,
}

/// Quota remaining percentages keyed by window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuotaRemaining {
    #[serde(rename = "5h")]
    pub five_hour: Option<f64>,
    #[serde(rename = "7d")]
    pub seven_day: Option<f64>,
    #[serde(rename = "30d")]
    pub thirty_day: Option<f64>,
}

/// Kimi plan replay economics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReplayKimi {
    pub usable_m_tokens_per_cad_hybrid: Option<f64>,
    pub usable_m_tokens_per_cad_kimi: Option<f64>,
    pub copies_per_month_hybrid: Option<f64>,
    pub copies_per_month_100pct_kimi: Option<f64>,
}

/// MiniMax plan replay economics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanReplayMinimax {
    pub usable_m_tokens_per_cad_hybrid: Option<f64>,
    pub usable_m_tokens_per_cad_minimax: Option<f64>,
    pub copies_per_month_hybrid: Option<f64>,
    pub copies_per_month_100pct_minimax: Option<f64>,
}

/// One plan window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanWindow {
    pub pool_usd: f64,
    pub remaining_pct: Option<f64>,
    pub remaining_requests: Option<i64>,
    pub remaining_usd: Option<f64>,
    pub token_headroom_m: Option<f64>,
    pub sessions: BTreeMap<String, Option<i64>>,
}

/// `5h`, `7d` and `30d` plan windows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanWindows {
    #[serde(rename = "5h")]
    pub five_hour: PlanWindow,
    #[serde(rename = "7d")]
    pub seven_day: PlanWindow,
    #[serde(rename = "30d")]
    pub thirty_day: PlanWindow,
}

/// One subscription plan in the benchmark; the replay shape depends on the
/// provider the plan was priced for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan<Replay> {
    pub name: String,
    pub monthly_usd: f64,
    pub cad_monthly: f64,
    pub daily_ceiling_usd: f64,
    pub monthly_pool_usd: f64,
    pub five_hour_pool_usd: f64,
    pub weekly_pool_usd: f64,
    pub monthly_requests: i64,
    pub five_hour_requests: i64,
    pub weekly_requests: i64,
    pub upgrade_cad: Option<f64>,
    pub replay: Replay,
    pub windows: PlanWindows,
}

/// `go` and `go_plus` plans.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plans<Replay> {
    pub go: Plan<Replay>,
    pub go_plus: Plan<Replay>,
}

/// MiniMax benchmark block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MinimaxBench {
    pub model: String,
    pub rates_usd_per_million: Rates,
    pub sessions: Vec<BenchSession>,
    pub plans: Plans<PlanReplayMinimax>,
}

/// Benchmark guardrail thresholds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuardrailThresholds {
    pub daily_burn_pct: f64,
    pub rolling_24h_usd: RollingCaps,
    pub five_hour_remaining_pct: i64,
}

/// Per-plan rolling 24h spend caps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RollingCaps {
    pub go: f64,
    pub go_plus: f64,
}

/// Model guardrail output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Guardrail {
    pub triggered: bool,
    pub spend_available: bool,
    pub thresholds: GuardrailThresholds,
    pub rolling_24h_spend_usd: Option<f64>,
    pub daily_burn_pct: Option<f64>,
    pub daily_burn_usd_go: Option<f64>,
    pub daily_burn_usd_go_plus: Option<f64>,
    pub five_hour_remaining_pct: Option<f64>,
    pub reasons: Vec<String>,
    pub switch_to: Vec<String>,
    pub advice: String,
}

/// `3d` replay summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkReplay {
    pub period_days: i64,
    pub blended_rate_kimi_usd_per_m: Option<f64>,
    pub blended_rate_minimax_usd_per_m: Option<f64>,
    pub blended_rate_hybrid_usd_per_m: Option<f64>,
    pub cost_3d_kimi_usd: f64,
    pub cost_3d_minimax_usd: f64,
    pub cost_3d_deepseek_usd: f64,
    pub cost_3d_hybrid_usd: f64,
    pub hybrid_modeled: bool,
    pub tokens_3d: i64,
}

/// `build_kimi_bench` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KimiBench {
    pub primary_model: String,
    pub model: String,
    pub rates_usd_per_million: Rates,
    pub deepseek_flash_rates_usd_per_million: Rates,
    pub fx: Fx,
    pub quota_remaining_pct: QuotaRemaining,
    pub sessions: Vec<BenchSession>,
    pub plans: Plans<PlanReplayKimi>,
    pub minimax: MinimaxBench,
    pub workload: Workload,
    pub replay: BenchmarkReplay,
    pub model_spend_24h: BTreeMap<String, Spend>,
    pub kimi_spend_so_far: Option<Spend>,
    pub guardrail: Guardrail,
    pub minimax_guardrail: Guardrail,
}

/// Primary swarm role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RolePrimarySwarm {
    pub model: String,
    pub role: String,
    pub command: String,
    pub recommended: bool,
    pub reason: Option<String>,
}

/// Editor role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleEditor {
    pub model: String,
    pub abbr: String,
    pub command: String,
}

/// Planning role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RolePlanning {
    pub model: String,
    pub command: String,
}

/// Vision role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleVision {
    pub model: String,
    pub command: String,
}

/// Overflow role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoleOverflow {
    pub model: String,
    pub command: String,
}

/// `roles` block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Roles {
    pub primary_swarm: RolePrimarySwarm,
    pub editor: RoleEditor,
    pub planning: RolePlanning,
    pub vision: RoleVision,
    pub overflow: RoleOverflow,
}

/// Quick coding recommendation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationEditor {
    pub abbr: String,
    pub model: String,
}

/// Feature slice recommendation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationFeatureSlice {
    pub model: String,
    pub note: String,
}

/// Vision recommendation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationVision {
    pub model: String,
    pub note: String,
}

/// Architecture recommendation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationArchitecture {
    pub model: String,
}

/// Firstmate recommendation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationFirstmate {
    pub text_model: String,
    pub vision_model: String,
    pub text_command: String,
}

/// Primary swarm recommendation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationPrimarySwarm {
    pub model: String,
    pub recommended_model: String,
    pub role: String,
    pub recommended: bool,
    pub reason: Option<String>,
    pub note: String,
}

/// OpenDesign Go Plus recommendation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecommendationOpenDesignGoPlus {
    pub model: String,
    pub recommended: bool,
    pub reason: Option<String>,
}

/// `recommendations` block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recommendations {
    pub editor_quick_coding: RecommendationEditor,
    pub feature_slice: RecommendationFeatureSlice,
    pub vision: RecommendationVision,
    pub architecture: RecommendationArchitecture,
    pub firstmate: RecommendationFirstmate,
    pub primary_swarm: RecommendationPrimarySwarm,
    pub opendesign_go_plus: RecommendationOpenDesignGoPlus,
}

/// One dashboard warning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Warning {
    pub text: String,
}

/// The complete Python `build` state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub schema_version: i64,
    pub generated_at: String,
    pub generated_ts: f64,
    pub toronto: String,
    pub zai_window: String,
    pub zai_offpeak: bool,
    pub zai_eligible: bool,
    pub thresholds: Thresholds,
    pub opencode_go: OpenCodeGo,
    pub opendesign: OpenDesign,
    pub kimi_bench: KimiBench,
    pub codex: Codex,
    pub lanes: Vec<Lane>,
    pub zen_free: ZenFree,
    pub free_flash: FreeFlash,
    pub free_pool: FreePool,
    pub roles: Roles,
    pub recommendations: Recommendations,
    pub warnings: Vec<Warning>,
}
