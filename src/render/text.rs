//! Text helpers for the table renderer: ANSI stripping, the DeepSeek model
//! shorthand, and the compact number formats Python builds with f-strings and
//! `%g`. Split out of `render.rs` by card `split-render` with no behavior
//! change.

/// Python `EM_DASH`, the empty-cell marker shared by every row and detail line.
pub(super) const EM_DASH: &str = "\u{2014}";

/// Strips `\x1b[<digits and semicolons>m` sequences, Python's `ANSI_RE`.
pub(super) fn strip_ansi(text: &str) -> String {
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
pub(super) fn fmt_g(value: f64) -> String {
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
pub(super) fn commas(value: f64) -> String {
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

/// Python `asc`: the ASCII stand-in for the em dash under `--plain`.
pub(super) fn asc(value: &str, plain: bool) -> String {
    if plain {
        value.replace(EM_DASH, "-")
    } else {
        value.to_owned()
    }
}
