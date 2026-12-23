# Checks — ai-pace-rs handoff (evidence review at 2026-12-22 19:22–19:30)

Reviewer: fresh read-only subagent `ses_d5fba8644ffeSTTPALyK3OjXZB`.

| Claim | Verdict | Evidence |
|---|---|---|
| DC1 full port passes Python goldens (finalized cards) | **PASS** | Fresh `cargo test --release --manifest-path ai-pace-rs/Cargo.toml` → exit 0, 21 suites, 0 failed (args 12, backup 6, cache 10, claude_cache 5, golden_claude 1, golden_context 3, golden_history 5, golden_mobile 1, golden_pace 2, golden_quota 3, golden_render 1 (896 cases), golden_state 1, golden_usage 2, golden_write 5, parity_util 12, paths 3, snapshot 9, term 5, types 2, watch 7, width 5). `python3 ai-pace-rs/tests/golden/gen.py --check` → exit 0, "golden files match". No `tests/golden_cli.rs` in main. |
| DC2 `wire` merged, golden_cli passes, binary side-by-side usable | **OPEN** | `wire` worker PID 3285055 alive in `.worktrees/ai-pace-rs-wire`; only artifact is untracked `?? ai-pace-rs/tests/golden_cli.rs`; worktree log tip = `3e5649ad` (no `feat(ai-pace-rs): wire the CLI`). `~/.local/bin/ai-pace-rs` (17:44) answers `--help`/`--version` (0.1.0, exit 0) but real invocations exit 70 (`docs/ai-pace-rs.md:13`; bench log: "process exited 70 before a frame"). |
| DC3 A1–A5/P1 budgets verified | **FAIL / stale** | Only bench evidence is `/tmp/opencode/swarm/bench-173129.out`: "5 budget(s) failed: A1 A2 A4 A3 A4F". Plan evidence table (`plans/ai-pace-rs.md`, `bench` row): "merged; done-check pending `wire`, by design". No exit-0 `scripts/executable_ai-pace-rs-bench` run recorded. |
| DC4 rf applied for the two new scripts | **FAIL** | `chezmoi status scripts/ai-pace-rs-bench` → "not managed"; `.chezmoiignore:13` = `scripts/*`; `refresh-config.fish:65,110` applies `--exclude scripts`. `~/.local/bin/ai-pace-rs-bench` / `-build` do not exist. Only `~/.local/bin/ai-pace-rs` is live (installed by the build script, not rf). |
| DC5 Python `executable_ai-pace` untouched by ai-pace-rs cards | **QUALIFIED** | No ai-pace-rs-titled commit touches it (`git log -- dot_local/bin/executable_ai-pace` → `66702ec4 feat(ai-pace)` 17:46, +89/−7 at 17:46:08); path clean in `git status`. But 66702ec4 is the sibling Python change in this window (forced fixture refresh `25327943`), and plan:1269 records baseline `52e34ab5` ≠ current `6ff3cf66` (`sha256sum`); `BASELINE.json` says `"generated": "2026-12-15T14:00"` while mtime is today 17:54. |
| DC6 `load_quota_payload` snapshot timeout + free-quota-from-rows | **OPEN (expected)** | `src/history.rs:1101` `Command::new(quota_bin).arg("--json").output()` with no timeout (comment: "Card `wire` can swap in …"); `src/quota.rs:280 detect_free_quota` still DB-direct, used at `:753`; `detect_free_quota_from_rows` (`:236`) exists but unused. |
| DC7 all ai-pace-rs commits pushed | **FAIL (expected)** | `git status -sb` → `## main...origin/main [ahead 33]`; `origin/main` = `abe891bf`, local `7f6b27db`; push job PID 2366943 still in its wait loop (`push.log`, privacy gate pass at 18:14). |
| DC8 six follow-up cards merged/complete | **FAIL (expected)** | Worktrees for split-render/split-mobile/split-bench/free-quota-rows all sit on `605e26c9`; backup-accessors on `16dd20b3`; 5 opencode children `--dir .worktrees/ai-pace-rs-<card>` running; no docs worktree, no `docs-ai-pace-rs` process. |

## Risks noted by reviewer

- **Fixture pin is silently rebased.** Plan baseline `52e34ab5` vs live/BASELINE `6ff3cf66`, and BASELINE's `generated` date is Dec 15 against today's mtime — decide which Python spec is authority before `wire` closes golden_cli.
- **DC4 can't pass as planned.** `scripts/` is `.chezmoiignore`d and `refresh-config` excludes it; either move both scripts to `dot_local/bin/executable_*` + `rf`, or amend the plan.
- **Root-tree junk is stageable.** Untracked `os`, `subprocess`, `sys` (10.9 MB PostScript each) plus `docs/command-code.md`; dirty `dot_config/opencode/opencode.json`, `scripts/executable_media-screensaver`, `plans/ai-pace-rs.md`.
- **Shared spec keeps moving.** 6 eco workers plus main-checkout tests on a box already at load >6; another Python ai-pace edit re-invalidates every golden before `wire` lands.

## Orchestrator updates after the review

- `backup-accessors` merged at `16dd20b3`; evidence row committed at `eb829d56` (19:22).
- Local `main` is now `eb829d56`, 36 ahead of `origin/main`; reviewer's ahead-33 snapshot predates those two commits.
- `git status` at 19:29 showed ` M dot_local/bin/executable_ai-pace` again (another session is actively editing it); never stage or revert it.
