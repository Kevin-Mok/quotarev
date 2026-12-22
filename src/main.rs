//! CLI shell for card `scaffold`: `--version` and `--help` only. The `wire`
//! card replaces the dispatch; every other invocation exits 70.
//! owned by card scaffold

use std::process::ExitCode;

const HELP: &str = r#"ai-pace-rs: quota pacing backend, harness adapters, and terminal dashboard.

Human output (no flags) is a merged quota + routing table. Machine interfaces:
  ai-pace-rs --quiet            refresh state only (for hooks/router)
  ai-pace-rs --sync-if-due      refresh + auto-apply safe knobs if stale >4 min
  ai-pace-rs --json             full machine state
  ai-pace-rs --context          plain-text policy block for harness prompts
  ai-pace-rs --for <harness>    opencode|claude|codex|firstmate|fish|generic
  ai-pace-rs --model <role>     editor|planning|vision|overflow -> model id
  ai-pace-rs --command <role>   launch command/flag string for role
  ai-pace-rs --model-bench      MiniMax M4 + Kimi Go $10 vs Go Plus $40 benchmark
  ai-pace-rs --kimi-bench       compatibility alias for --model-bench
  ai-pace-rs --watch [SECONDS]  live-refresh dashboard (default 5s; auto on TTY)
  ai-pace-rs --once             print one dashboard snapshot without watching
  ai-pace-rs --details          include all windows and absolute reset times
  ai-pace-rs --mobile           phone cards for narrow terminals (auto when even
                                the compact table does not fit the current width)
  ai-pace-rs --wide             always print the full table, even when narrow
  ai-pace-rs --plain            ASCII output, no glyphs/color (also NO_COLOR)
  ai-pace-rs --debug            add the paid-model debug block
  ai-pace-rs --apply [--yes]    write allowlisted harness config blocks/knobs
  ai-pace-rs --history          list applied changes
  ai-pace-rs --revert           restore most recent backup
  ai-pace-rs --export-history [path]
                                write deterministic usage-history JSON ledger
  ai-pace-rs --at '<date>'      test clock override; never writes live state
"#;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match argv.first().map(String::as_str) {
        Some("--version") => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help") | Some("-h") => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("ai-pace-rs: not implemented until card wire");
            ExitCode::from(70)
        }
    }
}
