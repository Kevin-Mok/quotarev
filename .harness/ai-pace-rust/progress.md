# ai-pace-rust progress

Status: completed 2026-12-23.
Authoritative plan: `plans/ai-pace-rust.md`.
Final plan/docs commit is the one containing this update; code commits are
`c8e054a2` (DeepSeek limit fix + postmortem) and `0007cd00` (ai-pace-rust hot path).

## Goal

Port Python `ai-pace` to a side-by-side Rust binary `ai-pace-rust` (read path and
write flags), benchmark it against Python, and land it without modifying Python
`dot_local/bin/executable_ai-pace`.

## Final state

- All 28 original and follow-up cards are merged; the `wire` CLI parity suite
  and golden fixtures pass.
- One-shot and watch frames now use the shared usage cache and row-based
  free-Flash verdict; warm reads use the compact `usage-cache.bin` mirror and
  skip cache rewrites when unchanged.
- Watch refreshes quota/cache in a background thread, paints a loading frame
  immediately on cold start, and exits 130 only on SIGINT.
- Claude JSONL loading skips directory walks when recorded directory mtimes are
  unchanged and age-guarded, while still detecting appends/rewrites/truncates.
- A new cache test proves a stale binary mirror falls back to JSON when the
  cache is externally changed or corrupted.
- DeepSeek V4.1 Flash configured limits were raised from the 100k-ceiling config
  to the real model window and documented in
  `docs/postmortem/2026-12-23-opencode-deepseek-flash-limit-compaction-loop.md`.

## Verification

- `scripts/executable_ai-pace-rust-bench --runs 10 --plain`: exit 0, all budgets
  met (A1 43.5 ms, A2 44.2 ms, A4 44.8 ms, A3 1.0 ms / 5 frames / snapshot,
  A4F 3 frames, A5 green), load 2.68 on 12 cores.
- `cargo test --release --manifest-path ai-pace-rust/Cargo.toml`: exit 0.
- `gen.py --check` and `gen_write.py --check`: exit 0.
- `pytest tests/test_ai_pace_lanes.py tests/test_ai_pace_mobile.py -q`: 123
  passed, 8 subtests passed.
- Repo and live `opencode.json` byte-match; postmortem ledger targeted check
  exits 0 with no errors.

## Remaining work

None for this plan. Follow-up switch-over of production callers to
`ai-pace-rust` remains a separate plan.
