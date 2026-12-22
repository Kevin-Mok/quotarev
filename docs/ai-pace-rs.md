# ai-pace-rs build and benchmark

`ai-pace-rs` is a side-by-side Rust port of the `ai-pace` quota dashboard and
machine interfaces, built so the render path reads cached state and never waits
on the network. This page covers how to build and install it, how the benchmark
script gates on the acceptance budgets, where its caches live, and which
`AI_PACE_RS_*` seams keep tests and experiments away from live state.

Python `ai-pace` stays the production dashboard and router. `ai-pace-rs` is
installed beside it, under a separate name and a separate state directory, and
never rewrites Python's cache. Until the `wire` card lands, `ai-pace-rs`
answers only `--version` and `--help`; every other invocation exits 70 with
`ai-pace-rs: not implemented until card wire`.

## Build and install

Run from the repository root:

```sh
scripts/executable_ai-pace-rs-build
```

The script runs `cargo build --release --manifest-path ai-pace-rs/Cargo.toml`,
then `install -m 0755 ai-pace-rs/target/release/ai-pace-rs
~/.local/bin/ai-pace-rs`. Rebuilding is incremental, and the installed copy is
replaced in place, so the Python `ai-pace` binary is untouched. It exits 0 on
success and 1 on a build or install error. Pass `--plain` (or set `NO_COLOR`)
for ASCII output.

The crate itself also builds and tests with plain Cargo:

```sh
cargo test --release --manifest-path ai-pace-rs/Cargo.toml
```

That suite is the parity gate: golden CLI, render and JSON cases must match the
Python output. Test-only state goes through the `AI_PACE_RS_*` seams, never the
live caches.

## Benchmark

```sh
scripts/executable_ai-pace-rs-bench            # 10 runs after 1 warmup
scripts/executable_ai-pace-rs-bench --runs 3   # quicker pass
scripts/executable_ai-pace-rs-bench --json     # machine result on stdout
scripts/executable_ai-pace-rs-bench --plain    # ASCII output
```

The script prints the load average first, warns when it exceeds 6, and still
asserts the budgets. Both Python commands it runs write live Python state,
exactly like the running 5-second dashboards; they are not read-only. The Rust
side only writes under `~/.cache/ai-pace-rs`. It exits 0 when every budget
passes, 1 when one fails, and 2 on a usage error.

| ID | Check | Budget |
| --- | --- | --- |
| A1 | `ai-pace-rs --json`, warm cache | p50 <= 60 ms |
| A2 | `ai-pace-rs --json` after removing `usage-cache.json` | p50 <= 600 ms |
| A3 | `--watch` cold start with no snapshot: first frame, then quota | <= 100 ms; >= 4 frames in 5 s; snapshot written |
| A4 | warm `--once --plain --wide` frame proxy | p50 <= 50 ms |
| A4F | `--watch 1 --debug` frame counter for 3 s under `script` | >= 3 frames |
| A5 | `cargo test --release` | every suite green |
| P1 | `--context` | informational |

A1, A2, A4 and P1 run hyperfine with one warmup and `--runs N` timed runs, and
report the median. A2 uses `--setup 'rm -rf ~/.cache/ai-pace-rs/usage-cache.json'`
so each timed run parses the usage rows from scratch. A3 starts the binary in a
real pty with the snapshot and usage cache removed and waits for the first
painted frame, a sustained frame count, and the refresher's snapshot. A4F runs
`ai-pace-rs --watch 1 --debug` for three seconds and counts frame paints; it
proves the frame path does not block a 1-second tick, while A4 covers the
50 ms warm-frame budget with an external process proxy. `--json` output carries
the load, core count, binary paths, per-check timings, frame counters, verdicts
and notes, plus an `ok` flag.

The benchmark is destructive only to the Rust cache: it removes
`quota-snapshot.json` for A3 and `usage-cache.json` for A2 before those checks.
Do not run it in the middle of another `ai-pace-rs` watch if you need that
warm state; it will be rebuilt.

## Cache layout

All Rust state lives under `~/.cache/ai-pace-rs`, never Python's
`~/.cache/ai-pace`:

| Path | Contents |
| --- | --- |
| `quota-snapshot.json` | `{"fetched_at": <unix seconds>, "payload": <quota-axi output>}`, replaced by write-to-temp-then-rename so frames read it without locking |
| `usage-cache.json` | OpenCode usage rows, schema, watermark and Kimi bookkeeping |
| `usage-cache.json.lock` | `flock` target that serialises usage-cache refreshes |
| `claude-usage-cache.json` | per-JSONL-file byte offsets and parsed Claude events |
| `routing-state.json` | routing decision written by `--quiet` |
| `backups/<batch>/` | copies made before an applied change |
| `history.jsonl` | append-only applied-change log |

Quota reads come from `quota-axi --json --max-age 30s`; the snapshot is fresh
for 60 s. Usage is a delta parse: each tick reads rows newer than the watermark
minus 15 minutes, and every 15 s a reconcile pass checks rows updated recently.
Claude events are parsed from the cached byte offset when the file only grew.

## `AI_PACE_RS_*` seams

Every live path is an environment seam. The Rust binary reads `AI_PACE_RS_*`
first, then the Python alias when one exists, then the same default as
`dot_local/bin/executable_ai-pace`:

| Variable | Default |
| --- | --- |
| `AI_PACE_RS_HOME` | `$HOME` |
| `AI_PACE_RS_LC` | `$HOME/linux-config` |
| `AI_PACE_RS_STATE_DIR` | `$HOME/.cache/ai-pace-rs` |
| `AI_PACE_RS_OPENCODE_DB` (alias `AI_PACE_OPENCODE_DB`) | `$HOME/.local/share/opencode/opencode.db` |
| `AI_PACE_RS_CLAUDE_PROJECTS` (alias `AI_PACE_CLAUDE_PROJECTS`) | `$HOME/.claude/projects` |
| `AI_PACE_RS_CODEX_CONFIG` (alias `AI_PACE_CODEX_CONFIG`) | `$HOME/.codex/config.toml` |
| `AI_PACE_RS_OPENCODE_BIN` | `opencode` on `PATH`, else `$HOME/.opencode/bin/opencode` |
| `AI_PACE_RS_QUOTA_BIN` | `quota-axi` |
| `AI_PACE_RS_QUOTA_FILE` | unset; when set, replaces the quota subprocess with that JSON file |

Set `AI_PACE_RS_HOME`, `AI_PACE_RS_STATE_DIR` and `AI_PACE_RS_OPENCODE_DB` to
temporary paths in tests and experiments. The fixture tests do this so they
never read or write live quota, usage, Claude or harness state.

## Write-flag guard

While Python stays in production, the Rust binary must not rewrite live harness
config. `--apply`, `--revert`, `--sync-if-due` and `--route-opencode` exit 2
with `ai-pace-rs: write flags need AI_PACE_RS_HOME until switch-over` when
`AI_PACE_RS_HOME` is unset. Setting it to a temporary home lets the ported write
paths and their golden tests run against a sandbox instead of
`~/.config/opencode/opencode.json`, `~/.claude/CLAUDE.md` or
`~/.codex/config.toml`.
