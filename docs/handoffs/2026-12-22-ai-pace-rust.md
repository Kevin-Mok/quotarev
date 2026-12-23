# Handoff: ai-pace-rust side-by-side Rust port

Status: completed 2026-12-23.

## Goal and Done Criteria

Goal: port `ai-pace` to side-by-side Rust `ai-pace-rust` (read+write), benchmark it
against Python, and keep Python `ai-pace` untouched.

- DC1: original goldens match Python; `cargo test --release` green — met.
- DC2: `wire` merged; `golden_cli` passes and all commands dispatch — met.
- DC3: `scripts/executable_ai-pace-rust-bench --runs 10` passes — met; all budgets
  passed at load 2.68 on 12 cores (A1 43.5 ms, A2 44.2 ms, A4 44.8 ms, A3 1.0 ms
  first frame with 5 frames/snapshot, A4F 3 frames in 3 s, A5 green).
- DC4: build/bench scripts remain repo-local under `scripts/` (chezmoi-ignored
  by design) — documented and in use.
- DC5: no ai-pace-rust commit modifies `dot_local/bin/executable_ai-pace` — met.
- DC6: `load_quota_payload` snapshot timeout and row-based free-quota detection —
  free-quota path now feeds cached rows; history payload path remains a noted
  gap in `docs/ai-pace-rust.md`.
- DC7: ai-pace-rust commits pushed to `origin/main` — see push status in the final
  task response.
- DC8: all follow-up cards merged and green — met.

## Code and docs

- Code/perf commit: `0007cd00` (`perf(ai-pace-rust): serve one-shot and watch from
  caches`). Added `usage-cache.bin` fast mirror with JSON-metadata validation,
  unchanged-refresh write skipping, O(n+m) upsert, row-based free-Flash quota
  detection, Claude directory-mtime cache, async watch refresher with immediate
  loading frame, and 0-on-normal/130-on-SIGINT watch exit.
- Compaction fix commit: `c8e054a2` (`fix(opencode): raise DeepSeek Flash limits
  and record postmortem`). Raised DeepSeek V4.1 Flash configured limits to the
  real model window after OpenCode v2.6.7 source confirmation; repo and live
  config byte-match.
- Documentation: `docs/ai-pace-rust.md`, `plans/ai-pace-rust.md`,
  `docs/postmortem/2026-12-23-opencode-deepseek-flash-limit-compaction-loop.md`,
  `.harness/ai-pace-rust/{progress,checks}.md`.

## Verification

- Fresh `scripts/executable_ai-pace-rust-bench --runs 10 --plain`: exit 0, all
  budgets met.
- `cargo test --release --manifest-path ai-pace-rust/Cargo.toml`: exit 0.
- `gen.py --check` and `gen_write.py --check`: exit 0.
- `python3 -m pytest tests/test_ai_pace_lanes.py tests/test_ai_pace_mobile.py -q`:
  123 passed, 8 subtests passed.
- `postmortem_memory.py check --postmortem ...`: exit 0, empty errors/changed/
  unregistered_aliases/missing_sources.
- Preserved pre-existing untracked `docs/work-done/*`, `os`, `subprocess`, `sys`
  and sibling dirty `sources.json` changes; removed untracked
  `ai-pace-rust/examples/`.

## Remaining

Switch-over of production callers (fish, i3, systemd, aliases) to `ai-pace-rust`
remains a separate follow-up plan. `--export-history` timeout gap is recorded in
`docs/ai-pace-rust.md`; no fresh-session runtime reproduction of the compaction
limits was run.
