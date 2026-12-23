# Checks — ai-pace-rust final verification (2026-12-23)

| Claim | Verdict | Evidence |
|---|---|---|
| Port and wire suites green | PASS | `scripts/executable_ai-pace-rust-bench --runs 10 --plain` A5 ran `cargo test --release --manifest-path ai-pace-rust/Cargo.toml`, exit 0; fresh standalone run also exit 0 |
| All timing/frame budgets met | PASS | Same bench, exit 0 at load 2.68 on 12 cores: A1 43.5 ms <= 60; A2 44.2 ms <= 600; A4 44.8 ms <= 50; A3 first frame 1.0 ms, 5 frames, snapshot written; A4F 3 frames in 3 s |
| Golden parity | PASS | `python3 ai-pace-rust/tests/golden/gen.py --check` -> `golden files match`; `gen_write.py --check` -> 8 cases match; both exit 0 |
| Python lane/mobile regression | PASS | `python3 -m pytest tests/test_ai_pace_lanes.py tests/test_ai_pace_mobile.py -q` -> 123 passed, 8 subtests passed, exit 0 |
| Rust write path parity | PASS | `cargo test --release` golden_cli and golden_write green; no Python source modified by ai-pace-rust commits |
| Cache mirror invalidation | PASS | `cargo test --release --test cache` 11 passed, including `stale_binary_mirror_falls_back_to_json` |
| DeepSeek compaction fix applied | PASS (code/config scope) | Repo/live `opencode.json` byte-match; `opencode-go/deepseek-v4.1-flash` now context 1000000/input 616000/output 384000; source formula gives ceiling 604000 vs old 100000 |
| Postmortem/ledger update | PASS | Targeted `postmortem_memory.py check --postmortem docs/postmortem/2026-12-23-opencode-deepseek-flash-limit-compaction-loop.md` exit 0 with empty errors/changed/unregistered_aliases/missing_sources |
| Privacy gate approvals preserved | PASS | Exact new blob hash approved for the env-reference credential match in `scripts/privacy_gate_approvals.json`; staged gate PASS; sibling `sources.json` dirty changes preserved unstaged |

No runtime fresh-session reproduction of the old/new compaction limits was
performed; that limitation is recorded in the postmortem.
