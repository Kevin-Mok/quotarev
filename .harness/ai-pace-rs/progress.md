# ai-pace-rs swarm progress

Authoritative plan: `plans/ai-pace-rs.md` (1338 lines, cards + evidence rows).
Worker prompt: `prompts/ai-pace-rs.md`. Launcher: `/tmp/opencode/swarm/run-card.sh <card>`.

## Goal

Port Python `ai-pace` to a side-by-side Rust binary `ai-pace-rs` (read path and
write flags), benchmark it against Python, and land it without modifying
Python `dot_local/bin/executable_ai-pace`. Python `ai-pace` is a forbidden file
in every card.

## State at 2026-12-22 19:31 (local `main` eb829d56)

- All 26 non-`wire` original cards are merged; `backup-accessors` (follow-up)
  merged at `16dd20b3` with its evidence row committed at `eb829d56` (19:22).
  Full `cargo test --release` was green on the integrated tree at 19:04 (after
  wiring `render_kimi` into both renderers and fixing the flaky `term` test).
- Only original card left: `wire` (running since 19:05 in
  `.worktrees/ai-pace-rs-wire`, log `/tmp/opencode/swarm/wire-190507.out`).
  It owns `src/main.rs`, `tests/golden_cli.rs`, and dispatch for all commands.
  At 19:29 it had created untracked `tests/golden_cli.rs`, no commit yet.
- Six follow-up cards were added at 19:13 (`605e26c9`). Five were launched:
  `split-render`, `split-mobile`, `split-bench`, `backup-accessors` (merged),
  `free-quota-rows`. `docs-ai-pace-rs` is the sixth and is NOT launched; it
  must wait for `wire`.
- Local `main` is 36 commits ahead of `origin/main`. Another session's
  `git push` (PID 3278639, privacy gate) is still running; my queued push job
  (PID 2366943) waits for no `git push` and then pushes with SSH keepalive.
  No ai-pace-rs commit is on origin yet.
- Uncommitted in main checkout: `dot_config/opencode/opencode.json`,
  `scripts/executable_media-screensaver`, and `dot_local/bin/executable_ai-pace`
  (another session is editing the Python file); untracked `docs/command-code.md`,
  `os`, `subprocess`, `sys`. All belong to other sessions; preserve them and
  never stage/revert.

## Active worktrees

| Card | Branch | Worktree | Output | Status 19:31 |
| --- | --- | --- | --- | --- |
| `wire` | `ai-pace-rs-wire` | `.worktrees/ai-pace-rs-wire` | `/tmp/opencode/swarm/wire-190507.out` | running, golden_cli.rs untracked |
| `split-render` | `ai-pace-rs-split-render` | `.worktrees/ai-pace-rs-split-render` | `/tmp/opencode/swarm/split-render-191502.out` | running |
| `split-mobile` | `ai-pace-rs-split-mobile` | `.worktrees/ai-pace-rs-split-mobile` | `/tmp/opencode/swarm/split-mobile-191522.out` | running |
| `split-bench` | `ai-pace-rs-split-bench` | `.worktrees/ai-pace-rs-split-bench` | `/tmp/opencode/swarm/split-bench-191542.out` | running |
| `backup-accessors` | merged `16dd20b3` | removed | `/tmp/opencode/swarm/backup-accessors-191602.out` | done, merged |
| `free-quota-rows` | `ai-pace-rs-free-quota-rows` | `.worktrees/ai-pace-rs-free-quota-rows` | `/tmp/opencode/swarm/free-quota-rows-191622.out` | running |

## Recorded deviations and risks

- Known gaps recorded in plan evidence rows: `UsageRow` currently lacks
  `finish`/`error` so `detect_free_quota` reads SQLite directly in the
  refresher thread (follow-up card `free-quota-rows`); `load_quota_payload`
  has no 60 s timeout (`wire` routes it through snapshot); SQLite read errors
  return no rows instead of Python's `error` string; `opendesign_spend` falls
  back to `tokens.cost`; `detail_lines` unproven at 160 columns.
- `wire` log shows a baseline-hash warning while reading the plan:
  `dot_local/bin/executable_ai-pace changed after BASELINE was pinned`.
  Confirm the Python file was not modified by any ai-pace-rs commit before
  merging `wire`; the warning may come from an uncommitted edit by another
  session.
- Workers must not run `cargo fmt` over unowned files; revert unowned
  reformat if it appears before committing.
- `gen.py --check` only passes in a clean worktree; Python has other-session
  uncommitted edits in some checkouts.
- Push must wait for other `git push` and use
  `GIT_SSH_COMMAND='ssh -o ServerAliveInterval=20 -o ServerAliveCountMax=120'`;
  privacy gate takes minutes under load and exits 141 if the connection idles.

## Next action

Wait for the 6 background workers. For each completion: inspect output, rebase
onto `main`, rerun its done-check in the worktree, `git merge --ff-only`, add
the evidence row to `plans/ai-pace-rs.md`, commit, remove the worktree/branch,
push via the fetch-rebase-push cycle. When `wire` merges, launch
`docs-ai-pace-rs`, run `scripts/executable_ai-pace-rs-build` and
`scripts/executable_ai-pace-rs-bench --runs 10`, then `refresh-config`/`rf`.
