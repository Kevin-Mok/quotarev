//! Routing context block and harness adapters, ported from `abbrev_ds`,
//! `context_block` and `for_harness` in `dot_local/bin/executable_ai-pace`.
//! owned by card context

use serde_json::{json, Value};

use crate::types::{FlashLimits, FreePool, State};

/// Interactive daily-driver model.
const OPENDESIGN_ECO: &str = "opendesign/deepseek-v4.1-flash-eco";
/// Paid Go Flash fallback model.
const GO_FLASH: &str = "opencode-go/deepseek-v4.1-flash";
/// Explicit free Flash model.
const FREE_FLASH: &str = "opencode/deepseek-v4.1-flash-free";
/// Free vision model.
const FREE_VISION: &str = "opencode/nemotron-3.5-super-vl-free";

/// Output-style rule injected into every routing context.
const CAVEMAN_RULE: &str = "Output style: caveman. Load and follow the `caveman` skill for every \
reply, including Plan mode; keep technical terms exact and commands unchanged.";

/// Shorten model names to the `ds-1214` spellings users read, from Python
/// `abbrev_ds`. Python applies six `re.sub` passes in order; the regexes are
/// hand-rolled here because the crate carries no regex dependency.
pub fn abbrev_ds(text: &str) -> String {
    let text = replace_scan(text, match_deepseek_full);
    let text = replace_scan(&text, match_deepseek_flash);
    let text = replace_scan(&text, match_flash);
    let text = replace_scan(&text, match_deepseek);
    let text = replace_scan(&text, match_ds_variant);
    replace_scan(&text, match_gemini_helium)
}

/// The rendered routing block, from Python `context_block`.
pub fn context_block(state: &State) -> String {
    let roles = &state.roles;
    let go = &state.opencode_go;
    let mut lines: Vec<String> = vec![
        "<!-- ai-pace:start -->".to_string(),
        "# ai-pace routing context".to_string(),
        format!("Generated: {} \u{b7} Z.ai {}", state.toronto, state.zai_window),
        CAVEMAN_RULE.to_string(),
        String::new(),
        "Active roles:".to_string(),
        format!(
            "- Editor / quick coding: {} ({})",
            roles.editor.model, roles.editor.abbr
        ),
        format!("- Planning / architecture: {}", roles.planning.command),
        format!("- Vision / feature slice: {}", roles.vision.command),
        format!(
            "- Overflow / subagents / overnight: {}",
            roles.overflow.model
        ),
        String::new(),
        "Rules:".to_string(),
        format!(
            "- Interactive daily driver: {} (oc); explicit free Flash: {} (ocf); paid Go fallback: {} (ocd).",
            OPENDESIGN_ECO, FREE_FLASH, GO_FLASH
        ),
        "- Free Flash uses its own daily quota for explicit ocf launches; paid Go Flash uses its independent 5h/weekly/monthly quota for ocd.".to_string(),
        format!(
            "- Free pool: {}; paid Go Flash is fallback only.",
            free_pool_line(&state.free_pool)
        ),
        "- Z.ai glm-5.4 low only when Toronto off-peak AND Z.ai 5h>30% AND weekly>15%.".to_string(),
        format!(
            "- od (Primary swarm / ds-1214): {}; local 7d spend ${:.2}/${:.0} is a manual check estimate, not a server percentage.",
            OPENDESIGN_ECO, state.opendesign.spend_7d_usd, state.opendesign.pool_7d_usd
        ),
        format!(
            "- When oc is throttled or below 20% 30d remaining, route Primary swarm / ds-1214 to {}.",
            OPENDESIGN_ECO
        ),
        // Python appends this line without `%` formatting, so the `%%` stays literal.
        "- MiniMax rolling 24h >$0.50/day Go or >$2.00/day Go Plus or 5h<25%% -> use ocf (free Flash) -> ocd (paid DeepSeek Flash). Cycle burn is informational only.".to_string(),
        format!(
            "- Never use opencode-go/gemini-4-argon for resumes; use {}.",
            FREE_VISION
        ),
        "- Claude Opus -p only before 15:00 Toronto; skip Opus 14:30-20:00 and save it for the 20:30 Firstmate kickoff.".to_string(),
    ];

    let free_flash = &state.free_flash;
    if !free_flash.enabled {
        let reason = free_flash.reason.as_deref().unwrap_or("unavailable");
        // Python `lines.insert(-3, ...)`: just above the MiniMax rule.
        let at = lines.len() - 3;
        lines.insert(at, format!("- Free ds-1214 guard disabled: {reason}."));
    }
    if let Some(limits) = &free_flash.limits {
        let mut detail = free_flash_limits_summary(limits);
        if detail.is_empty() {
            detail = "limits unknown".to_string();
        }
        if !limits.promo.is_empty() {
            detail.push_str("; ");
            detail.push_str(&limits.promo);
        }
        let at = lines.len() - 3;
        lines.insert(at, format!("- Free Flash 1214 limits: {detail}."));
    }

    if state.opendesign.recommended {
        let reason = match state.opendesign.reason.as_deref() {
            Some(reason) if !reason.is_empty() => reason,
            _ => "pressure",
        };
        lines.push(format!(
            "- oc {reason}: recommend {OPENDESIGN_ECO} for Primary swarm / ds-1214."
        ));
    }
    if let Some(burn) = go.daily_burn_pct {
        if burn > 3.3 {
            let monthly = go.monthly_remaining_pct.unwrap_or(0.0);
            let sustainable = go.sustainable_pct_day.unwrap_or(0.0);
            lines.push(format!(
                "- Informational cycle pace: Go monthly {monthly:.0}% left, burn {burn:.1}%/day ({sustainable:.2}%/day sustainable); worst-window burn drives any Go throttle."
            ));
        }
    }
    for warning in &state.warnings {
        if warning.text.starts_with("THROTTLE ") {
            continue;
        }
        lines.push(format!("- Warning: {}", warning.text));
    }

    lines.push("<!-- ai-pace:end -->".to_string());
    abbrev_ds(&lines.join("\n"))
}

/// One harness-specific view of the state, from Python `for_harness`. The
/// `Err` text is the Python `ValueError` message; the caller prefixes it with
/// `ai-pace-rs:` and exits 2.
pub fn for_harness(state: &State, harness: &str) -> Result<String, String> {
    let ctx = context_block(state);
    let roles = &state.roles;
    match harness {
        "opencode" => {
            let mut effort = "low";
            for lane in &state.lanes {
                if lane.provider == "zai" && lane.status == "SURPLUS" {
                    effort = "high";
                }
            }
            let value = json!({
                "model": OPENDESIGN_ECO,
                "small_model": OPENDESIGN_ECO,
                "provider": {
                    "opencode-go": {"models": {"deepseek-v4.1-flash": {"options": {
                        "reasoningEffort": "low"}}}},
                    "zai-coding-plan": {"models": {"glm-5.4": {"options": {
                        "reasoningEffort": effort}}}},
                },
                "context": ctx,
            });
            Ok(python_json_dumps(&value))
        }
        "claude" => Ok(format!(
            "{ctx}\n\nPlanning command: `{}`\n",
            roles.planning.command
        )),
        "codex" => {
            let model = if state.free_flash.enabled {
                FREE_FLASH
            } else {
                GO_FLASH
            };
            Ok(format!("# ai-pace codex adapter\nmodel = \"{model}\"\n\n{ctx}\n"))
        }
        "firstmate" => Ok(python_json_dumps(
            &serde_json::to_value(&state.recommendations.firstmate)
                .expect("firstmate recommendation is serializable"),
        )),
        "fish" => Ok(format!(
            "set -gx AI_PACE_EDITOR {}\nset -gx AI_PACE_PLANNING {}\nset -gx AI_PACE_VISION {}\nset -gx AI_PACE_OVERFLOW {}\n",
            shlex_quote(&roles.editor.model),
            shlex_quote(&roles.planning.command),
            shlex_quote(&roles.vision.model),
            shlex_quote(&roles.overflow.model),
        )),
        "generic" => Ok(ctx),
        other => Err(format!("unknown harness: {other}")),
    }
}

/// `json.dumps(value, indent=2)` with its default `ensure_ascii=True`.
fn python_json_dumps(value: &Value) -> String {
    let json = serde_json::to_string_pretty(value).expect("value is serializable");
    escape_non_ascii(&json)
}

/// Escapes every non-ASCII code point as Python's `ensure_ascii` does,
/// including surrogate pairs for astral code points.
fn escape_non_ascii(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let code = ch as u32;
        if code <= 0x7f {
            out.push(ch);
        } else if code > 0xffff {
            let value = code - 0x1_0000;
            let high = 0xd800 + (value >> 10);
            let low = 0xdc00 + (value & 0x3ff);
            out.push_str(&format!("\\u{high:04x}\\u{low:04x}"));
        } else {
            out.push_str(&format!("\\u{code:04x}"));
        }
    }
    out
}

/// `shlex.quote` for the ASCII model and command strings Python receives.
fn shlex_quote(text: &str) -> String {
    fn safe(ch: char) -> bool {
        ch.is_ascii_alphanumeric()
            || ch == '_'
            || matches!(ch, '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-')
    }
    if text.is_empty() {
        return "''".to_string();
    }
    if text.chars().all(safe) {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}

/// `free_pool_line` from the Python state helpers.
fn free_pool_line(pool: &FreePool) -> String {
    let head = match pool.status.as_str() {
        "FREE" => "open".to_string(),
        "EXHAUSTED" => format!(
            "empty, resets in {}",
            pool.resets_in.as_deref().unwrap_or("?")
        ),
        "BUFFER" => "buffer reached, using paid Go".to_string(),
        _ => "disabled".to_string(),
    };
    let mut line = format!(
        "{} ({} tok/24h, {} limit hits/24h)",
        head,
        fmt_tokens_short(pool.tokens_24h),
        pool.hits_24h
    );
    if !pool.track.is_empty() {
        line.push_str(&format!("; 24h track: {}", track_label(&pool.track)));
    }
    line
}

/// `TRACK_LABELS` from the Python state helpers.
fn track_label(track: &str) -> &str {
    match track {
        "ON_TRACK" => "on track",
        "BUFFER" => "buffer reached",
        "UNKNOWN" => "unknown (no limit history yet)",
        other => other,
    }
}

/// `free_flash_limits_summary` from the Python state helpers.
fn free_flash_limits_summary(limits: &FlashLimits) -> String {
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

/// `_fmt_token_count` from the Python state helpers: `%g` units, `None` for
/// a missing (or non-int) value.
fn fmt_token_count(value: Option<i64>) -> Option<String> {
    let value = value?;
    if value >= 1_000_000 && value % 1_000_000 == 0 {
        return Some(format!("{}M", fmt_g(value as f64 / 1_000_000.0)));
    }
    if value >= 1000 {
        return Some(format!("{}k", fmt_g(value as f64 / 1000.0)));
    }
    Some(value.to_string())
}

/// `_fmt_tokens_short` from the Python state helpers.
fn fmt_tokens_short(value: i64) -> String {
    if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 1000 {
        format!("{}k", value / 1000)
    } else {
        value.to_string()
    }
}

/// Python's `%g`: six significant digits, trailing zeros stripped.
fn fmt_g(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let mut exponent = 0i32;
    let mut scaled = value.abs();
    while scaled >= 10.0 {
        scaled /= 10.0;
        exponent += 1;
    }
    while scaled < 1.0 {
        scaled *= 10.0;
        exponent -= 1;
    }
    if exponent < -4 || exponent >= 6 {
        let mut mantissa = value / 10f64.powi(exponent);
        let mut digits = format!("{mantissa:.5}");
        if digits.trim_start_matches('-').parse::<f64>().unwrap_or(0.0) >= 10.0 {
            mantissa /= 10.0;
            exponent += 1;
            digits = format!("{mantissa:.5}");
        }
        let digits = strip_trailing_zeros(digits);
        if exponent < 0 {
            format!("{digits}e-{:02}", -exponent)
        } else {
            format!("{digits}e+{:02}", exponent)
        }
    } else {
        let decimals = (5 - exponent).max(0) as usize;
        strip_trailing_zeros(format!("{:.*}", decimals, value))
    }
}

fn strip_trailing_zeros(mut text: String) -> String {
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text
}

/// Applies one Python-style `re.sub` pass: scans left to right by byte offset,
/// replacing every non-overlapping match found by `matcher`.
fn replace_scan<F>(text: &str, mut matcher: F) -> String
where
    F: FnMut(&str, usize) -> Option<(usize, String)>,
{
    let mut out = String::with_capacity(text.len());
    let mut index = 0usize;
    while index < text.len() {
        if let Some((end, replacement)) = matcher(text, index) {
            out.push_str(&replacement);
            index = end;
        } else {
            let ch = text[index..]
                .chars()
                .next()
                .expect("index is a char boundary below text length");
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Python `\b` at `index`: the previous character is not a word character.
fn boundary_before(text: &str, index: usize) -> bool {
    if index == 0 {
        return true;
    }
    match text[..index].chars().next_back() {
        Some(ch) => !is_word(ch),
        None => true,
    }
}

/// Python `\b` at `index`: the next character is not a word character.
fn boundary_after(text: &str, index: usize) -> bool {
    if index >= text.len() {
        return true;
    }
    match text[index..].chars().next() {
        Some(ch) => !is_word(ch),
        None => true,
    }
}

/// ASCII case-insensitive literal prefix ending at the returned byte offset.
fn ci_prefix(text: &str, index: usize, literal: &str) -> Option<usize> {
    let end = index.checked_add(literal.len())?;
    if end > text.len() || !text.is_char_boundary(end) {
        return None;
    }
    if text[index..end].eq_ignore_ascii_case(literal) {
        Some(end)
    } else {
        None
    }
}

/// Exact literal prefix ending at the returned byte offset.
fn exact_prefix(text: &str, index: usize, literal: &str) -> Option<usize> {
    let end = index.checked_add(literal.len())?;
    if end > text.len() || !text.is_char_boundary(end) {
        return None;
    }
    if text[index..end] == *literal {
        Some(end)
    } else {
        None
    }
}

/// Runs `[-\s]+` and returns the end offset when at least one character matched.
fn take_dash_or_space(text: &str, index: usize) -> Option<usize> {
    let mut end = index;
    for ch in text[index..].chars() {
        if ch == '-' || ch.is_whitespace() {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    (end > index).then_some(end)
}

/// Runs `\s+` and returns the end offset when at least one character matched.
fn take_space(text: &str, index: usize) -> Option<usize> {
    let mut end = index;
    for ch in text[index..].chars() {
        if ch.is_whitespace() {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    (end > index).then_some(end)
}

/// `deepseek[-\s]+v4\.1[-\s]+flash(?:[-\s]+1214)?`, case-insensitive.
fn match_deepseek_full(text: &str, index: usize) -> Option<(usize, String)> {
    let end = ci_prefix(text, index, "deepseek")?;
    let end = take_dash_or_space(text, end)?;
    let end = ci_prefix(text, end, "v4.1")?;
    let end = take_dash_or_space(text, end)?;
    let end = ci_prefix(text, end, "flash")?;
    let end = match take_dash_or_space(text, end) {
        Some(extended) if exact_prefix(text, extended, "1214").is_some() => extended + 4,
        _ => end,
    };
    Some((end, "ds-1214".to_string()))
}

/// `deepseek[-\s]+flash(?:\s+1214)?`, case-insensitive.
fn match_deepseek_flash(text: &str, index: usize) -> Option<(usize, String)> {
    let end = ci_prefix(text, index, "deepseek")?;
    let end = take_dash_or_space(text, end)?;
    let end = ci_prefix(text, end, "flash")?;
    let end = match take_space(text, end) {
        Some(extended) if exact_prefix(text, extended, "1214").is_some() => extended + 4,
        _ => end,
    };
    Some((end, "ds-1214".to_string()))
}

/// `flash(?:[-\s]+1214)?`, case-insensitive.
fn match_flash(text: &str, index: usize) -> Option<(usize, String)> {
    let end = ci_prefix(text, index, "flash")?;
    let end = match take_dash_or_space(text, end) {
        Some(extended) if exact_prefix(text, extended, "1214").is_some() => extended + 4,
        _ => end,
    };
    Some((end, "ds-1214".to_string()))
}

/// `deepseek`, case-insensitive.
fn match_deepseek(text: &str, index: usize) -> Option<(usize, String)> {
    let end = ci_prefix(text, index, "deepseek")?;
    Some((end, "ds".to_string()))
}

/// `\bds-1214-(free|eco)\b`, case-sensitive.
fn match_ds_variant(text: &str, index: usize) -> Option<(usize, String)> {
    if !boundary_before(text, index) {
        return None;
    }
    let end = exact_prefix(text, index, "ds-1214-")?;
    for (variant, replacement) in [("free", "1214-free"), ("eco", "1214-eco")] {
        if let Some(after) = exact_prefix(text, end, variant) {
            if boundary_after(text, after) {
                return Some((after, replacement.to_string()));
            }
        }
    }
    None
}

/// `\bgemini-helium-([a-z]+)\b`, case-sensitive.
fn match_gemini_helium(text: &str, index: usize) -> Option<(usize, String)> {
    if !boundary_before(text, index) {
        return None;
    }
    let prefix_end = exact_prefix(text, index, "gemini-helium-")?;
    let mut end = prefix_end;
    for ch in text[prefix_end..].chars() {
        if ch.is_ascii_lowercase() {
            end += ch.len_utf8();
        } else {
            break;
        }
    }
    if end == prefix_end || !boundary_after(text, end) {
        return None;
    }
    Some((end, text[prefix_end..end].to_string()))
}
