# ai-pace-rust: Rust port of ai-pace with incremental caches

Status: completed 2026-12-23. Ported, benchmarked, and documented; Python `ai-pace` remains production.
This file is the living ExecPlan at `plans/ai-pace-rust.md`, tracked in
`~/linux-config`. The worker prompt in
[Worker prompt](#worker-prompt) is saved to `prompts/ai-pace-rust.md` in the same
commit, `docs(plan): add ai-pace-rust`.

Workers: before your card, follow the rules under
[Worker prompt](#worker-prompt), section Optimized Prompt. The orchestrator
launches you with `handoff-sa` in worktree `.worktrees/ai-pace-rust-<card-id>` on
branch `ai-pace-rust-<card-id>`.

## Purpose and observable outcome

Rewrite `ai-pace` in Rust as a side-by-side binary `ai-pace-rust` that renders the
same dashboard and machine interfaces from an incremental cache, so a frame never
waits on the network or re-parses history. Benchmark it against the Python
`ai-pace` that stays in production untouched.

Done means all of this is observable:

1. `ai-pace-rust --json`, `--context`, `--for`, `--model`, `--command`, `--once`,
   `--watch`, `--details`, `--debug`, `--plain`, `--wide`, `--mobile`, `--at`,
   `--model-bench`, `--apply`, `--revert`, `--history`, `--export-history`,
   `--sync-if-due` and `--route-opencode` exist with the Python exit codes.
2. `cargo test --release --manifest-path ai-pace-rust/Cargo.toml` exits 0 with
   every golden suite green (byte parity for text output, semantic parity for
   JSON).
3. `python3 ai-pace-rust/tests/golden/gen.py --check` exits 0.
4. `scripts/executable_ai-pace-rust-bench --runs 10` prints a table with both
   binaries and exits 0 only when Rust meets the budgets in
   [Acceptance budgets](#acceptance-budgets).
5. The three Python sources and their tests are byte-identical to their state at
   the start of the work (sha256 recorded in the plan).
6. `~/.cache/ai-pace/` (Python state) is never written by `ai-pace-rust`.

## Current context

Facts from planning on 2026-12-22, each grounded in a command output. Timings
were taken while 4 Python watch instances were running and the load average was
49 on 12 cores, so treat them as upper bounds.

| Fact | Evidence |
| --- | --- |
| One frame costs `quota-axi --json` 2.63 s + `build` 0.95 s + `free_flash_guard` 0.13 s; import 0.06 s; `render` 0.002 s. Sleep is 5 s, so a frame period is about 8.7 s and the screen is frozen during the work. | timing harness on the module; `watch_dashboard` loop |
| Under load the same `quota-axi --json` took 8.2 s; with `--max-age 60s` it took 4.2 s under load and 0.40 s when idle. | `hyperfine` (load 49); `/usr/bin/time` x3 (idle) |
| `build` makes 57,628 `json.loads` calls per frame (0.55 s) plus Python loops; SQLite `execute` is only 0.11 s. | `cProfile` on `build` |
| `load_claude_usage` walks 272 JSONL files (455 MB) and took 13.5 s. `build` calls it lazily only for the `claude` lane when no burn multiple exists, so some frames freeze for 13 s+. | standalone timing; call site in `build` |
| `quota-axi` is a Node 23.6 CLI (27,924 lines of JS). It supports `--max-age <0-1h>` and documents: a provider's last successful reading is served while younger than that bound, and processes starting together make one vendor read. | `quota-axi --help` |
| `opencode.db` is 525 MB. `session_message` has an index on `time_created`, none on `time_updated`. 3 days: 21,067 rows / 43.2 MB. 32 days: 36,126 rows / 75.6 MB. 355 of the 21,067 rows were updated more than 60 s after creation, so rows mutate. | SQLite read-only probes |
| 32-day full fetch of `data` takes 222 ms in SQLite alone; a 15-minute lookback returns 421 rows; a 32-day `time_updated > ?` reconcile scan takes 39 ms; the all-time `LIKE '%kimi-k3.1-pro%'` scan takes 80 ms. | SQLite read-only probes |
| `AI_PACE_USE_CACHE` is read once in `main` and set nowhere, and it still refreshes. | `grep -rn AI_PACE_USE_CACHE` |
| Python sources: `executable_ai-pace` 2617 lines, `ai_pace_benchmark.py` 701, `ai_pace_history.py` 522. Tests: `test_ai_pace_lanes.py` 107 tests, `test_ai_pace_clock_daily.py` 16, `test_ai_pace_start_clock.py` 16, `test_ai_pace_mobile.py` 15, `test_ai_pace_agy.py` 7. | `wc -l`; `grep -c 'def test_'` |
| Baseline pytest on the dirty tree: 2 failed, 143 passed in 182 s. Failures: `test_ai_pace_lanes.py::AiPaceMiniMaxBenchmarkTest::test_glm_cycle_spike_is_informational_not_a_critical_alarm` and `test_ai_pace_mobile.py::AiPaceMobileRenderTest::test_color_table_fits_a_narrow_zoom_with_status_words`. | `python3 -m pytest tests/test_ai_pace_*.py -q` (4 files) |
| `dot_local/bin/executable_ai-pace` is dirty, was modified at 15:59 today, grew by a few lines during planning, and 4 watch processes run from it. `tests/test_ai_pace_clock_daily.py` appeared during planning. Someone is editing ai-pace right now. | `git status --short`; `ps`; two `grep -n` runs 20 minutes apart |
| Toolchain: rustc 1.99.1, cargo 1.99.1, gcc, hyperfine, strace, pytest 9.0.2. No `perf`. Go 1.22.2 is old. | `command -v`; `--version` |
| No `Cargo.toml` or `go.mod` is tracked. This is the first compiled project in the repo. | `git ls-files` |
| CLI output rules: emojis by default, `--plain`, `NO_COLOR`, progress lines for slow steps, aligned columns. | `references/cli-and-shell.md` |

## Scope boundaries

In scope:

- A Cargo crate `ai-pace-rust/` at the repo root with a lib and one binary named
  `ai-pace-rust`, installed to `~/.local/bin/ai-pace-rust` by a repo script.
- Golden fixtures generated from the Python sources, committed, and used by the
  Rust tests as the definition of correct output.
- Two caches under `~/.cache/ai-pace-rust/`: a quota snapshot and a pre-parsed
  usage cache. A Claude JSONL offset cache.
- A benchmark script that times both binaries and gates on budgets.
- Docs: `docs/ai-pace-rust.md`, one `docs/smoke-tests.md` entry, one README line.

Out of scope:

- Any edit to `dot_local/bin/executable_ai-pace`,
  `dot_local/bin/ai_pace_benchmark.py`, `dot_local/bin/ai_pace_history.py`, or
  `tests/test_ai_pace_*.py`.
- Repointing callers (fish, i3, systemd, plugins, aliases) to the Rust binary.
  That is a follow-up plan after the benchmark.
- Re-implementing provider quota APIs in Rust. `quota-axi` stays the fetcher.
- Writing live harness configs. Write flags require `AI_PACE_RUST_HOME` until the
  switch-over plan removes the guard.
- Argparse prefix abbreviations (`--js` for `--json`). Rust accepts exact flag
  names only; the switch-over plan audits callers.

## Target design

```
quota-axi --json --max-age 30s        opencode.db / ~/.claude/projects
        | 0.4 s, every 30 s                     | delta rows only, every tick
        v                                       v
  quota-snapshot.json  --------------->  usage-cache.json + claude offsets
        | read-only, never blocks              |
        +----------------+---------------------+
                         v
              build(now, quota, free_flash, usage)   pure, from memory
                         v
              render -> repaint (1 s tick)
```

- Watch mode never waits on the network. A refresher thread rewrites
  `quota-snapshot.json` every 30 s. Frames read the snapshot without locking
  because the writer replaces the file atomically.
- One-shot machine modes (`--json`, `--context`, `--for`, `--model`,
  `--command`, `--quiet`) use the snapshot when it is younger than 60 s and
  otherwise fetch once, printing a progress line to stderr.
- Usage is parsed once into `UsageRow` records. Each tick reads only rows with
  `time_created > watermark - 15 min`. Every 15 s a reconcile pass reads rows
  with `time_created > now - 32d AND time_updated > last_reconcile`. Rows older
  than 32 days are dropped. A missing or corrupt cache triggers a full load.
- The all-time Kimi total is kept as a map `row id -> tokens` because it has no
  time window. It is recounted in full every 24 h.
- Claude JSONL files are parsed from a stored byte offset. A file that shrank is
  re-parsed from the start.
- The Python `build` is pure given its inputs, so Rust `build` takes the loader
  outputs as arguments. Golden tests feed both sides the same inputs.

## Decisions already settled

| Decision | Value | Reason |
| --- | --- | --- |
| Language | Rust | User's choice. The architecture gives most of the win in any language; Rust adds ~3 ms startup and the fastest delta parse. |
| Port scope | Full port | User's choice. Write flags are ported and tested under `AI_PACE_RUST_HOME`. |
| Rollout | Side-by-side `ai-pace-rust` | User's choice. Python keeps running production, including in-flight edits. |
| Quota fetch | `quota-axi --json --max-age 30s`, no `--provider` filter | Restricting providers saved 0.3 s of 2.6 s and risks dropping a lane `build` reads. |
| Quota staleness | Up to 60 s | Quota windows are 5 h and 7 d. |
| Default watch tick | 1.0 s (`--watch SECONDS` overrides) | Python's 5 s was hiding work time; "snappy" needs a faster tick. Deviation is documented. |
| State directory | `~/.cache/ai-pace-rust/` | Never collides with Python's `~/.cache/ai-pace/`. |
| Write flags | Exit 2 unless `AI_PACE_RUST_HOME` is set | Protects live `opencode.json`, `CLAUDE.md`, `config.toml` while Python is production. |
| JSON parity | Semantic for `--json` and state files, byte for every text render | Float formatting differs at the last bit; text is what users compare. |
| Width | Embed a table generated from Python's `dwidth` | Exact parity by construction; no Unicode version drift. |
| Rounding | Python `round(x, n)` equals `format!("{:.*}", n, x).parse::<f64>()` | Rust `f64::round` is half away from zero; Python is half to even on the exact binary value. |
| Negative division | `//` and `%` become `div_euclid` and `rem_euclid` | Rust `/` and `%` truncate toward zero. |
| Parallel writers | `handoff-sa --dir` into `.worktrees/ai-pace-rust-<card-id>` on branch `ai-pace-rust-<card-id>` | AGENTS.md exception for parallel writers; `xqc-swarm` and `handoff-sa`. |
| Worker model | `opendesign/deepseek-v4.1-flash-eco` (ds-1214) | Plan default; the user named no model. |
| Python baseline | Working tree at start, sha256 pinned in `BASELINE.json` | The file is being edited; fixtures name what they were generated from. |

## Prior art

Checked with `gh api` on 2026-12-22. Reference only; copy nothing without the
MIT notice.

| Repo | Lang | License | Reusable idea |
| --- | --- | --- | --- |
| `ccusage/ccusage` | Rust | MIT | `rust/adapters/opencode/src/loader/`: read-only SQLite over OpenCode's JSON `data` column. |
| `Piebald-AI/splitrail` | Rust | MIT | `src/contribution_cache/`: per-message incremental cache keyed by hash. |
| `graykode/abtop` | Rust | MIT | Rows cached and re-queried only on a slow tick; cached quota JSON. |
| `akitaonrails/ai-usagebar` | Rust | MIT | `rusqlite` bundled + quota fetch in one small binary. |

Crates: `rusqlite` 0.44.0 (`bundled`) and `ureq` 3.6.0 were verified on
crates.io and docs.rs on 2026-12-22. `serde_json`, `chrono`, `chrono-tz` and
`libc` are resolved by `cargo add` in the `scaffold` card. No tokio, no clap,
no async runtime.

## Acceptance budgets

Measured by `scripts/executable_ai-pace-rust-bench` with hyperfine, 10 runs after
1 warmup, load average printed beside the result. The script warns when load
exceeds 6 and still asserts.

| ID | Check | Budget | Python today |
| --- | --- | --- | --- |
| A1 | `ai-pace-rust --json`, warm cache, p50 | <= 60 ms | about 3.7 s |
| A2 | `ai-pace-rust --json`, usage cache removed, snapshot present, p50 | <= 600 ms | about 3.7 s |
| A3 | `--watch` cold start with no snapshot: first frame | <= 100 ms, then quota arrives within 5 s without blocking | 2.6 s to first frame |
| A4 | Watch frame on the `load_claude_usage` path, warm | <= 50 ms | 13.5 s |
| A5 | Golden parity | every suite green | n/a |

## Worker prompt

### Target

Build one plan card of the Rust port so that a ds-1214 worker finishes it
without asking a question.

- Expert gap: a performance engineer removes the network call from the render
  path, makes state a pure function of cached inputs, and proves parity with
  golden files from the incumbent before benchmarking. "Rewrite in Rust" alone
  fixes none of the 2.6 s and 13.5 s stalls.
- Raw material: the three Python sources, the 161 Python tests and their
  helpers, `quota-axi --help`, the read-only `opencode.db`, `/tmp/opencode/quota.json`.
- Methods and tools: golden-file differential tests, hyperfine warm and cold,
  watermark plus lookback plus periodic reconcile, `flock` for cross-process
  cache writes, budget-based acceptance.
- Outside judge: `cargo test` golden suites, `gen.py --check`, and the bench
  script's budget assertions, all runnable by the worker.

### Success Criteria

A card is done when its done-check command exits 0 with the stated output, its
commit exists, and its report lists files, commands with exit codes and risks.
The plan is done when every item under "Done means" is observable.

### External Context

- `dot_local/bin/executable_ai-pace` - the specification; referenced by function
  name because the file is being edited and line numbers drift. Loaded by the
  worker for the functions its card names.
- `dot_local/bin/ai_pace_benchmark.py`, `dot_local/bin/ai_pace_history.py` -
  same. Referenced.
- `tests/test_ai_pace_lanes.py` - fixture helpers `quota_with_cursor`,
  `throttled_quota`, `benchmark_quota`, `message_row`. Referenced.
- `references/cli-and-shell.md` - output rules for the bench script. Loaded.
- `AGENTS.md` - commit, push and report rules. Loaded by the harness.
- `plans/ai-pace-rust.md` - this plan. Loaded.

### Optimized Prompt

```prompt
You implement exactly one card of the plan file plans/ai-pace-rust.md: card {{CARD_ID}}.

<goal>
Make the card's done-check command exit 0 with the output the card states. Nothing else counts as done.

<rules>
- Read the card, then read only the Python functions the card names, in dot_local/bin/executable_ai-pace, ai_pace_benchmark.py and ai_pace_history.py. Navigate by function name; line numbers in the repo drift.
- Create or edit only the files the card lists. Never touch dot_local/bin/*ai-pace*, tests/test_ai_pace_*.py, or another card's files.
- Write the card's RED test first and run it. Confirm it fails for the reason the card states. Then write the minimum code that makes it pass.
- Port Python behavior literally. These three rules are mandatory: Python round(x, n) is format!("{:.*}", n, x).parse::<f64>() in Rust; Python // and % become div_euclid and rem_euclid; every SQL LIKE is evaluated on the raw data text with ASCII case-insensitive matching, never on parsed fields.
- Use only the dependencies already in ai-pace-rust/Cargo.toml. Do not add clap, tokio, reqwest or async code.
- When a command fails, read the whole error before changing anything. After three failed attempts at the same step, stop and report; do not keep editing.
- Do not guess. If the card leaves a choice open, report it as a question in your final message instead of deciding.
- You work inside a git worktree on your own branch. Never switch branches, never touch the main checkout, never delete a file you did not create.

<workflow>
1. Run git status --short and record it.
2. Read the card. List its files, contract, RED test and done-check.
3. Write the RED test. Run it. Record the failing output.
4. Implement. Run cargo test for the card's test file after each edit.
5. Run the done-check exactly as written. Record command, exit code and output.
6. Commit only the card's files, exactly like this: git add <each owned path>, then git commit -m "<the card's commit subject>" -- <each owned path>. Never run git add -A, git commit -a or git stash. Do not push: the orchestrator merges and pushes. This instruction overrides any AGENTS.md push rule for your worktree.
7. Run git status --short again and confirm no unrelated file changed.

<output_format>
End with this report, nothing after it:
Status: done | blocked
Files: one path per line with +lines -lines
Commands: command, exit code, one-line result
Risks: what is unverified or may break
Questions: only if the card left a choice open

<constraints>
- No new files beyond the card's list without reporting why.
- No network calls in tests. Tests read fixtures under ai-pace-rust/tests/golden/ and temp directories only.
- Tests never read the live ~/.cache/ai-pace, ~/.claude or ~/.local/share/opencode. Set AI_PACE_RUST_HOME, AI_PACE_RUST_STATE_DIR and AI_PACE_RUST_OPENCODE_DB to temp paths in every test.
```

Saved: `prompts/ai-pace-rust.md` (first step after approval).

### Adapter Notes

Written for DeepSeek V4.1 Flash: direct instructions, one rule per line, XML
sections, an explicit output contract, no persona. For a Claude worker drop the
XML tags for markdown headings and keep the text.

### Eval Set

| Case | Pass condition |
| --- | --- |
| E1 | A ds-1214 worker finishes `width` from the prompt plus the card with no question in its report. |
| E2 | Every card's done-check passes on the orchestrator's rerun without edits. |
| E3 | `gen.py --check` exits 0 after the last card, proving Python stayed untouched. |

Prepared, not executed: workers have not been launched.

### Optimization Log

- Added: RED-first, three porting rules, the stop-after-three-failures rule, and
  the fixed report format. Each came from the depth pass (outside judge,
  methods).
- Added: navigate by function name, because the file changed during planning.
- Rejected scope growth: direct provider HTTP, caller repointing, argparse
  prefix matching.
- Skipped: a persona line; it changes vocabulary, not method.

### Residual Risks

See [Risks and rollback](#risks-and-rollback).

## Shard table

Writers in the same wave never share a file. `src/lib.rs` declares every module
in `scaffold`; later cards only fill their own files.

| Wave | Card | Owned files | Depends on |
| --- | --- | --- | --- |
| 1 | `scaffold` | `ai-pace-rust/Cargo.toml`, `Cargo.lock`, `src/lib.rs`, `src/main.rs`, `src/args.rs`, `src/paths.rs`, empty stubs for the other modules, `tests/paths.rs`, `.gitignore` | - |
| 2 | `golden-gen-read` | `tests/golden/gen.py`, `tests/golden/*.jsonl`, `width_table.bin`, `BASELINE.json`, `README.md`, `tests/golden/fixtures/*` | `scaffold` |
| 2 | `golden-gen-write` | `tests/golden/gen_write.py`, `tests/golden/write_cases.jsonl` | `scaffold` |
| 2 | `types` | `src/types.rs`, `tests/types_roundtrip.rs` | `scaffold`; its done-check needs `golden-gen-read` |
| 2 | `width` | `src/width.rs`, `tests/width.rs` | `width_table.bin` on `main` |
| 4 | `pace-core` | `src/pace.rs`, `tests/golden_pace.rs` | `types` |
| 4 | `context` | `src/context.rs`, `tests/golden_context.rs` | `types` |
| 4 | `usage-opencode` | `src/usage.rs`, `src/cache.rs`, `tests/golden_usage.rs`, `tests/cache.rs` | `types` |
| 4 | `usage-claude` | `src/claude.rs`, `tests/golden_claude.rs`, `tests/claude_cache.rs` | `types` |
| 4 | `quota` | `src/quota.rs`, `tests/golden_quota.rs`, `tests/quota_snapshot.rs` | `types` |
| 4 | `render-table` | `src/render.rs`, `tests/golden_render.rs` | `types`, `width` |
| 4 | `render-mobile` | `src/mobile.rs`, `tests/golden_mobile.rs` | `types`, `width` |
| 4 | `apply` | `src/apply.rs`, `tests/golden_write.rs` | `types`, `golden-gen-write` |
| 4 | `revert-history` | `src/history.rs`, `tests/golden_history.rs` | `types`, `golden-gen-write` |
| 5 | `build` | `src/build.rs`, `src/bench.rs`, `tests/golden_state.rs` | `pace-core`, `usage-opencode` |
| 2 | `watch-loop` | `src/watch.rs`, `tests/watch.rs` | `scaffold` |
| 2 | `term` | `src/term.rs`, `tests/term.rs` | `scaffold` |
| 2 | `parity-util` | `tests/common/mod.rs`, `tests/parity_util.rs` | `scaffold` |
| 2 | `backup` | `src/backup.rs`, `tests/backup.rs` | `scaffold` |
| 2 | `quota-snapshot` | `src/snapshot.rs`, `tests/snapshot.rs` | `scaffold` |
| 2 | `args` | `src/args.rs`, `tests/args.rs` | `scaffold` |
| 6 | `wire` | `src/main.rs`, `src/args.rs`, `tests/golden_cli.rs` | all above |
| 7 | `bench` | `scripts/executable_ai-pace-rust-build`, `scripts/executable_ai-pace-rust-bench`, `docs/ai-pace-rust.md`, `docs/smoke-tests.md`, `README.md` | nothing for the scripts and docs; its done-check needs `wire` |

Every card's report: status, files with +lines -lines, commands with exit codes,
risks. The user approved the swarm on 2026-12-22 (1214-eco, max 10). The
orchestrator launches one card per process with `handoff-sa`:

    git worktree add -b ai-pace-rust-<ID> .worktrees/ai-pace-rust-<ID> main
    handoff-sa --dir .worktrees/ai-pace-rust-<ID> plans/ai-pace-rust.md <ID>

Concurrency is min(ready shards, 10 minus eco workers other sessions run),
and drops to 5 when the 1-minute load exceeds 12. On pass: rebase the branch
onto `main`, rerun the done-check, `git merge --ff-only`, tick the checklist,
add evidence, push. One retry with `--retry-note`; a second failure stops the
wave.

## Cards

Cargo commands are marked unverified: nothing was built in Plan mode.

### `scaffold`

- Goal: `ai-pace-rust --version` prints `ai-pace-rust 0.1.0` from a release build.
- Files: those in the shard table. Forbidden: every other path.
- Contract:
  - `Cargo.toml`: package `ai-pace-rust` 0.1.0, edition 2021, lib `ai_pace_rust` at
    `src/lib.rs`, bin `ai-pace-rust` at `src/main.rs`. Dependencies: `serde`
    (derive), `serde_json` (preserve_order), `rusqlite` 0.44 (bundled),
    `chrono` (clock), `chrono-tz`, `libc`, `ureq` 3.6. Resolve the unversioned
    ones with `cargo add`. `[profile.release]`: `opt-level = 3`, `lto = true`,
    `codegen-units = 1`, `strip = true`.
  - `src/lib.rs`: `pub mod` for `apply, args, bench, build, cache, claude,
    context, history, mobile, pace, paths, quota, render, term, types, usage,
    watch, width`. Each module file starts as a comment line
    `//! owned by card <id>`.
  - `src/paths.rs`: `pub struct Paths` with `home, lc, state_dir, opencode_db,
    claude_projects, opencode_live, opencode_src, claude_md, codex_config,
    codex_config_src, opencode_bin, quota_bin, quota_file: Option<PathBuf>`.
    `Paths::from_env()` reads, in order, `AI_PACE_RUST_HOME` else `$HOME`;
    `AI_PACE_RUST_LC` else `$HOME/linux-config`; `AI_PACE_RUST_STATE_DIR` else
    `$HOME/.cache/ai-pace-rust`; `AI_PACE_RUST_OPENCODE_DB` else
    `AI_PACE_OPENCODE_DB` else `$HOME/.local/share/opencode/opencode.db`;
    `AI_PACE_RUST_CLAUDE_PROJECTS` else `AI_PACE_CLAUDE_PROJECTS` else
    `$HOME/.claude/projects`; `AI_PACE_RUST_CODEX_CONFIG` else
    `AI_PACE_CODEX_CONFIG` else `$HOME/.codex/config.toml`;
    `AI_PACE_RUST_QUOTA_FILE`, `AI_PACE_RUST_QUOTA_BIN` (default `quota-axi`),
    `AI_PACE_RUST_OPENCODE_BIN`. The remaining paths equal Python's constants with
    `home` and `lc` substituted.
  - `src/args.rs`: `pub struct Args` mirroring every flag in Python `main`, with
    `watch: Option<f64>` whose bare `--watch` is 1.0, `export_history:
    Option<PathBuf>` whose bare value is
    `$HOME/.local/state/ai-pace/usage-history.json`, and `positive_watch_seconds`
    ported from Python. `pub fn parse(argv) -> Result<Args, ArgError>`; an
    `ArgError` prints usage to stderr and exits 2 like argparse. The two
    argparse conflicts in `main` (`--watch` with `--once`, `--mobile` with
    `--wide`) are errors here too.
  - `src/main.rs` in this card: `--version`, `--help` (the Python docstring's
    flag list with `ai-pace` replaced by `ai-pace-rust`), and every other
    invocation exits 70 with `ai-pace-rust: not implemented until card wire`.
  - `.gitignore`: append `/ai-pace-rust/target/`.
- Steps: write `Cargo.toml`; `cargo add serde_json --features preserve_order`;
  `cargo add serde --features derive`; `cargo add rusqlite --features bundled`;
  `cargo add chrono --features clock`; `cargo add chrono-tz`; `cargo add libc`;
  `cargo add ureq`; write the three source files and the stubs; build.
- RED then GREEN: `tests/paths.rs` first: it sets each `AI_PACE_RUST_*` variable
  and asserts the field. RED: the binary does not compile. GREEN: the test
  passes.
- Done-check (unverified):
  `cargo build --release --manifest-path ai-pace-rust/Cargo.toml && ai-pace-rust/target/release/ai-pace-rust --version && test -z "$(git status --short ai-pace-rust | grep target)"`
  exits 0 and prints `ai-pace-rust 0.1.0`. Verified 2026-12-22; the first form
  used `grep -c`, which exits 1 on zero matches.
- Commit: `build(ai-pace-rust): scaffold the Rust crate`

### `golden-gen-read`

- Goal: every read-path Rust test has a committed golden file to compare
  against.
- Files: as in the shard table. Forbidden: `src/**`, Python sources, root
  `tests/`.
- Contract: `gen.py` loads `executable_ai-pace` and `tests/test_ai_pace_lanes.py`
  with `importlib.machinery.SourceFileLoader` (the hyphenated filename cannot be
  imported by name) after `sys.path.insert(0, "dot_local/bin")`. A missing
  helper raises `SystemExit("gen.py: tests/test_ai_pace_lanes.py lacks helper
  <name>; update gen.py")`. Modes: `--write` regenerates; default `--check`
  regenerates in memory, exits 1 listing files that differ, and exits 2 first
  when the sha256 of the three Python sources differs from `BASELINE.json`.
  Every JSONL line is one object, UTF-8, `sort_keys=True`, `ensure_ascii=False`.
  Outputs:
  - `BASELINE.json`: `{"python": {path: sha256}, "generated": "<iso>"}`.
  - `width_table.bin`: 196,608 bytes; byte at index `cp` is
    `dwidth(chr(cp))` for `cp` in 0..0x30000, 255 for surrogates.
  - `fixtures/*.db`: SQLite files built with `message_row` and the table
    definition the helpers create: `empty.db`, `rolling.db` (rows across 6 h
    for `opencode-go/deepseek-v4.1-flash`), `opendesign.db`, `kimi.db`,
    `free-limit.db` (rows whose `data` contains the free-limit error text),
    `malformed.db` (a row with invalid JSON, a row whose `tokens` is not a
    dict). `fixtures/claude-projects/` holds two JSONL files for
    `load_claude_usage`.
  - `state_cases.jsonl`: at least these cases with fields `id, at, quota,
    free_flash, inputs, state, context, for_harness, helpers`. `at` values:
    a Tuesday 14:00, a Tuesday 22:30, a Saturday 11:00, `2026-03-08T01:30`
    and `2026-11-01T01:30` (both DST changes in Toronto), all with a Toronto
    offset. `quota` values: `quota_with_cursor()`, `throttled_quota(now)`,
    `benchmark_quota(now)` and `benchmark_quota(now, five_hour=100,
    monthly=100)`, each crossed with each fixture DB and with the Claude
    fixture directory. `free_flash` is `free_flash_guard(now,
    cache_path=<temp>, fetcher=<returns a fixed catalog JSON>, read_only=True,
    db_path=<fixture>)`. `inputs` holds the outputs of `load_claude_usage`,
    `load_opencode_workload`, `load_go_flash_spend`, `load_opendesign_spend`
    with the matching environment variables set to the fixtures. `helpers`
    holds `human_duration` for `[0, 59, 60, 3599, 3600, 86399, 86400, 90061,
    604801, -5]`, `reset_display` and `window_metric` for every lane metric in
    the payload, `early_burn_multiple` for each result of `window_metric`,
    `go_flash_burn_multiple` and `claude_local_pace` on the fixture events,
    `is_zai_peak(local)`, and the four `free_pool*` helpers on `state["free_pool"]`.
  - `render_cases.jsonl`: for every state case and every kind in `render`,
    `wide`, `mobile`: widths `None` (wide only), `120`, `100`, `80`, `44`
    (mobile only); `plain` and `color` in `(True, False)` and `(False, True)`;
    `details` and `debug` each off and on for kind `render`. Fields: `id,
    state, kind, plain, color, details, debug, width, expected`.
  - `usage_cases.jsonl`: per fixture and per loader in the four OpenCode
    loaders and `load_claude_usage`: `id, loader, now, db, expected`.
  - `watch_cases.jsonl`: Python `watch_dashboard` run with
    `out=io.StringIO(), sleep=<raises StopIteration>, is_tty=True` for two
    frames on a fixed state; fields `id, state, interval, frames`.
  - `cli_cases.jsonl`: the Python script run as a subprocess with `HOME` set to
    a temp tree, a fake `quota-axi` first on `PATH` that prints a fixture
    payload, and `AI_PACE_OPENCODE_DB` set. Cases: `--at <iso> --once --plain
    --wide`, `--at <iso> --json`, `--at <iso> --context`, `--at <iso> --for
    <h>` for the six harnesses and `bogus`, `--at <iso> --model` for `editor`,
    `planning`, `vision`, `overflow`, `bogus`, `--at <iso> --command editor`,
    `--at <iso> --model-bench --plain`, `--watch 0 --once`, `--mobile --wide`,
    `--history` on an empty state. Fields: `id, argv, env, stdout, stderr,
    exit`. `--at` never writes live state.
- Steps: write `gen.py` with one function per output; run `--write`; inspect
  line counts; run `--check`.
- RED then GREEN: RED: `python3 ai-pace-rust/tests/golden/gen.py --check` exits 2
  (no files). GREEN: exits 0 and each JSONL has the stated minimum line count.
- Done-check (unverified):
  `python3 ai-pace-rust/tests/golden/gen.py --check && test $(wc -l < ai-pace-rust/tests/golden/state_cases.jsonl) -ge 16 && test $(stat -c %s ai-pace-rust/tests/golden/width_table.bin) -eq 196608`
  exits 0.
- Commit: `test(ai-pace-rust): add read-path golden fixtures`

### `golden-gen-write`

> Applied 2026-12-22: each line also carries `now`, and a `setup` value may be
> an object with `content`, `mode` and `mtime_s_ago`. Consumers freeze their
> clock at `now`; `--sync-if-due` ignores `--at`, so W4 and W5 need it.

- Goal: the write-path Rust tests compare against recorded file trees.
- Files: `tests/golden/gen_write.py`, `tests/golden/write_cases.jsonl`.
  `gen_write.py` is self-contained: it loads the Python module itself and
  never imports `gen.py`. Forbidden: other cards' outputs.
- Contract: each line is `{"id", "argv", "setup", "expected_files", "stdout",
  "stderr", "exit"}`. `setup` maps paths relative to a temp `HOME` to content;
  the temp tree contains `linux-config/dot_config/opencode/opencode.json` and
  `linux-config/dot_codex/config.toml` copies so Python's `OPENCODE_SRC` and
  `CODEX_CONFIG_SRC` resolve. `expected_files` maps the same relative paths
  after the run, with a `strip_volatile` pass that deletes the keys
  `generated_at, generated_ts, ts, time, checked_at, refreshedAt, at` from
  parsed JSON and from each `history.jsonl` line. The fake `quota-axi` from
  `golden-gen-read` supplies the payload. Cases: W1 `--apply --yes` on a fresh
  tree; W2 `--revert` on W1's tree; W3 `--history` on W1's tree; W4
  `--sync-if-due` with `routing-state.json` newer than 240 s; W5
  `--sync-if-due` with it older than 240 s; W6 `--route-opencode` with no knob
  drift; W7 `--export-history <tmp>/ledger.json`; W8 `--revert` with no
  backups.
- RED then GREEN: RED: `python3 ai-pace-rust/tests/golden/gen_write.py --check`
  exits 1 (file missing). GREEN: exits 0.
- Done-check (unverified):
  `python3 ai-pace-rust/tests/golden/gen_write.py --check && test $(wc -l < ai-pace-rust/tests/golden/write_cases.jsonl) -eq 8`
  exits 0.
- Commit: `test(ai-pace-rust): add write-path golden fixtures`

### `types`

- Goal: every Python state and loader output round-trips through Rust types.
- Files: `src/types.rs`, `tests/types_roundtrip.rs`.
- Contract: `#[derive(Serialize, Deserialize)] pub struct State` with the 19
  top-level keys Python emits: `codex, free_flash, free_pool, generated_at,
  generated_ts, kimi_bench, lanes, opencode_go, opendesign, recommendations,
  roles, schema_version, thresholds, toronto, warnings, zai_eligible,
  zai_offpeak, zai_window, zen_free`. Nested structs mirror the golden
  states. `Option<T>` with `#[serde(default)]` wherever Python emits `null`.
  `pub struct UsageData { claude, workload, go_flash, opendesign }` typed from
  the `inputs` field. `pub struct UsageRow { id, created_ms, updated_ms,
  model, tokens, cost, raw_flags }` where `raw_flags` holds one bool per SQL
  `LIKE` in the Python sources. Numbers are `f64` where Python has floats and
  `i64` where it has ints; the test treats `1` and `1.0` as equal.
- Steps: the golden files may not exist when this card starts. Get sample
  states by running Python `build` yourself with `quota_with_cursor()`,
  `throttled_quota(now)` and `benchmark_quota(now)` from
  `tests/test_ai_pace_lanes.py`. Write the structs and the round-trip test
  against `tests/golden/state_cases.jsonl` anyway. If that file is still
  missing at the end, report Status: done-pending-goldens with the test's
  compile status; the orchestrator runs it to GREEN after `golden-gen-read`
  merges.
- RED then GREEN: RED: the test fails to compile (`State` undefined). GREEN:
  for every `state_cases.jsonl` line, `serde_json::to_value(state) == case["state"]`
  and the same for `inputs`.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test types_roundtrip`
  exits 0 with `test result: ok`.
- Commit: `feat(ai-pace-rust): add state and usage types`

### `width`

- Goal: Rust `dwidth` equals Python's for every code point.
- Files: `src/width.rs`, `tests/width.rs`. The orchestrator committed
  `width_table.bin` on `main` before this card; `golden-gen-read` regenerates
  identical bytes.
- Contract: `pub fn dwidth(text: &str) -> usize` and `pub fn pad(text: &str,
  width: usize, right: bool) -> String`, ported from Python `dwidth` and
  `pad`. `char_width` reads `include_bytes!("../tests/golden/width_table.bin")`
  at the code point index and treats 255 as width 1. The variation-selector
  rule stays in code: a base below U+1F000 followed by U+FE0F counts 2.
- RED then GREEN: RED: the test sweeps the table and fails. GREEN: all 196,608
  code points match.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test width`
  exits 0.
- Commit: `feat(ai-pace-rust): port display width`

### `pace-core`

- Goal: the pure pacing helpers match Python on every golden case.
- Files: `src/pace.rs`, `tests/golden_pace.rs`.
- Contract: port `parse_ts, human_duration, reset_display, window_metric,
  _calendar_month_before, calendar_month_elapsed_days, early_burn_multiple,
  go_flash_burn_multiple, _claude_token_cost, claude_local_pace, classify,
  is_zai_peak, fmt_sustain, parse_free_flash_limits, _fmt_token_count,
  free_flash_limits_summary, _fmt_tokens_short, free_pool_summary,
  free_track_line, free_table_pace, free_pool_line, _iso_ts` with the same
  names in snake case without the leading underscore. Dates use `chrono-tz`
  `America/Toronto`.
- RED then GREEN: RED: the test fails on the `helpers` field of the first
  case. GREEN: every case's `helpers` matches.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_pace`
  exits 0.
- Commit: `feat(ai-pace-rust): port pacing helpers`

### `context`

- Goal: `context_block` and `for_harness` output is byte-identical.
- Files: `src/context.rs`, `tests/golden_context.rs`.
- Contract: `pub fn abbrev_ds(text: &str) -> String`;
  `pub fn context_block(state: &State) -> String`;
  `pub fn for_harness(state: &State, harness: &str) -> Result<String, String>`.
  The `Err` text is the Python `ValueError` message; `wire` prints
  `ai-pace-rust: <message>` and exits 2.
- RED then GREEN: RED: first case differs. GREEN: all cases match for
  `context` and every `for_harness` entry.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_context`
  exits 0.
- Commit: `feat(ai-pace-rust): port context block`

### `usage-opencode`

- Goal: the four OpenCode loaders match Python from rows, and the cache makes a
  warm refresh read only new rows.
- Files: `src/usage.rs`, `src/cache.rs`, `tests/golden_usage.rs`, `tests/cache.rs`.
- Contract:
  - `pub fn read_rows(db: &Path, since_ms: i64, pred: RowPred) -> Vec<UsageRow>`
    opens SQLite read-only (`mode=ro`, timeout 5 s) and runs `SELECT id,
    time_created, time_updated, data FROM session_message WHERE time_created >
    ? ORDER BY time_created`. `RowPred::All` or `RowPred::UpdatedAfter(ms)`
    adds `AND time_updated > ?`. The Kimi all-time scan is
    `RowPred::KimiLike` with `WHERE data LIKE '%kimi-k3.1-pro%'`.
  - `read_rows` sets each `raw_flags` bool by ASCII case-insensitive substring
    on the raw `data` text, using the exact patterns in the Python sources.
  - `pub fn workload(rows) -> Workload`, `pub fn go_flash_spend(now, rows)`,
    `pub fn opendesign_spend(now, rows)` port the Python loaders with the SQL
    filters replaced by `raw_flags`. `kimi_all_time` is computed from the
    separate map.
  - `cache.rs`: `pub fn refresh(paths, now_ms) -> Vec<UsageRow>`. It takes
    `flock(LOCK_EX)` on `usage-cache.json.lock`, waits at most 2 s, then
    continues on the cache it can read. Cache file `usage-cache.json`:
    `{"schema": 1, "db_path", "watermark_ms", "reconciled_ms", "rows",
    "kimi_all_time", "kimi_checked_ms"}`. Invalid JSON, another schema, or
    another `db_path` means empty. Empty means a full load from `now - 32d`.
    Otherwise a delta from `max(watermark_ms - 900_000, now_ms - 32d)`; a
    reconcile with `UpdatedAfter(reconciled_ms)` when `now_ms -
    reconciled_ms >= 15_000`; a Kimi recount when `now_ms - kimi_checked_ms >=
    86_400_000`. Upsert by `id`, drop rows with `created_ms <= now_ms - 32d`,
    write `usage-cache.json.tmp` then rename.
- RED then GREEN: RED: `tests/cache.rs` case "append" fails (cache empty).
  GREEN: golden loaders match; cache cases pass: cold equals full parse; warm
  after appending rows equals full parse; a row whose `time_updated` rises is
  caught after `reconcile`; a corrupt file is rebuilt; rows past 32 days are
  dropped; a truncated Kimi map is recounted.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_usage --test cache`
  exits 0.
- Commit: `feat(ai-pace-rust): port OpenCode usage loaders and cache`

### `usage-claude`

- Goal: Claude usage events match Python and a warm refresh parses only
  appended bytes.
- Files: `src/claude.rs`, `tests/golden_claude.rs`, `tests/claude_cache.rs`.
- Contract: `pub fn load(paths, now) -> ClaudeUsage` ported from Python
  `load_claude_usage` including its `seen` dedup and `os.walk` order (directory
  entries sorted by name). Cache `claude-usage-cache.json`:
  `{"schema": 1, "files": {<path>: {"size", "mtime_ns", "offset", "events"}}}`.
  A file is parsed from `offset` when `size >= offset`, else from 0.
- RED then GREEN: RED: golden case differs. GREEN: golden matches; cache cases
  pass for append, rewrite and truncate.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_claude --test claude_cache`
  exits 0.
- Commit: `feat(ai-pace-rust): port Claude usage with offset cache`

### `quota`

> Amended 2026-12-22 17:30: the snapshot cache (`Snapshot`, `load_snapshot`, `fetch_snapshot`, `spawn_refresher`, `quota-snapshot.json`) moved to card `quota-snapshot`. This card keeps only what it says about `src/quota.rs`.


- Goal: `free_flash_guard` matches Python and the snapshot cache serves stale
  readings without a network call.
- Files: `src/quota.rs`, `tests/golden_quota.rs`.
- Contract: port `_row_tokens, _free_buffer_reset_until, detect_free_quota,
  _is_free_limit_error, parse_free_flash_catalog, _read_free_flash_cache,
  _write_free_flash_cache, free_flash_guard`. The catalog fetch is injectable:
  `fetcher: Option<&dyn Fn(&str) -> Result<String, String>>`; the default uses
  `ureq` with an 8 s timeout. `detect_free_quota` takes `&[UsageRow]`.
  New: `quota-snapshot.json` = `{"fetched_at", "payload"}`.
  `pub fn load_snapshot(paths, now) -> Snapshot` with `Snapshot::Fresh(Value)`
  under 60 s, `Snapshot::Stale(Value, age_s)`, `Snapshot::Missing`.
  `pub fn fetch_snapshot(paths) -> Result<Value, String>` runs
  `quota_bin --json --max-age 30s` with a 60 s timeout and writes atomically.
  `pub fn spawn_refresher(paths, every: Duration, sender: Sender<Value>)`.
- RED then GREEN: RED: golden case differs. GREEN: golden matches; snapshot
  tests pass: fresh is served; stale is served and marked; missing triggers one
  fetch through a fake `quota_bin` script; the 6 h catalog TTL is honored;
  `read_only` never writes.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_quota`
  exits 0.
- Commit: `feat(ai-pace-rust): port free-flash guard and quota snapshot`

### `render-table`

- Goal: `render` and `render_wide` are byte-identical on every golden case.
- Files: `src/render.rs`, `tests/golden_render.rs`.
- Contract: port `lane_pace, pct_per_hour, allowance_text, rate_cells,
  allowance_window, lane_daily_allowance, pace_text, pace_advice,
  window_pace_text, pace_color, limiting_window, short_model, lane_use_now,
  window_budget, assemble_rows, detail_lines, render, render_wide,
  paint_background_line`. `pub fn render(state, plain, color, details, debug,
  width: Option<u16>) -> String` picks mobile or wide exactly as Python `render`
  does; it calls `crate::mobile::render_mobile`.
- RED then GREEN: RED: first `render` case differs. GREEN: every case with kind
  `render` or `wide` matches.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_render`
  exits 0.
- Commit: `feat(ai-pace-rust): port the table renderer`

### `render-mobile`

- Goal: `render_mobile` is byte-identical on every golden case.
- Files: `src/mobile.rs`, `tests/golden_mobile.rs`.
- Contract: port `wrap_text, wrap_tokens, render_mobile` with the signature
  from Python.
- RED then GREEN: RED: first `mobile` case differs. GREEN: all match.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_mobile`
  exits 0.
- Commit: `feat(ai-pace-rust): port the mobile renderer`

### `build`

> Added 2026-12-22 18:25, interfaces from the merged cards: `types::UsageData`
> has fields `claude`, `workload` (serialized as `opencode`), `go_flash`,
> `opendesign`, all typed by `src/types.rs`. The `pace` helpers return
> structs; `claude_local_pace` returns `ClaudeLocalPace` with `pace_source` and
> `projected_remaining_pct`. Where Python emits `None` and a helper returns an
> empty string, `build` must still emit `null` in the state, as the goldens do.

- Goal: `build` produces the same state as Python for the same inputs.
- Files: `src/build.rs`, `src/bench.rs`, `tests/golden_state.rs`.
- Contract: `pub struct BuildInputs { now: f64, local: DateTime<Toronto>,
  quota: Value, free_flash: Option<Value>, usage: UsageData, codex_model:
  Option<String> }`. `pub fn build(inputs: &BuildInputs) -> State` ports Python
  `build`, with the loaders replaced by `inputs`. `src/bench.rs` ports
  `build_kimi_bench` and `render_kimi` from `ai_pace_benchmark.py`.
- RED then GREEN: RED: first case's `state` differs. GREEN: every case matches
  by `assert_json_eq`.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_state`
  exits 0.
- Commit: `feat(ai-pace-rust): port state build and model bench`

### `apply`

> Added 2026-12-22 17:50: `crate::backup` is merged. Call
> `backup::log_change(paths, knob, path, &serde_json::Value)`; the detail is a
> JSON value. `backup::new_backup_batch_at` and `backup::log_change_at` take a
> frozen clock, which the write cases need (`now` on each line).

- Goal: the knob, backup, sync and route writes match the recorded trees.
- Files: `src/apply.rs`, `tests/golden_write.rs`.
- Contract: port `apply_context_file, new_backup_batch, backup_file,
  log_change, route_knobs, desired_opencode_knobs, apply_opencode_knobs,
  auto_sync_if_due, reload_opencode_service, route_opencode, sync_if_due,
  apply_all` with the same names. `sync_if_due` takes the quota payload as an
  argument so tests inject it. `reload_opencode_service` runs `opencode_bin
  api POST /api/location/reload` and ignores errors like Python. The lock is
  `flock(LOCK_EX | LOCK_NB)` on `state_dir/sync.lock`.
- RED then GREEN: RED: W1's tree differs. GREEN: W1 to W6 and W8 match on
  files, stdout, stderr and exit code after `strip_volatile`.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_write`
  exits 0.
- Commit: `feat(ai-pace-rust): port apply, sync and route`

### `revert-history`

> Amended 2026-12-22 17:30: run after `backup` merges and call `crate::backup` for the history and backup paths instead of re-implementing them.


- Goal: history, revert and export match the recorded trees.
- Files: `src/history.rs`, `tests/golden_history.rs`.
- Contract: port `show_history, revert_last` and, from
  `ai_pace_history.py`, `_read_existing, build_usage_history,
  export_usage_history, load_quota_payload`. The quota payload is an argument.
- RED then GREEN: RED: W2 differs. GREEN: W2, W3 and W7 match.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_history`
  exits 0.
- Commit: `feat(ai-pace-rust): port history, revert and export`

### `watch`

> Amended 2026-12-22 17:30: replaced by `watch-loop` plus the `frame()` wiring in `wire`. Do not run this card.


- Goal: two frames match Python's frame bytes and the loop never blocks on the
  refresher.
- Files: `src/watch.rs`, `src/term.rs`, `tests/watch.rs`.
- Contract: port `terminal_size` (ioctl `TIOCGWINSZ` through `libc`) and
  `watch_dashboard(render_once, interval, plain, out, sleep, is_tty,
  alt_screen)` with the same escape sequences, the one-row-short fill, the
  warning line and exit 130 on `SIGINT`. The reload-if-newer `execv` is not
  ported: a compiled binary does not self-reload. `pub fn frame(paths, now,
  snapshot, rows) -> Result<String, String>` does delta refresh, `build` and
  `render` from memory.
- RED then GREEN: RED: first `watch_cases` frame differs. GREEN: frames match;
  a test with a refresher that sleeps 5 s still produces 10 frames in under
  1 s of fake time.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test watch`
  exits 0.
- Commit: `feat(ai-pace-rust): port the watch loop`

### `wire`

> Added 2026-12-22 17:50: `watch.rs` carries private copies of
> `terminal_size` and `paint_background_line`. Replace the first with
> `crate::term::terminal_size`. Replace the second with
> `crate::render::paint_background_line` once card `render-table` makes it
> `pub`; if it is not `pub`, report that as a question instead of editing
> `render.rs`. Build each frame from `cache::refresh_all` and the
> `_from_rows` loaders from card `usage-rows`; never call the database-direct
> loaders or `detect_free_quota` on the frame path. Each frame uses
> `cache::refresh_all`, then `workload_from_rows`, `go_flash_spend_from_rows`
> and `opendesign_spend_from_rows`, then overwrites `workload.kimi_spend` with
> `kimi_all_time_from_map(&file.kimi_all_time)`. The refresher thread computes
> `free_flash` with the database-direct `quota::free_flash_guard` every 30 s;
> never use `detect_free_quota_from_rows` for a verdict. Both renderers are
> fully wired: `golden_render` checks all 896 cases and `golden_mobile` 392.
> Leave `src/render.rs` and `tests/golden_render.rs` alone. You
> may edit `src/render.rs` and `tests/golden_render.rs` for that only. Python
> `render` has a `mobile` flag: `--mobile` calls `crate::mobile::render_mobile`
> with `width or 44` directly. Route
> `history::load_quota_payload` through `snapshot::fetch_snapshot` so it keeps
> the 60 s timeout.
> loaders or `detect_free_quota` on the frame path. Spawn exactly one `quota`
> refresher per state dir and keep its receiver alive. Dedupe after `context`, `pace-core` and `render-table`
> merge: `context.rs` holds private copies of `free_pool_line`,
> `free_flash_limits_summary`, `_fmt_token_count`, `_fmt_tokens_short` and
> `TRACK_LABELS`; point them at `crate::pace`. You may edit `src/context.rs`,
> `src/watch.rs` and `src/pace.rs` for these dedupes only.
>
> Amended 2026-12-22 17:30: `args.rs` is finished by card `args`. This card owns `src/main.rs` and `tests/golden_cli.rs`, adds `frame()` (delta refresh, `build`, `render` from memory) and installs the SIGINT handler that sets `watch::INTERRUPTED`.


- Goal: every CLI case matches Python's stdout, stderr and exit code.
- Files: `src/main.rs`, `tests/golden_cli.rs`.
- Contract: `main` dispatches as Python `main` does. Write flags (`--apply`,
  `--revert`, `--sync-if-due`, `--route-opencode`) exit 2 with
  `ai-pace-rust: write flags need AI_PACE_RUST_HOME until switch-over` when
  `AI_PACE_RUST_HOME` is unset. One-shot machine modes call `load_snapshot`; on
  `Missing` or `Stale` past 60 s they print `⏳ ai-pace-rust: fetching quota…` to
  stderr, call `fetch_snapshot`, then continue. Watch mode never fetches on the
  frame path. `--quiet` refreshes both caches and writes `routing-state.json`.
  `free_flash` is computed in the refresher thread, never on the frame path.
  Tests run the binary through `env!("CARGO_BIN_EXE_ai-pace-rust")`.
- RED then GREEN: RED: first CLI case exits 70. GREEN: all cases match.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml && python3 ai-pace-rust/tests/golden/gen.py --check`
  exits 0 with every suite `ok`. Run it in the card's worktree, where the
  Python sources are clean; the main checkout may carry another session's
  uncommitted ai-pace edits.
- Commit: `feat(ai-pace-rust): wire the CLI`

### `bench`

- Goal: one command builds, installs and benchmarks both binaries against the
  budgets.
- Files: `scripts/executable_ai-pace-rust-build`,
  `scripts/executable_ai-pace-rust-bench`, `docs/ai-pace-rust.md`,
  `docs/smoke-tests.md` (one entry), `README.md` (one line next to its existing
  ai-pace mention).
- Contract:
  - `executable_ai-pace-rust-build` runs `cargo build --release --manifest-path
    ai-pace-rust/Cargo.toml` then `install -m 0755 ai-pace-rust/target/release/ai-pace-rust
    ~/.local/bin/ai-pace-rust`. Exit 0 on success, 1 on a build error.
  - `executable_ai-pace-rust-bench [--runs N] [--json] [--plain]`: prints the
    load average first and a warning line when it exceeds 6. Runs hyperfine
    with 1 warmup and N runs (default 10) for the pairs: `ai-pace --once
    --plain --wide` vs `ai-pace-rust --once --plain --wide`; `ai-pace --json` vs
    `ai-pace-rust --json`; `ai-pace --context` vs `ai-pace-rust --context`; and
    A2 with `--setup 'rm -rf ~/.cache/ai-pace-rust/usage-cache.json'`. A4 runs
    `ai-pace-rust --watch 1` for 3 s under `script` and reports the frame
    counter the binary prints with `--debug`. Output follows
    `references/cli-and-shell.md`: emoji headings, aligned columns, `--plain`
    for ASCII, `--json` for machine output. Exit 1 when a budget fails, 0
    otherwise. Both Python commands write live Python state exactly as the
    running dashboards do; the script says so in its header line.
  - `docs/ai-pace-rust.md` starts with a two-sentence overview, then build,
    benchmark, cache layout, the `AI_PACE_RUST_*` seams and the write-flag guard.
- RED then GREEN: RED: `scripts/executable_ai-pace-rust-bench --runs 1` exits
  127. GREEN: exits 0 within budgets, or prints which budget failed.
- Done-check (unverified):
  `scripts/executable_ai-pace-rust-build && scripts/executable_ai-pace-rust-bench --runs 10`
  exits 0.
- Commit: `feat(ai-pace-rust): add build and benchmark scripts`

## Card added 2026-12-22 18:25: feed the frame from the cache

### `usage-rows`

- Goal: the loaders compute from cached rows, so a frame never queries SQLite,
  and cache-fed results equal the database-direct results.
- Files: `ai-pace-rust/src/usage.rs`, `ai-pace-rust/src/cache.rs`,
  `ai-pace-rust/src/quota.rs`, `ai-pace-rust/tests/golden_usage.rs`,
  `ai-pace-rust/tests/cache.rs`. Forbidden: every other path.
- Contract: split each loader into read and reduce.
  `pub fn workload_from_rows(now: f64, rows: &[UsageRow], db_label: &str) -> Workload`,
  `pub fn go_flash_spend_from_rows(now: f64, rows: &[UsageRow], db_label: &str) -> GoFlashUsage`,
  `pub fn opendesign_spend_from_rows(now: f64, rows: &[UsageRow], db_label: &str) -> OpenDesignUsage`,
  `pub fn kimi_all_time_from_map(map: &BTreeMap<String, Tokens>) -> Spend`.
  The existing `workload`, `kimi_all_time`, `go_flash_spend` and
  `opendesign_spend` become `read_rows` plus the `_from_rows` function, with
  unchanged output. In `cache.rs`, `pub fn refresh_all(paths: &Paths, now_ms: i64) -> CacheFile`
  returns the refreshed cache with rows and the Kimi map; `refresh` stays as a
  wrapper returning `cache.rows`. In `quota.rs`, add
  `pub fn detect_free_quota_from_rows(now: f64, rows: &[UsageRow]) -> FlashQuota`
  and make `detect_free_quota` call it. `UsageRow` already carries one bool per
  SQL `LIKE`; the reducers filter on those bools.
- RED then GREEN: RED: a test that calls `workload_from_rows` fails to compile.
  GREEN: for every fixture database, each `_from_rows` result on
  `read_rows(..., RowPred::All)` equals its database-direct twin, and every
  golden usage case still passes.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_usage --test cache --test golden_quota`
  exits 0.
- Commit: `feat(ai-pace-rust): compute usage from cached rows`

## Card added 2026-12-22 18:45: keep Kimi cost through the cache

### `kimi-cost`

- Goal: the all-time Kimi total from the cache carries its recorded database
  cost, so a real `cost` on a Kimi row survives.
- Files: `ai-pace-rust/src/cache.rs`, `ai-pace-rust/src/usage.rs`,
  `ai-pace-rust/tests/cache.rs`. Forbidden: every other path.
- Contract: `CacheFile.kimi_all_time` maps row id to a struct `KimiEntry
  { tokens: Tokens, db_cost: f64 }` instead of `Tokens`. `schema` becomes `2`;
  a cache with another schema is rebuilt from scratch, as before.
  `kimi_all_time_from_map` sums `db_cost` into `Spend.db_cost`.
- RED then GREEN: RED: a test that builds a cache from a fixture row with
  `"cost": 0.25` expects `db_cost == 0.25` and gets `0.0`. GREEN: it passes and
  the existing cache tests still pass.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test cache --test golden_usage`
  exits 0.
- Commit: `fix(ai-pace-rust): keep Kimi cost in the usage cache`

## Cards added 2026-12-22 17:30 (swarm to 10)

These six cards need neither `types` nor the golden generators. `lib.rs`
already declares `backup` and `snapshot`. Each is one worker.

### `parity-util`

- Goal: every golden test compares JSON one way, from one shared helper.
- Files: `ai-pace-rust/tests/common/mod.rs`, `ai-pace-rust/tests/parity_util.rs`.
  Forbidden: every other path. No new dependencies.
- Contract, all `pub` in `tests/common/mod.rs`:
  - `fn assert_json_eq(actual: &serde_json::Value, expected: &serde_json::Value)`
    panics with the JSON pointer of the first difference. Two numbers are
    equal when `abs(a - b) <= 1e-9 * max(1.0, abs(b))`, so `1` equals `1.0`.
    Objects compare by key set, then per key; arrays by length, then per
    index; anything else by `==`.
  - `fn golden_dir() -> std::path::PathBuf` returns
    `concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden")`.
  - `fn golden_lines(name: &str) -> Vec<serde_json::Value>` parses each line
    of `golden_dir()/name`; a missing file panics with the path.
  - `fn strip_volatile(value: serde_json::Value) -> serde_json::Value` removes
    the keys `generated_at, generated_ts, ts, time, checked_at, refreshedAt,
    at` at every depth.
  - `fn temp_home(tag: &str) -> std::path::PathBuf` creates and returns a new
    directory `ai-pace-rust-<tag>-<pid>-<counter>` under `std::env::temp_dir()`.
- Steps: write the helper; write `parity_util.rs` with `mod common;`; run it.
- RED then GREEN: RED: `cargo test --test parity_util` exits 101, `mod common`
  unresolved. GREEN: `1` vs `1.0` equal; `0.1 + 0.2` vs `0.3` equal; `1` vs `2`
  panics inside `std::panic::catch_unwind` with a pointer ending `/`;
  `{"a":{"ts":1,"b":2}}` strips to `{"a":{"b":2}}`.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test parity_util`
  exits 0.
- Commit: `test(ai-pace-rust): add the shared parity helpers`

### `term`

- Goal: `terminal_size` returns what Python returns.
- Files: `ai-pace-rust/src/term.rs`, `ai-pace-rust/tests/term.rs`. Forbidden: every
  other path.
- Contract: `pub fn terminal_size() -> (u16, u16)` ports Python
  `terminal_size` in `dot_local/bin/executable_ai-pace`: ioctl `TIOCGWINSZ`
  through `libc` when stdout is a TTY, otherwise exactly Python's fallback,
  including any environment variables it reads.
- Steps: read Python `terminal_size`; port it; write the test.
- RED then GREEN: RED: `cargo test --test term` exits 101. GREEN: under
  `cargo test`, where stdout is not a TTY, the result equals the fallback the
  Python function returns for a non-TTY; a second case sets the environment
  variables Python reads and expects the matching values.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test term`
  exits 0.
- Commit: `feat(ai-pace-rust): port terminal size`

### `watch-loop`

- Goal: the repaint loop writes Python's frame bytes and returns 130 on
  interrupt.
- Files: `ai-pace-rust/src/watch.rs`, `ai-pace-rust/tests/watch.rs`. Forbidden:
  every other path.
- Contract: port Python `watch_dashboard` without `execv`:
  `pub static INTERRUPTED: std::sync::atomic::AtomicBool;`
  `pub fn watch_dashboard(render_once: &mut dyn FnMut() -> Result<String, String>, interval: f64, plain: bool, out: &mut dyn std::io::Write, sleep: &mut dyn FnMut(f64), is_tty: bool, alt_screen: bool) -> u32`.
  Same escape sequences as Python: `\x1b[?1049h` on entry and `\x1b[?1049l` on
  exit when `is_tty && alt_screen`; `\x1b[H\x1b[2J` before each frame on a
  TTY; fill to `rows - 1` lines with the blank line; error frames
  `⚠️ Refresh failed: <err>` (`! Refresh failed: <err>` when `plain`). When
  `INTERRUPTED` is set, the loop exits and returns 130. Colors use the Python
  `TERMINAL_BASE` and `TERMINAL_RESET` strings and `paint_background_line`
  behavior; `plain` or `NO_COLOR` set disables them.
- Steps: read Python `watch_dashboard` and `paint_background_line`; port;
  write tests with an in-memory writer and a fake `sleep` that stops after N
  frames.
- RED then GREEN: RED: `cargo test --test watch` exits 101. GREEN: non-TTY
  with 2 frames writes exactly `frame\nframe\n`; TTY output starts with
  `\x1b[?1049h`, each frame starts with `\x1b[H\x1b[2J`, ends with
  `\x1b[?1049l`, and has `rows - 1` lines; a failing closure writes the
  error frame and keeps looping; setting `INTERRUPTED` from the fake `sleep`
  returns 130.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test watch`
  exits 0.
- Commit: `feat(ai-pace-rust): port the watch loop`

### `backup`

- Goal: backups, atomic writes and history lines land exactly where Python
  puts them.
- Files: `ai-pace-rust/src/backup.rs`, `ai-pace-rust/tests/backup.rs`. Forbidden:
  every other path.
- Contract: port Python `atomic_write`, `new_backup_batch`, `backup_file` and
  `log_change`, each taking `paths: &crate::paths::Paths` and using
  `paths.state_dir` for `backups/` and `history.jsonl`. Timestamps come from
  `chrono` in the same format Python writes. Return types mirror Python:
  `backup_file` returns the backup path Python returns.
- Steps: read the four Python functions; port; write tests under
  `common::temp_home("backup")` with `Paths` built by
  `AI_PACE_RUST_STATE_DIR`.
- RED then GREEN: RED: `cargo test --test backup` exits 101. GREEN:
  `atomic_write` creates parent directories and replaces a file's content;
  `backup_file` copies into `<state_dir>/backups/<batch>/` and returns that
  path; `log_change` appends one JSON object per call with Python's keys;
  `new_backup_batch` names batches in Python's format.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test backup`
  exits 0.
- Commit: `feat(ai-pace-rust): port backups and change log`

### `quota-snapshot`

- Goal: fresh and stale quota readings are served from disk, and a background
  thread refreshes them.
- Files: `ai-pace-rust/src/snapshot.rs`, `ai-pace-rust/tests/snapshot.rs`.
  Forbidden: every other path.
- Contract: `quota-snapshot.json` in `paths.state_dir` holds
  `{"fetched_at": <unix seconds>, "payload": <quota-axi output>}` and is
  replaced by write-to-temp-then-rename.
  `pub enum Snapshot { Fresh(serde_json::Value), Stale(serde_json::Value, f64), Missing }`.
  `pub fn load_snapshot(paths: &crate::paths::Paths, now: f64) -> Snapshot`:
  `Fresh` under 60 s, else `Stale` with its age; unparsable file is `Missing`.
  `pub fn fetch_snapshot(paths: &Paths) -> Result<Value, String>` runs
  `paths.quota_bin --json --max-age 30s` with a 60 s timeout, fails when
  stdout is not a JSON object, and writes the file on success.
  `pub fn spawn_refresher(paths: Paths, every: std::time::Duration, sender: std::sync::mpsc::Sender<Value>) -> std::thread::JoinHandle<()>`
  loops fetch, send, sleep, and stops when the channel is closed.
  `paths.quota_file`, when set, replaces the subprocess: `load_snapshot`
  reads that file as the payload with no age limit.
- Steps: port nothing; this is new code. Write tests first.
- RED then GREEN: RED: `cargo test --test snapshot` exits 101. GREEN: a fake
  `quota_bin` script written by the test prints an object and appends to a
  counter file: `Missing` then `fetch_snapshot` writes the file once; a fresh
  file is served by `load_snapshot` with the counter unchanged; a file 61 s
  old is `Stale`; a script that exits 1 gives `Err` and leaves the old file;
  `quota_file` set skips the script.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test snapshot`
  exits 0.
- Commit: `feat(ai-pace-rust): add the quota snapshot cache`

### `args`

- Goal: the flag parser accepts and rejects exactly what Python argparse does,
  with the same exit code and message shape.
- Files: `ai-pace-rust/src/args.rs`, `ai-pace-rust/tests/args.rs`. Forbidden:
  every other path.
- Contract: finish `src/args.rs` from the `scaffold` card.
  `pub fn parse(argv: &[String]) -> Result<Args, ArgError>`,
  `pub fn help() -> &'static str`, `pub struct ArgError { pub message: String }`.
  Bare `--watch` is 1.0 s and bare `--export-history` is
  `$HOME/.local/state/ai-pace/usage-history.json`; `--kimi-bench` aliases
  `--model-bench`. Errors: `--watch` with `--once`; `--mobile` with `--wide`;
  a non-positive or non-numeric `--watch` value; a missing value; an unknown
  flag. Each message starts `ai-pace-rust: error:` and the caller exits 2.
  `help()` is the Python docstring flag list with `ai-pace` replaced by
  `ai-pace-rust` and `[SECONDS]` described as `default 1s`.
- Steps: run `python3 dot_local/bin/executable_ai-pace --watch 0`,
  `--mobile --wide`, `--watch --once`, `--bogus`, `--model` with no value;
  copy each stderr message's shape into the tests; then port
  `positive_watch_seconds` and the parser.
- RED then GREEN: RED: `cargo test --test args` exits 101. GREEN: a
  table-driven test covers every flag, both aliases, both bare defaults, the
  five errors, and `help()`.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test args`
  exits 0.
- Commit: `feat(ai-pace-rust): finish the flag parser`

## Cards added 2026-12-22 19:15: follow-ups that can run beside `wire`

None of these touch `src/main.rs`, `tests/golden_cli.rs`, `src/watch.rs`,
`src/context.rs` or `src/pace.rs`, which card `wire` may edit.

### `split-render`

- Goal: `src/render.rs` becomes a module directory with every file under 1000
  lines and no behavior change.
- Files: `ai-pace-rust/src/render.rs` moved to `ai-pace-rust/src/render/mod.rs`, new
  files under `ai-pace-rust/src/render/`. Forbidden: everything else;
  `src/lib.rs` must not change.
- Contract: every public path stays, checked with
  `grep -n '^pub ' ai-pace-rust/src/render.rs` before the move. Row assembly
  (`assemble_rows`, `detail_lines`, `Assembled`, lane and window helpers) goes
  to `src/render/rows.rs`, text helpers (`abbrev_ds`, `strip_ansi`, wrapping)
  to `src/render/text.rs`, colors and painting to `src/render/style.rs`. Moved
  items are `pub(super)` unless they were already `pub`. `mod.rs` declares the
  submodules and imports what it uses.
- RED then GREEN: RED: after the `git mv`, before imports are fixed, the crate
  fails to compile. GREEN: `golden_render` checks 896 cases, `golden_mobile`
  and `golden_state` pass, and `wc -l ai-pace-rust/src/render/*.rs` shows no file
  at 1000 lines or more.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_render --test golden_mobile && test -z "$(wc -l ai-pace-rust/src/render/*.rs | awk '$1 >= 1000 && $2 != "total"')"`
  exits 0.
- Commit: `refactor(ai-pace-rust): split the table renderer into a module directory`

### `split-mobile`

- Goal: `src/mobile.rs` becomes a module directory with every file under 1000
  lines and no behavior change.
- Files: `ai-pace-rust/src/mobile.rs` moved to `ai-pace-rust/src/mobile/mod.rs`, new
  files under `ai-pace-rust/src/mobile/`. Forbidden: everything else;
  `src/lib.rs` must not change.
- Contract: every public path stays. Wrapping (`wrap_text`, `wrap_tokens`) goes
  to `src/mobile/wrap.rs`, row assembly and card helpers to
  `src/mobile/cards.rs`. Moved items are `pub(super)` unless already `pub`.
- RED then GREEN: RED: compile failure after the `git mv`. GREEN:
  `golden_mobile` passes 392 cases and `golden_render` checks 896; no file in
  `ai-pace-rust/src/mobile/` reaches 1000 lines.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_mobile --test golden_render && test -z "$(wc -l ai-pace-rust/src/mobile/*.rs | awk '$1 >= 1000 && $2 != "total"')"`
  exits 0.
- Commit: `refactor(ai-pace-rust): split the mobile renderer into a module directory`

### `split-bench`

- Goal: `src/bench.rs` becomes a module directory with every file under 1000
  lines and no behavior change.
- Files: `ai-pace-rust/src/bench.rs` moved to `ai-pace-rust/src/bench/mod.rs`, new
  files under `ai-pace-rust/src/bench/`. Forbidden: everything else;
  `src/lib.rs` must not change.
- Contract: `ai_pace_rust::bench::build_kimi_bench` and
  `ai_pace_rust::bench::render_kimi` keep their names and signatures; they are
  called from `src/build.rs`, `src/render.rs` and `src/mobile.rs`, which you do
  not edit. `render_kimi` and its helpers go to `src/bench/render.rs`; the
  model-bench build stays in `mod.rs`.
- RED then GREEN: RED: compile failure after the `git mv`. GREEN: `golden_state`
  passes 28 cases, `golden_render` checks 896; no file in `ai-pace-rust/src/bench/`
  reaches 1000 lines.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_state --test golden_render && test -z "$(wc -l ai-pace-rust/src/bench/*.rs | awk '$1 >= 1000 && $2 != "total"')"`
  exits 0.
- Commit: `refactor(ai-pace-rust): split the model bench into a module directory`

### `backup-accessors`

- Goal: one place derives the backup and history paths.
- Files: `ai-pace-rust/src/backup.rs`, `ai-pace-rust/src/history.rs`. Forbidden:
  everything else.
- Contract: `pub fn backup_dir(paths: &Paths) -> std::path::PathBuf` and
  `pub fn history_file(paths: &Paths) -> std::path::PathBuf` in `backup.rs`;
  every function in `backup.rs` uses them; `history.rs` calls them and no
  longer builds those paths itself.
- RED then GREEN: RED: `grep -c '"backups"' ai-pace-rust/src/history.rs` is above
  zero. GREEN: it is zero and `backup` and `golden_history` pass.
- Done-check (unverified):
  `test "$(grep -c '"backups"' ai-pace-rust/src/history.rs)" -eq 0 && cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test backup --test golden_history`
  exits 0.
- Commit: `refactor(ai-pace-rust): derive backup paths in one place`

### `free-quota-rows`

- Goal: `detect_free_quota` computes from cached rows like every other loader.
- Files: `ai-pace-rust/src/types.rs`, `ai-pace-rust/src/usage.rs`,
  `ai-pace-rust/src/cache.rs`, `ai-pace-rust/src/quota.rs`,
  `ai-pace-rust/tests/cache.rs`, `ai-pace-rust/tests/golden_quota.rs`. Forbidden:
  everything else.
- Contract: `UsageRow` gains `finish: Option<String>` and `error: String` (the
  raw `data.error` text, empty when absent). `read_rows` returns every row
  whose `data` is a JSON object, with zero tokens when `tokens` is missing;
  it no longer drops tokenless rows. The cache schema becomes `3`; older caches
  rebuild. `detect_free_quota` becomes `read_rows(db, since_ms, RowPred::All)`
  followed by `detect_free_quota_from_rows(now, &rows)`, and that function
  replaces its counters-only placeholder with the real verdict.
- RED then GREEN: RED: on `tests/golden/fixtures/free-limit.db`,
  `detect_free_quota_from_rows` on the rows differs from
  `detect_free_quota(now, Some(db))`. GREEN: they are equal on every fixture
  database, and every golden suite is green.
- Done-check (unverified):
  `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_quota --test golden_usage --test cache --test types_roundtrip`
  exits 0.
- Commit: `feat(ai-pace-rust): compute free-flash quota from cached rows`

### `docs-ai-pace-rust`

- Goal: `docs/ai-pace-rust.md` describes the system as built, not as planned.
- Files: `docs/ai-pace-rust.md` only. Forbidden: everything else.
- Contract: the first paragraph after the title is a plain-language overview.
  Sections, each checked against the code it names: build and install;
  benchmark and budgets; how a frame is built (refresher thread every 30 s with
  `quota-axi --json --max-age 30s`, then `cache::refresh_all`, the `_from_rows`
  loaders, `build`, `render`); cache layout under `~/.cache/ai-pace-rust/`; the
  `AI_PACE_RUST_*` seams as a table with defaults from `src/paths.rs`; the
  write-flag guard; known gaps; the Python baseline pin with `gen.py --check`
  and `gen.py --write`. Read `src/paths.rs`, `src/cache.rs`, `src/snapshot.rs`
  and `src/claude.rs` for the names. List only flags that appear in the help
  text of `src/args.rs`. For behavior that lives in the not-yet-merged `wire`
  card, link to `plans/ai-pace-rust.md` instead of describing it.
- Done-check (unverified):
  `test $(grep -c '^## ' docs/ai-pace-rust.md) -ge 7 && grep -q 'AI_PACE_RUST_HOME' docs/ai-pace-rust.md && grep -q 'usage-cache.json' docs/ai-pace-rust.md && grep -q 'max-age 30s' docs/ai-pace-rust.md`
  exits 0.
- Commit: `docs(ai-pace-rust): describe the caches, seams and frame path`

## Checklist

- [x] Record `git status --short` and the sha256 of the three Python sources
      and `tests/test_ai_pace_*.py` in this plan: see Verification evidence.
- [x] Commit this plan and `prompts/ai-pace-rust.md` with subject
      `docs(plan): add ai-pace-rust`, then push: `bc49651b`, pushed.
- [x] Wave 1: `scaffold`.
- [x] Wave 2a: `width` merged.
- [x] Wave 2b, 10 workers in total (the user's explicit cap, 2026-12-22
      17:30): `golden-gen-read`, `golden-gen-write`, `types` (one retry),
      `term`, `watch-loop`, `parity-util`, `backup`, `quota-snapshot`, `args`
      merged; `bench` merged with its done-check pending `wire`.
- [x] Wave 3, after `types` and both generators merge: `pace-core`, `context`,
      `usage-opencode`, `usage-claude`, `quota`, `render-table`,
      `render-mobile`, `apply`, `revert-history` (after `backup` too).
- [x] Wave 4: `build`.
- [x] Wave 5: `wire`; `bench` done-check. The two scripts stay repo-local
      under `scripts/` (`.chezmoiignore` ignores `scripts/*` and
      `refresh-config` excludes `scripts`), so invoke them from the repo root;
      `refresh-config` is not needed for them.
- [x] Record benchmark evidence and the final sha256 comparison under
      Verification evidence.

## Risks and rollback

| Risk | Handling |
| --- | --- |
| The Python spec moves while the port runs (someone is editing it). | `gen.py --check` fails on a source hash change; regenerate and rerun goldens before merging the next wave. |
| ds-1214 workers loop on the borrow checker. | Cards are one module each with a typed contract; the prompt stops them after three failures; the orchestrator may rerun a card on a stronger model, which the user approves. |
| LIKE parity: a substring in message content matches SQL but no parsed field. | `raw_flags` stores the LIKE result on the raw text. |
| Late row mutations older than 15 minutes. | The 15 s reconcile covers 32 days; a row older than 32 days affects only the Kimi all-time map, recounted daily. |
| Timing under load (load average 49 today). | The bench prints load; budgets are asserted anyway because the Rust path does no heavy work. |
| Benchmarks run Python commands that write live Python state. | Same writes the running dashboards make every 5 s; stated in the script header. |
| Two pre-existing Python test failures on the dirty tree. | Not this plan's work. Recorded as baseline; do not fix or stage. |
| Rust binary stays uninstalled after a reboot of the repo checkout. | `executable_ai-pace-rust-build` is idempotent; rerun it. |

Rollback: every card is one commit that adds files under `ai-pace-rust/`,
`scripts/`, and docs. `git revert` of the range removes the port without
touching production. Python state is never written by the Rust binary.

Protected dirty state at planning time: `docs/media-screensaver.md`,
`dot_agents/skills/postmortem-memory-fix/*`, `dot_config/opencode/opencode.json`,
`dot_local/bin/executable_ai-pace`, `scripts/executable_kitty-monitor-font`,
`scripts/media_screensaver/main.py`, `tests/test_kitty_monitor_font.py`,
untracked `docs/command-code.md`,
`docs/postmortem/2026-12-22-spotify-slow-launch-cpu-starvation.md`, `os`,
`subprocess`, `sys`, `tests/test_media_screensaver_monitor_cache.py`,
`tests/test_ai_pace_clock_daily.py`. Never stage these.

## Verification

Automated, per card: the done-check in the card.

Automated, at the end (run fresh and record output and exit status):

    cargo test --release --manifest-path ai-pace-rust/Cargo.toml
    python3 ai-pace-rust/tests/golden/gen.py --check
    python3 ai-pace-rust/tests/golden/gen_write.py --check
    scripts/executable_ai-pace-rust-build && scripts/executable_ai-pace-rust-bench --runs 10
    sha256sum dot_local/bin/executable_ai-pace dot_local/bin/ai_pace_benchmark.py dot_local/bin/ai_pace_history.py tests/test_ai_pace_*.py
    python3 -m pytest tests/test_ai_pace_lanes.py tests/test_ai_pace_mobile.py -q

The sha256 lines must equal the ones recorded at the start, and pytest must
still report the same 2 pre-existing failures and no new one.

Manual:

- Run `ai-pace-rust` in a terminal 120 columns wide: the table appears within
  1 s, countdowns tick every second, and no row is `No data` after 5 s.
- Press Ctrl-C: the alternate screen closes and the shell prompt returns.
- `ai-pace-rust --plain --once | diff - <(ai-pace --plain --once)` shows only
  time-of-day differences.
- Confirm `ls -la ~/.cache/ai-pace/` mtimes do not change while `ai-pace-rust`
  runs with Python dashboards stopped.

## Verification evidence

Baseline recorded 2026-12-22 after wave 1, on `main`. sha256 prefixes of the
Python sources and their tests, which this work must not change: 52e34ab5ee9e executable_ai-pace; b108016c2110 ai_pace_benchmark.py; eb5adfcb3f48 ai_pace_history.py; f067b0326120 test_ai_pace_agy.py; 096de9b8d13e test_ai_pace_clock_daily.py; cde2b0cad2da test_ai_pace_lanes.py; 3f5102a79692 test_ai_pace_mobile.py; 73683be8b05d test_ai_pace_start_clock.py; 

Baseline drifted during the port: sibling commits `66702ec4`, `8af10474` and
`d524dac1` edited `dot_local/bin/executable_ai-pace` (now
`774b33f55844...`) and added `tests/test_ai_pace_color_scale.py`, refreshing
the golden fixtures each time. `gen.py --check` and `gen_write.py --check`
pass against current `main`, so the live Python plus fixtures are the pin;
the baseline sha above is historical.

Python pytest on the dirty tree before this work: 2 failed, 143 passed (named
under Current context). Another session keeps editing ai-pace, so
`gen.py --check` is the guard.

| Card | Commit | Done-check | Result |
| --- | --- | --- | --- |
| `scaffold` | `9a920fc2` | `cargo build --release ... && ai-pace-rust --version && test -z "$(git status --short ai-pace-rust \| grep target)"` | exit 0, `ai-pace-rust 0.1.0`; orchestrator rerun; `cargo test --release` 3 passed |
| `width` | `bacf1379` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test width` | exit 0, 5 passed; orchestrator rerun |
| `golden-gen-write` | `808cde53` | `python3 ai-pace-rust/tests/golden/gen_write.py --check && test $(wc -l < .../write_cases.jsonl) -eq 8` | exit 0, 8 cases match; orchestrator rerun after rebase |
| `term` | `00a87ce5` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test term` | exit 0, 4 passed; orchestrator rerun; port matches Python `shutil.get_terminal_size(fallback=(120, 24))` precedence |
| `parity-util` | `ab22277a` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test parity_util` | exit 0, 12 passed; orchestrator rerun |
| `quota-snapshot` | `74cdd94c` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test snapshot` | exit 0, 9 passed; orchestrator rerun |
| `watch-loop` | `29ad49e3` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test watch` | exit 0, 7 passed; orchestrator rerun |
| `backup` | `ad561367` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test backup` | exit 0, 6 passed; orchestrator rerun |
| `args` | `7f1272a9` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test args` | exit 0, 12 passed; orchestrator rerun; argparse error texts copied from Python stderr |
| `types` | `6c0341ae` (retry) | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test types_roundtrip` | exit 0, 2 passed over 28 golden states after the retry; first run failed on a nullable field |
| `bench` | `434cbe5c` | `scripts/executable_ai-pace-rust-build && scripts/executable_ai-pace-rust-bench --runs 10` | merged; done-check pending `wire`, by design |
| fixture refresh | `25327943` | `gen.py --check`, `gen_write.py --check` | exit 0; Python `66702ec4` moved 228 of 952 render cases (wide-table heat scale), no other file |
| `context` | `5184d776` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_context` | exit 0, 3 passed over 28 state cases; orchestrator rerun after rebase |
| `usage-claude` | `ddbfc399` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_claude --test claude_cache` | exit 0, 1 + 5 passed; orchestrator rerun after rebase |
| `usage-opencode` | `7bbb59a3` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_usage --test cache` | exit 0, 2 golden + 6 cache tests; orchestrator rerun after rebase. Known gaps: a SQLite read error returns no rows instead of Python's `error` string; `opendesign_spend` falls back to `tokens.cost` |
| `quota` | `043c2f17` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_quota` | exit 0, 3 passed; orchestrator rerun after rebase. Deviation: `detect_free_quota` queries SQLite directly (as Python does) instead of taking cached rows; it must run only in the refresher thread. Follow-up: feed it `cache::refresh` rows |
| `pace-core` | `5511db85` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_pace` | exit 0, 2 passed (22 helpers, 42 checks); orchestrator rerun after rebase |
| `revert-history` | `66be0fc5` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_history` | exit 0, 5 passed incl. a differential test against Python `build_usage_history`; orchestrator rerun after rebase. `load_quota_payload` has no 60 s timeout; `wire` routes it through `snapshot` |
| `render-table` | `3af284a6` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_render` | exit 0 with 340 cases byte-exact; 440 mobile and 116 debug cases skipped by a guard while `mobile.rs` and `bench.rs` are stubs. Known gap: `detail_lines` has no fixture at 160 columns |
| `apply` | `44e031e3` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_write` | exit 0, 5 passed (W1, W4, W5, W6); orchestrator rerun after rebase. `sync_if_due` takes a `&dyn Fn(&Value) -> State` builder; `wire` passes `build` |
| `usage-rows` | `ac55900b` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_usage --test cache --test golden_quota` | exit 0, 2 + 8 + 3 passed; orchestrator rerun after rebase. Deviation: `detect_free_quota` stays database-direct because `UsageRow` has no `finish` or `error`; it runs only in the refresher thread |
| `render-mobile` | `2c9e2f00` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_mobile` | exit 0, 392 mobile cases, 0 mismatches; orchestrator rerun after rebase |
| wiring (orchestrator) | `c67a60d3` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_render` | narrow branch of `render` now calls `mobile::render_mobile`: 560 checked, 336 debug cases wait for `bench::render_kimi` |
| `build` | `b0b28740` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_state` | exit 0, 28 golden states; orchestrator rerun after rebase. Python float `//` needed CPython `fmod` emulation |
| wiring (orchestrator) | `6bf34d92` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_render` | debug branch calls `bench::render_kimi` in `render_wide` and `render_mobile`: 896 checked, 0 blocked |
| test fix (orchestrator) | `7fe5cd7c` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test term` | 5 passed five runs in a row. The old test swapped fd 1 under the harness capture and panicked in libtest about one run in three |
| `kimi-cost` | `5076b1aa` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test cache --test golden_usage` | exit 0, 10 + 2 passed; orchestrator rerun after rebase, `golden_render` green beside it. Cache schema is 2, so an older cache rebuilds once |
| `wire` (orchestrator) | `8c16195d` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml && python3 ai-pace-rust/tests/golden/gen.py --check` | rerun after rebase onto `8dcff9fd`/sibling commits: exit 0, 25 suites ok (golden_cli 20 cases), golden files match |
| `free-quota-rows` | `acd1fe1f` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_quota --test golden_usage --test cache --test types_roundtrip` | exit 0 after rebase, 10 + 4 + 2 + 2 passed; full suite green in worker; cache schema 3; `detect_free_quota` uses `query_rows` so unreadable-DB errors keep their class; `tokens_present` and `finish`/`error` added to `UsageRow`; residual no-fixture gaps: `hits_24h` tests `model != "?/?"`, numeric-string `intish` |
| `backup-accessors` | `16dd20b3` | `test "$(grep -c '"backups"' ai-pace-rust/src/history.rs)" -eq 0 && cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test backup --test golden_history` | exit 0, 6 + 5 passed; orchestrator rerun after rebase |
| `split-mobile` | `fa391710` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_mobile --test golden_render --test golden_state` | exit 0 after rebase, 1 + 1 + 1 passed; `src/mobile.rs` split into `mod.rs` 461, `cards.rs` 771, `wrap.rs` 206; line gate clear; worker tried `git push -u` against card rules, push job killed before transfer, orchestrator merged |
| `split-bench` | `bdc30cc6` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_state --test golden_render` | exit 0 after rebase, 1 + 1 passed; `src/bench.rs` moved to `src/bench/mod.rs` 676 lines + `src/bench/render.rs` 414; orchestrator rerun |
| `split-render` | `cc7f42e7` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test golden_render --test golden_mobile --test golden_state` | exit 0 after rebase onto `8af10474`, 1 + 1 + 1 passed; `src/render.rs` split into `mod.rs` 323, `rows.rs` 746, `style.rs` 239, `text.rs` 269; sibling `8af10474` pace-headroom colour change reapplied inside `style.rs`/`mod.rs`; `gen.py --check` passes |
| `golden-gen-read` | `9bf615e8` | `python3 ai-pace-rust/tests/golden/gen.py --check` | exit 0, `golden files match`; 28 state, 952 render, 30 usage, 20 cli, 2 watch cases; largest file 2.66 MB |
| `wire` | `aa370ceb` | `cargo test --release --manifest-path ai-pace-rust/Cargo.toml && python3 ai-pace-rust/tests/golden/gen.py --check` | exit 0, 25 suites `ok` (20 CLI cases in 1 test), `golden files match`; orchestrator rerun after rebase. `--json` matches Python bytes through a main.rs shim that restores `pace.burnMultiple` integers and Python key order; a follow-up can move that into `types` serialization. Live watch persists state and re-applies context per frame like Python; the write paths have no CLI golden case |
| cache hot path (2026-12-23) | `0007cd00` | `scripts/executable_ai-pace-rust-bench --runs 10` | exit 0, all budgets met at load 2.68 on 12 cores: A1 43.5 ms, A2 44.2 ms, A4 44.8 ms, A3 first frame 1.0 ms with 5 frames and snapshot, A4F 3 frames in 3 s, A5 `cargo test --release` green; one-shot and watch use the shared usage cache, `usage-cache.bin` mirror, row-based free-Flash verdict, directory-mtime Claude cache and async watch refresher; `watch_dashboard` exits 130 only on SIGINT and 0 otherwise; added cache mirror invalidation test |
| DeepSeek limits (2026-12-23) | `c8e054a2` | `python3 dot_agents/skills/postmortem-memory-fix/scripts/postmortem_memory.py check --postmortem docs/postmortem/2026-12-23-opencode-deepseek-flash-limit-compaction-loop.md` | exit 0, empty errors/changed/unregistered_aliases/missing_sources; raised `opencode-go/deepseek-v4.1-flash` and `opendesign/deepseek-v4.1-flash*` to 1000000/616000/384000 and free Flash to 200000/168000/32000 from OpenCode v2.6.7 source and models.dev; repo and live config matched; exact `{env:OPENDESIGN_API_KEY}` credential approval appended to `scripts/privacy_gate_approvals.json` |

## Final verification (2026-12-23, commits `c8e054a2` and `0007cd00`)

- `scripts/executable_ai-pace-rust-build` exit 0, installed `~/.local/bin/ai-pace-rust`.
- `scripts/executable_ai-pace-rust-bench --runs 10 --plain` exit 0, all budgets met (A1 43.5 ms <= 60; A2 44.2 ms <= 600; A4 44.8 ms <= 50; A3 first frame 1.0 ms, 5 frames, snapshot written; A4F 3 frames; A5 cargo test green).
- `cargo test --release --manifest-path ai-pace-rust/Cargo.toml` exit 0.
- `python3 ai-pace-rust/tests/golden/gen.py --check` exit 0 (`golden files match`); `python3 ai-pace-rust/tests/golden/gen_write.py --check` exit 0 (8 cases match).
- `python3 -m pytest tests/test_ai_pace_lanes.py tests/test_ai_pace_mobile.py -q` exit 0 (123 passed, 8 subtests passed); Python sources were not modified by this work.
- Live `~/.config/opencode/opencode.json` byte-matches `dot_config/opencode/opencode.json` after the DeepSeek limit change.
- `python3 dot_agents/skills/postmortem-memory-fix/scripts/postmortem_memory.py check --postmortem ~/linux-config/docs/postmortem/2026-12-23-opencode-deepseek-flash-limit-compaction-loop.md` exit 0 with empty `errors`, `changed`, `unregistered_aliases` and `missing_sources`.

## Review notes

- Language choice was put to the user with the measured split; the user chose
  Rust and a full port over the recommended read-path-only port.
- The `--watch` default changes from 5 s to 1 s in the Rust binary only.
- Python `sync_if_due` already skips refreshes for a 240 s-old state file; the
  Rust snapshot reuses that idea at 60 s for one-shot callers.
- `scaffold` worker notes for later cards: `--help` still says "default 5s"
  while bare `--watch` is 1.0 s (`wire` reconciles); `--help` is handled before
  `args::parse`; tests that set `AI_PACE_RUST_*` variables mutate process env and
  must serialize with a mutex like `tests/paths.rs` does.
- 2026-12-22 18:12: known gap from `context`: `types::Warning` has only
  `text`; Python appends ` — <sub>` when a warning carries `sub`, and no golden
  case has one. Unported until a fixture covers it.
- 2026-12-22 17:45: `gen.py --check` on the main checkout exits 2 because
  `dot_local/bin/executable_ai-pace` changed after BASELINE was pinned; the
  other session is still editing ai-pace. The port targets the pinned spec.
  Before `wire`, regenerate once (`gen.py --write`), review the fixture diff
  and fix drift; verify `gen.py --check` only in a clean worktree.
- 2026-12-22 17:15, user asked to swarm more: `golden-gen-write` got its own
  `gen_write.py`, `width_table.bin` was committed first, `types` starts on
  self-computed samples, and `bench` moved into wave 3. Cap stays 10 minus
  other sessions' eco workers.

## Self-check

- [x] A worker reading only this file and its card's files can finish it.
- [x] Every card has files, contract, done-check and commit.
- [x] No sudo, network, publish or paid step exists in a card; worker launch
      needs user approval.
- [x] `git ls-files --error-unmatch plans/ai-pace-rust.md` exits 0.
- [x] Acceptance checks are runnable by someone other than the model.
- [x] Every `{{CARD_ID}}` use has a value in the shard table.
