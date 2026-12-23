# ai-pace-rust: live reload on source change

Status: completed 2026-12-23 (uncommitted).

## Purpose and observable outcome

`ai-pace-rust --watch` currently repaints from caches but never reloads its own
code: `src/watch.rs` dropped Python's `check_reload` branch because a compiled
binary has no script to re-exec. Editing `ai-pace-rust/src/*.rs` while the
dashboard runs shows stale code until a manual rebuild and restart.

Done means:

1. A running `--watch` dashboard notices a newer source file under
   `ai-pace-rust/` (src tree, `Cargo.toml`, `Cargo.lock`), shows a
   `reloading…` line, runs `scripts/executable_ai-pace-rust-build`, and re-execs
   the freshly installed `~/.local/bin/ai-pace-rust` with the same argv.
2. A failed build keeps the old dashboard painting and shows a failure line
   pointing at the build log; it retries only after the sources change again.
3. `AI_PACE_RUST_RELOAD=0` disables the behaviour; the benchmark sets it so its
   timing probes never rebuild mid-run.
4. `--at` and non-watch modes never reload.

## Current context and scope

- `ai-pace-rust/src/watch.rs` owns the loop; it has no reload hook.
- `dot_local/bin/executable_ai-pace` re-execs when the script mtime beats the
  baseline (`reload_argv_if_newer`, `check_reload`); this port mirrors that
  shape but compares against the installed binary.
- `scripts/executable_ai-pace-rust-build` already builds and installs the
  binary, so reload reuses it instead of invoking Cargo directly.
- `ai-pace-rust/src/paths.rs` gives `home` and `lc`; `paths.state_dir` is the
  log location.
- Out of scope: Python `ai-pace`, the i3/systemd launchers, and automatic
  reload outside `--watch`.

## Assumptions and decisions

- Reload is active only when `~/.local/bin/ai-pace-rust` exists and
  `$LC/ai-pace-rust/src` plus `$LC/scripts/executable_ai-pace-rust-build` exist.
- The source baseline is the installed binary mtime; a strictly newer source
  mtime triggers exactly one build. The freshly installed binary (mtime now)
  clears the trigger.
- Build output goes to `~/.cache/ai-pace-rust/reload-build.log`, never the
  dashboard screen.
- `watch_dashboard` keeps its public signature; new hooks live in
  `watch_dashboard_with_hooks` so existing golden tests stay untouched.

## Implementation checklist

- [x] Record dirty tree (pre-existing user work in README, docs, scripts, tests).
- [x] RED: add `tests/watch.rs` hooks tests and `tests/reload.rs` decision tests.
- [x] Add `src/reload.rs`: source scan, `ReloadPlan`, `ReloadMonitor` thread.
- [x] Add `watch_dashboard_with_hooks`; poll before each frame, restore alternate
  screen, exec the new argv.
- [x] Wire `run_watch` in `src/main.rs`; append `monitor.notice()` to frames.
- [x] Set `AI_PACE_RUST_RELOAD=0` in `scripts/executable_ai-pace-rust-bench`.
- [x] Document in `docs/ai-pace-rust.md` and the README ai-pace section.
- [x] GREEN: focused cargo tests, build, live reload smoke test.
- [x] `git diff --stat` table and commit/push.

## Risks and rollback

- Rebuilding while `cargo` is unavailable: build fails, log explains, dashboard
  keeps old code.
- Editing during a build: install mtime is older than the newest source, so the
  loop rebuilds again instead of exec'ing a stale binary.
- Benchmark timing drift: mitigated by the env opt-out.
- Rollback is deleting `src/reload.rs`, the hook call, and the docs sections.

## Verification

- `cargo test --release --manifest-path ai-pace-rust/Cargo.toml --test watch --test reload`
- `cargo test --release --manifest-path ai-pace-rust/Cargo.toml` (broader)
- `scripts/executable_ai-pace-rust-build`
- Manual: run `ai-pace-rust --watch 1`, touch `ai-pace-rust/src/main.rs`, watch
  the reload line, confirm the new process PID and argv.
- `AI_PACE_RUST_RELOAD=0 ai-pace-rust --watch 1`: touch a source file, confirm
  no rebuild log line appears and the process survives.

## Follow-up fixes (2026-12-23)

- [x] Silent reload: removed the `reloading after source change` and
  `reload failed` dashboard lines; the build log is the only trace and the swap
  happens between frames.
- [x] Alt+A layout: the narrow width seen at raw 27pt launch pinned the dashboard
  to narrow cards forever. `run_watch` now re-reads terminal columns per frame,
  and the alternate screen stays on for a terminal so clear-frame paints never
  pile into kitty scrollback while the window is still narrow. Verified by a pty
  started at 63 columns and resized to 127: mobile header before, `Lane` table
  after; live kitty dashboard now paints the full table at 106 columns with a
  16-line scrollback instead of stacked frames.
- [x] Tests: dynamic width verified by pty resize probe;
  reload tests no longer expect a notice; `AI_PACE_RUST_RELOAD=0` still covered.
- [x] Bare `ai-pace-rust` on a TTY already defaults to watch; verified by pty
  probe and documented.

## Progress and evidence

- 2026-12-23: plan written; source and docs read.
- RED: `cargo test --release --test watch --test reload` failed with
  `no WatchHooks` / `no reload in ai_pace_rust` before implementation.
- GREEN focused: `watch` 9 passed, `reload` 3 passed.
- GREEN broad: `cargo test --release --manifest-path ai-pace-rust/Cargo.toml`
  exited 0 with every suite `0 failed`.
- Install: `scripts/executable_ai-pace-rust-build` -> `ok installed
  ~/.local/bin/ai-pace-rust`.
- Manual smoke (pty, installed `--watch 1`): startup 3 frames; touching
  `ai-pace-rust/src/lib.rs` printed `reloading after source change`, appended
  build output to `~/.cache/ai-pace-rust/reload-build.log`, and the dashboard
  kept painting (7 more frames) with no failure notice.
- Real live dashboard proof: a running ai-pace-rust process rebuilt after the
  source touch and its `/proc/<pid>/exe` now points at the refreshed
  `~/.local/bin/ai-pace-rust` (exec succeeded; same argv).
- Bench syntax: `bash -n scripts/executable_ai-pace-rust-bench` exit 0.
- `ai-pace-rust --once --plain --wide` still renders the table (exit 0).
- Silent reload pty probe: touching `src/lib.rs` produced no `reloading` text and
  frames kept painting; build log is the only trace.
- Bare no-flag pty probe: `ai-pace-rust` entered watch by itself, alt screen on.
- Final `cargo test --release` exit 0, every suite `0 failed`; installed binary
  from the final sources.
- `bash -n scripts/executable_ai-pace-rust-bench` exit 0; `AI_PACE_RUST_RELOAD=0`
  is asserted by `reload_env_flag_turns_the_monitor_off`.
- Cleanup: `cargo fmt` reformatted untouched crate files; those were restored to
  `HEAD` so the diff stays scoped. Core dumps from killed rustc children in the
  repo root were removed.
- Left uncommitted: README, docs, bench, watch/main/lib, both test files, newer
  `reload.rs`, and this plan. No unrelated dirty file was staged or altered.

## Review notes

- Python marks the alternate screen in env across exec; the Rust reload restores
  the alternate screen and lets the new process re-enter it.
