//! CLI arguments mirroring the argparse options of Python `main`.
//!
//! `--help`/`-h` and `--version` are handled by `main` before parsing, as
//! argparse handles them; every other flag is parsed here.
//! owned by card args

use std::env;
use std::fmt;
use std::path::PathBuf;

/// Bare `--watch` interval. Python's `const` is 5.0; the settled plan decision
/// makes the Rust watch tick 1.0, so the bare flag is 1.0 here.
pub const DEFAULT_WATCH_SECONDS: f64 = 1.0;

/// argparse-style usage line for `ai-pace-rust`.
pub const USAGE: &str = concat!(
    "usage: ai-pace-rust [-h] [--json] [--quiet] [--model-bench] [--sync-if-due] ",
    "[--route-opencode] [--context] [--for HARNESS] [--model MODEL_ROLE] ",
    "[--command COMMAND_ROLE] [--watch [SECONDS]] [--once] [--details] [--debug] ",
    "[--plain] [--mobile] [--wide] [--at AT] [--apply] [--yes] [--history] ",
    "[--revert] [--export-history [EXPORT_HISTORY]]"
);

/// The Python docstring's flag list, with `ai-pace` renamed to `ai-pace-rust`
/// and the bare `--watch` default described as 1 s instead of Python's 5 s.
/// `main` prints this for `--help`/`-h`.
pub const HELP: &str = r#"ai-pace-rust: quota pacing backend, harness adapters, and terminal dashboard.

Human output (no flags) is a merged quota + routing table. Machine interfaces:
  ai-pace-rust --quiet            refresh state only (for hooks/router)
  ai-pace-rust --sync-if-due      refresh + auto-apply safe knobs if stale >4 min
  ai-pace-rust --json             full machine state
  ai-pace-rust --context          plain-text policy block for harness prompts
  ai-pace-rust --for <harness>    opencode|claude|codex|firstmate|fish|generic
  ai-pace-rust --model <role>     editor|planning|vision|overflow -> model id
  ai-pace-rust --command <role>   launch command/flag string for role
  ai-pace-rust --model-bench      MiniMax M4 + Kimi Go $10 vs Go Plus $40 benchmark
  ai-pace-rust --kimi-bench       compatibility alias for --model-bench
  ai-pace-rust --watch [SECONDS]  live-refresh dashboard (default 1s; auto on TTY)
  ai-pace-rust --once             print one dashboard snapshot without watching
  ai-pace-rust --details          include all windows and absolute reset times
  ai-pace-rust --mobile           phone cards for narrow terminals (auto when even
                                the compact table does not fit the current width)
  ai-pace-rust --wide             always print the full table, even when narrow
  ai-pace-rust --plain            ASCII output, no glyphs/color (also NO_COLOR)
  ai-pace-rust --debug            add the paid-model debug block
  ai-pace-rust --apply [--yes]    write allowlisted harness config blocks/knobs
  ai-pace-rust --history          list applied changes
  ai-pace-rust --revert           restore most recent backup
  ai-pace-rust --export-history [path]
                                write deterministic usage-history JSON ledger
  ai-pace-rust --at '<date>'      test clock override; never writes live state
"#;

/// The `--help`/`-h` text.
pub fn help() -> &'static str {
    HELP
}

/// Every flag Python `main` declares, with the same defaults.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Args {
    pub json: bool,
    pub quiet: bool,
    pub model_bench: bool,
    pub sync_if_due: bool,
    pub route_opencode: bool,
    pub context: bool,
    pub harness: Option<String>,
    pub model_role: Option<String>,
    pub command_role: Option<String>,
    pub watch: Option<f64>,
    pub once: bool,
    pub details: bool,
    pub debug: bool,
    pub plain: bool,
    pub mobile: bool,
    pub wide: bool,
    pub at: Option<String>,
    pub apply: bool,
    pub yes: bool,
    pub history: bool,
    pub revert: bool,
    pub export_history: Option<PathBuf>,
}

impl Args {
    /// Python's `dashboard = not any(action_flags)`. Empty strings are falsy
    /// in Python, so they do not count as an action either.
    pub fn is_dashboard(&self) -> bool {
        let text_action =
            |value: &Option<String>| value.as_deref().is_some_and(|text| !text.is_empty());
        !(self.json
            || self.quiet
            || self.model_bench
            || self.sync_if_due
            || self.route_opencode
            || self.context
            || text_action(&self.harness)
            || text_action(&self.model_role)
            || text_action(&self.command_role)
            || self.apply
            || self.history
            || self.revert
            || self.export_history.is_some())
    }
}

/// An argparse-style argument error: usage plus `ai-pace-rust: error: <msg>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgError {
    pub message: String,
}

impl ArgError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// The exact text `main` prints to stderr before exiting 2.
    pub fn report(&self) -> String {
        format!("{USAGE}\nai-pace-rust: error: {}\n", self.message)
    }
}

impl fmt::Display for ArgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ai-pace-rust: error: {}", self.message)
    }
}

impl std::error::Error for ArgError {}

/// Python `positive_watch_seconds` minus the `argument --watch:` prefix, which
/// the caller adds like argparse does. `NaN` passes because Python's
/// `seconds <= 0` is false for it.
pub fn positive_watch_seconds(value: &str) -> Result<f64, ArgError> {
    let seconds = python_float(value).ok_or_else(|| ArgError::new("must be a number"))?;
    if seconds <= 0.0 {
        return Err(ArgError::new("must be greater than 0"));
    }
    Ok(seconds)
}

/// Python `float(text)` for the forms argparse accepts: surrounding whitespace,
/// exponents, `inf`/`nan`, and a single underscore between two digits.
fn python_float(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if !trimmed.contains('_') {
        return trimmed.parse().ok();
    }
    let bytes = trimmed.as_bytes();
    let mut cleaned = String::with_capacity(trimmed.len());
    for (index, byte) in bytes.iter().enumerate() {
        let legal_underscore = *byte == b'_'
            && index > 0
            && bytes[index - 1].is_ascii_digit()
            && bytes
                .get(index + 1)
                .is_some_and(|next| next.is_ascii_digit());
        if !legal_underscore {
            cleaned.push(*byte as char);
        }
    }
    cleaned.parse().ok()
}

/// Parse the arguments that follow the program name. Exact flag names only:
/// no argparse prefix abbreviations (`--js` is unknown).
pub fn parse(argv: &[String]) -> Result<Args, ArgError> {
    let mut args = Args::default();
    let mut index = 0;
    while index < argv.len() {
        let token = argv[index].as_str();
        let (flag, inline) = match token.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (token, None),
        };

        match flag {
            "--json" => args.json = boolean(flag, inline)?,
            "--quiet" => args.quiet = boolean(flag, inline)?,
            "--model-bench" | "--kimi-bench" => args.model_bench = boolean(flag, inline)?,
            "--sync-if-due" => args.sync_if_due = boolean(flag, inline)?,
            "--route-opencode" => args.route_opencode = boolean(flag, inline)?,
            "--context" => args.context = boolean(flag, inline)?,
            "--once" => args.once = boolean(flag, inline)?,
            "--details" => args.details = boolean(flag, inline)?,
            "--debug" => args.debug = boolean(flag, inline)?,
            "--plain" => args.plain = boolean(flag, inline)?,
            "--mobile" => args.mobile = boolean(flag, inline)?,
            "--wide" => args.wide = boolean(flag, inline)?,
            "--apply" => args.apply = boolean(flag, inline)?,
            "--yes" => args.yes = boolean(flag, inline)?,
            "--history" => args.history = boolean(flag, inline)?,
            "--revert" => args.revert = boolean(flag, inline)?,
            "--for" => {
                args.harness = Some(take_value(argv, &mut index, flag, inline)?);
            }
            "--model" => {
                args.model_role = Some(take_value(argv, &mut index, flag, inline)?);
            }
            "--command" => {
                args.command_role = Some(take_value(argv, &mut index, flag, inline)?);
            }
            "--at" => {
                args.at = Some(take_value(argv, &mut index, flag, inline)?);
            }
            "--export-history" => {
                let value = match inline {
                    Some(value) => Some(value),
                    None => take_optional_value(argv, &mut index),
                };
                args.export_history =
                    Some(value.map_or_else(default_usage_history_path, PathBuf::from));
            }
            "--watch" => {
                let value = match inline {
                    Some(value) => Some(value),
                    None => take_optional_value(argv, &mut index),
                };
                args.watch = Some(match value {
                    Some(value) => positive_watch_seconds(&value).map_err(|err| {
                        ArgError::new(format!("argument --watch: {}", err.message()))
                    })?,
                    None => DEFAULT_WATCH_SECONDS,
                });
            }
            other => {
                return Err(ArgError::new(format!("unrecognized arguments: {other}")));
            }
        }
        index += 1;
    }

    if args.watch.is_some() && args.once {
        return Err(ArgError::new("--watch and --once cannot be combined"));
    }
    if args.mobile && args.wide {
        return Err(ArgError::new("--mobile and --wide cannot be combined"));
    }
    if args.watch.is_some() && !args.is_dashboard() {
        return Err(ArgError::new("--watch only applies to the dashboard"));
    }
    Ok(args)
}

fn default_usage_history_path() -> PathBuf {
    let home = match env::var_os("AI_PACE_RUST_HOME") {
        Some(value) if !value.is_empty() => PathBuf::from(value),
        _ => match env::var_os("HOME") {
            Some(value) if !value.is_empty() => PathBuf::from(value),
            _ => PathBuf::from("/"),
        },
    };
    home.join(".local/state/ai-pace/usage-history.json")
}

fn boolean(flag: &str, inline: Option<String>) -> Result<bool, ArgError> {
    match inline {
        Some(value) => Err(ArgError::new(format!(
            "argument {flag}: ignored explicit argument '{value}'"
        ))),
        None => Ok(true),
    }
}

/// argparse's option/number rule: a token that starts with `-` is an option
/// unless it parses as a number.
fn looks_like_option(token: &str) -> bool {
    token.starts_with('-') && token.parse::<f64>().is_err()
}

fn take_value(
    argv: &[String],
    index: &mut usize,
    flag: &str,
    inline: Option<String>,
) -> Result<String, ArgError> {
    if let Some(value) = inline {
        return Ok(value);
    }
    if let Some(next) = argv.get(*index + 1) {
        if !looks_like_option(next) {
            *index += 1;
            return Ok(next.clone());
        }
    }
    Err(ArgError::new(format!(
        "argument {flag}: expected one argument"
    )))
}

fn take_optional_value(argv: &[String], index: &mut usize) -> Option<String> {
    let next = argv.get(*index + 1)?;
    if looks_like_option(next) {
        return None;
    }
    *index += 1;
    Some(next.clone())
}
