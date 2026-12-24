# ai-pace-rust

`ai-pace-rust` is a side-by-side Rust port of the `ai-pace` quota dashboard and
machine interfaces. It renders the same table, JSON and harness prompts, but a
frame reads pre-parsed caches instead of the network and 455 MB of history, so
a repaint costs milliseconds rather than seconds. Python `ai-pace` stays the
production dashboard and router: the Rust binary lives beside it under its own
name, its own state directory and its own environment seams.

## Build and install

Run from the repository root:

```sh
scripts/ai-pace-rust-build
```

The script runs `cargo build --release`,
then installs the result with `install -m 0755
target/release/ai-pace-rust ~/.local/bin/ai-pace-rust`. Rebuilding is
incremental, the installed copy is replaced in place, and the Python `ai-pace`
binary is untouched. Exit 0 means the binary is installed; exit 1 means a build
or install error.

The crate also builds and tests directly:

```sh
cargo test --release
```

That suite is the parity gate: golden CLI, render, state and cache cases must
match the recorded Python output. Tests route their state through the
`AI_PACE_RUST_*` seams and never read the live caches.

Help lists the full flag surface:

```sh
ai-pace-rust --help
```

Flags in the help text: `--quiet`, `--sync-if-due`, `--json`, `--context`,
`--for <harness>`, `--model <role>`, `--command <role>`, `--model-bench`,
`--kimi-bench`, `--watch [SECONDS]`, `--once`, `--details`, `--mobile`,
`--wide`, `--plain`, `--debug`, `--apply [--yes]`, `--history`, `--revert`,
`--export-history [path]`, `--at '<date>'`, plus `--help` and `--version`. The
usage line also accepts `--route-opencode`. Rust takes exact flag names only;
argparse prefix abbreviations such as `--js` are rejected.

## Benchmark and budgets

```sh
scripts/ai-pace-rust-bench            # 10 runs after 1 warmup
scripts/ai-pace-rust-bench --runs 3   # quicker pass
scripts/ai-pace-rust-bench --json     # machine result on stdout
scripts/ai-pace-rust-bench --plain    # ASCII output
```

The script prints the load average first, warns when it exceeds 6, and still
asserts the budgets. Both Python commands it runs write live Python state,
exactly like the running 5-second dashboards; they are not read-only. The Rust
side writes only under `~/.cache/ai-pace-rust`. Exit 0 means every budget passed,
1 means one failed, 2 means a usage error.

| ID | Check | Budget |
| --- | --- | --- |
| A1 | `ai-pace-rust --json`, warm cache | p50 <= 60 ms |
| A2 | `ai-pace-rust --json` after removing `usage-cache.json` | p50 <= 600 ms |
| A3 | `--watch` cold start with no snapshot: first frame, then quota | <= 100 ms; >= 4 frames in 5 s; snapshot written |
| A4 | warm `--once --plain --wide` frame proxy | p50 <= 50 ms |
| A4F | `--watch 1 --debug` frame counter for 3 s under `script` | >= 3 frames |
| A5 | `cargo test --release` | every suite green |
| P1 | `--context` | informational |

A1, A2, A4 and P1 run hyperfine with one warmup and `--runs N` timed runs, and
report the median. A2 uses `--setup 'rm -rf ~/.cache/ai-pace-rust/usage-cache.json'`
so each timed run parses the usage rows from scratch. A3 starts the binary in a
real pty with the snapshot and usage cache removed and waits for the first
painted frame, a sustained frame count, and the refresher's snapshot. A4F runs
`ai-pace-rust --watch 1 --debug` for three seconds and counts frame paints; it
proves the frame path does not block a 1-second tick, while A4 covers the
50 ms warm-frame budget with an external process proxy. `--json` output carries
the load, core count, binary paths, per-check timings, frame counters, verdicts
and notes, plus an `ok` flag.

The benchmark is destructive only to the Rust cache: it removes
`quota-snapshot.json` for A3 and `usage-cache.json` for A2 before those checks.
Do not run it in the middle of another `ai-pace-rust` watch if you need that
warm state; it will be rebuilt.

## How a frame is built

Watch mode splits fetching and cache maintenance from painting. A refresher
thread fetches `quota-axi --json --max-age 30s` (60 s timeout, stderr drained on
its own thread) immediately and then every 30 s, refreshing `usage-cache.json`
and the free-Flash verdict from the cached rows on every tick. It sends the
payload, cached rows and verdict over a channel; a failed fetch keeps the
previous snapshot and retries on the next tick. The thread exits when the
receiver is dropped.

Each frame then does no network and no SQLite read:

1. Drain the channel with `try_recv`, keeping the newest payload, rows and
   verdict. Before the first reading arrives, the loop paints a short
   `⏳ Loading…` frame so a cold start is visible immediately.
2. Rebuild the usage from the delivered cache file:
   `usage::workload_from_rows`, `usage::go_flash_spend_from_rows` and
   `usage::opendesign_spend_from_rows` reduce the cached rows,
   `usage::kimi_all_time_from_map` replaces `workload.kimi_spend`, and
   `claude::load` parses only appended JSONL bytes from
   `claude-usage-cache.json`.
3. `build::build` turns those inputs into a `State` in memory.
4. `render::render` (or `mobile::render_mobile` when `--mobile` or the terminal
   is narrower than 100 columns) paints the frame; `watch::watch_dashboard`
   clears it on a 1 s tick and holds the alternate screen on a terminal, so
   clear-frame paints never accumulate in scrollback. The loop re-reads the
   terminal width every frame, so a dashboard launched at the raw 27pt baseline
   before kitty-monitor-font scales it moves from the narrow cards to the full
   table instead of staying pinned to the launch size.

Live watch writes `routing-state.json` and re-applies the routing context file
per frame, exactly as Python's `watch_frame` does; `--at` frames only render.
SIGINT sets `watch::INTERRUPTED`, the loop repaints nothing more, restores the
alternate screen and exits 130; normal completion exits 0.

## Live source reload

`src/reload.rs` gives the Rust watch Python's `check_reload` behaviour without a
script to re-exec. A monitor thread compares the newest mtime under
`src/**` plus `Cargo.toml`/`Cargo.lock` against the installed
`~/.local/bin/ai-pace-rust`. When the source is newer it silently runs
`scripts/ai-pace-rust-build` with its output appended to
`~/.cache/ai-pace-rust/reload-build.log`, and hands the fresh binary's argv back
to the watch loop, which leaves the alternate screen and re-execs with the same
arguments before the next frame. Nothing is printed on the dashboard: the old
binary keeps painting until the swap, so a reload only shows as a normal next
frame. Only a binary newer than the newest source is exec'd, so an edit during
the build triggers another build instead of running stale code.

A failed build stays off-screen too and the old dashboard keeps painting; the
build log is the only trace, and the monitor retries only after the sources
change again. Reload activates only for the installed binary when the repo
source tree and build script exist. `AI_PACE_RUST_RELOAD=0` disables it, and the
benchmark sets that so its watch probes never rebuild mid-measurement. `--at`
and every one-shot mode never reload. A bare `ai-pace-rust` on a terminal already
watches by default, so the silently reloading dashboard is what `ai` opens.

One-shot modes (`--json`, `--context`, `--for`, `--model`, `--command`,
`--quiet`, `--once`, `--details`, `--wide`, `--mobile`, `--plain`, `--debug`,
`--model-bench`, `--history`, `--revert`, `--export-history`, `--sync-if-due`,
`--route-opencode`, `--apply`) share `resolve_payload`: a snapshot younger than
60 s is served as is, otherwise the binary prints `⏳ ai-pace-rust: fetching
quota…` to stderr and fetches once. Their state comes from the shared usage
cache and the same row-based free-Flash verdict as watch frames, matching
Python's output; `--at` never writes live state.

## Cache layout

All Rust state lives under `~/.cache/ai-pace-rust`, never Python's
`~/.cache/ai-pace`:

| Path | Contents |
| --- | --- |
| `quota-snapshot.json` | `{"fetched_at": <unix seconds>, "payload": <quota-axi output>}`, replaced through `.tmp` plus rename so frames read it without locking |
| `usage-cache.json` | schema 3: `db_path`, `watermark_ms`, `reconciled_ms`, windowed `rows`, all-time Kimi `kimi_all_time` with tokens and database cost per row, `kimi_checked_ms` |
| `usage-cache.bin` | compact mirror of the JSON cache, keyed by the JSON file's length and mtime for fast warm reads; stale mirrors fall back to JSON |
| `usage-cache.json.lock` | `flock` target that serialises usage-cache refreshes across processes |
| `claude-usage-cache.json` | schema 1: per JSONL file size, mtime, byte offset and parsed events, plus directory mtimes and walk order for warm-tree detection |
| `routing-state.json` | state written by one-shot modes and by each live watch frame |
| `backups/<batch>/` | copies made before an applied change |
| `history.jsonl` | append-only applied-change log |

Quota reads come from `quota-axi --json --max-age 30s`; the snapshot is fresh
for 60 s, and `AI_PACE_RUST_QUOTA_FILE` replaces both the subprocess and the cache
with one payload file. Usage is a delta parse: each tick reads rows newer than
`watermark_ms` minus 15 minutes, every 15 s a reconcile pass catches rows whose
`time_updated` rose, rows past 32 days are dropped, and the all-time Kimi map is
recounted every 24 h. A missing, corrupt, foreign-path or older-schema cache
rebuilds from scratch; an unchanged refresh skips rewriting the cache files.
Claude files are parsed from the cached offset while they only grew; a shrunk
file is re-parsed from byte 0, and an unchanged tree skips rewriting its cache.

## `AI_PACE_RUST_*` seams

Every live path is an environment seam. The Rust binary reads `AI_PACE_RUST_*`
first, then the Python alias when one exists, then the same default as
`dot_local/bin/executable_ai-pace`:

| Variable | Default |
| --- | --- |
| `AI_PACE_RUST_HOME` | `$HOME` |
| `AI_PACE_RUST_LC` (dotfiles checkout holding config sources) | `$HOME/linux-config` |
| `AI_PACE_RUST_SRC` (checkout that `--watch` rebuilds from) | where the binary was compiled |
| `AI_PACE_RUST_STATE_DIR` | `$HOME/.cache/ai-pace-rust` |
| `AI_PACE_RUST_OPENCODE_DB` (alias `AI_PACE_OPENCODE_DB`) | `$HOME/.local/share/opencode/opencode.db` |
| `AI_PACE_RUST_CLAUDE_PROJECTS` (alias `AI_PACE_CLAUDE_PROJECTS`) | `$HOME/.claude/projects` |
| `AI_PACE_RUST_CODEX_CONFIG` (alias `AI_PACE_CODEX_CONFIG`) | `$HOME/.codex/config.toml` |
| `AI_PACE_RUST_OPENCODE_BIN` | first `opencode` on `PATH`, else `$HOME/.opencode/bin/opencode` |
| `AI_PACE_RUST_QUOTA_BIN` | `quota-axi` on `PATH` |
| `AI_PACE_RUST_QUOTA_FILE` | unset; when set, replaces the quota subprocess with that JSON file |

Set `AI_PACE_RUST_HOME`, `AI_PACE_RUST_STATE_DIR` and `AI_PACE_RUST_OPENCODE_DB` to
temporary paths in tests and experiments. The fixture tests do this so they
never read or write live quota, usage, Claude or harness state.

## Write-flag guard

While Python stays in production, the Rust binary must not rewrite live harness
config. `--apply`, `--revert`, `--route-opencode` and a live `--sync-if-due`
exit 2 with `ai-pace-rust: write flags need AI_PACE_RUST_HOME until switch-over`
when `AI_PACE_RUST_HOME` is unset or empty. Setting it to a temporary home lets
the ported write paths and their golden tests run against a sandbox instead of
`~/.config/opencode/opencode.json`, `~/.claude/CLAUDE.md` or
`~/.codex/config.toml`. A `--sync-if-due` combined with `--at` is a dry run and
passes the guard.

## Known gaps

- Python `ai-pace` is still the production binary. Fish aliases, i3 blocks,
  systemd units and plugins are not repointed; that is a follow-up plan after
  the benchmark, tracked in `plans/ai-pace-rust.md`.
- `--export-history` calls `history::load_quota_payload`, which runs
  `quota-axi --json` with no 60 s timeout, unlike `snapshot::fetch_snapshot`.
- `history::abbrev_ds` is a private copy of `context::abbrev_ds`.
- `--json` key order and integer-shaped numbers are restored by
  `python_state_value` in `src/main.rs`; `types` serialization alone does not
  reproduce Python's ordering.
- `types::Warning` carries only `text`, so Python's ` — <sub>` suffix on a
  warning with a sub-message is unported; no golden case has one.
- Bare `--watch` is 1 s in the Rust binary; Python's is 5 s.
- The `--debug` `detail_lines` layout has no golden fixture at 160 columns.
- Argparse prefix abbreviations are unsupported by design.

## Python baseline pin

The Python original is not in this repository. `gen.py` and `gen_write.py` read it
from `AI_PACE_PY_ROOT`, default `~/linux-config`, a checkout of
[ai-cli-workflow](https://github.com/Kevin-Mok/ai-cli-workflow). As of 2026-12-23
both `--check` commands report drift, because Python `ai-pace` changed after the
fixtures were pinned. `cargo test` uses the committed fixtures and needs no Python.

The Rust goldens are generated from the Python sources and pinned by hash, so
the port cannot drift silently while `ai-pace` is edited:

- `tests/golden/BASELINE.json` records the sha256 of
  `dot_local/bin/executable_ai-pace`, `ai_pace_benchmark.py` and
  `ai_pace_history.py`.
- `python3 tests/golden/gen.py --check` exits 2 when a pinned
  source hash changed, 1 when a fixture differs, and 0 with `golden files
  match` otherwise.
- `python3 tests/golden/gen_write.py --check` does the same for the
  write-path file trees in `write_cases.jsonl`.
- After an intended Python change, run
  `python3 tests/golden/gen.py --write` and
  `python3 tests/golden/gen_write.py --write`, review the fixture
  diff, then re-run both `--check` commands and the Cargo suite.

Run the checks in a clean worktree: the main checkout may carry another
session's uncommitted `ai-pace` edits, which the baseline intentionally
rejects.
