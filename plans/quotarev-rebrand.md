# Quotarev rebrand

Status: complete
Owner: OpenCode session, 2026-12-23

## Goal

Rename the project from `ai-pace-rust` to `quotarev` everywhere a user or
developer sees it, and present Rust speed and benchmarks in the GitHub About
text and repository name.

## Scope

- GitHub: rename `Kevin-Mok/ai-pace-rust` to `Kevin-Mok/quotarev`, rewrite the
  description around Rust speed and benchmark numbers.
- Crate, library and binary: `quotarev`, `quotarev`, `quotarev`.
- Scripts: `scripts/quotarev-build`, `scripts/quotarev-bench`.
- Current docs: `docs/quotarev.md`, README.
- Rust seams: `AI_PACE_RUST_*` -> `QUOTAREV_*`; Python `AI_PACE_*` aliases stay.
- State and install paths: `~/.cache/quotarev`, `~/.local/bin/quotarev`.
- Tests and golden fixtures that assert the binary name, env seams or fake
  `quota-axi` comment.
- Historical records stay as written: `plans/ai-pace-rust*.md`,
  `prompts/ai-pace-rust.md`, `docs/handoffs/2026-12-22-ai-pace-rust.md`,
  `.harness/ai-pace-rust/`.

Out of scope: the Python `ai-pace` tool, its env vars, cache paths and routing
block markers (`<!-- ai-pace:start -->`). They are parity targets.

## Cards

- [x] C1 Rename files and crate/binary identifiers.
- [x] C2 Rename Rust env seams and state/install paths.
- [x] C3 Update README, `docs/quotarev.md`, plan/prompt links and benchmark
  presentation.
- [x] C4 Update tests, golden fixtures and fake quota comments.
- [x] C5 Rename GitHub repo, set About text and refresh topics.
- [x] C6 Verify: `cargo test --release`, `quotarev --help`, `quotarev --version`,
  benchmark run, golden checks, GitHub metadata read-back.

## Risks

- Golden tests assert exact text. Any missed string fails the suite.
- Installed `ai-pace-rust` binary and old cache remain; removing them is a
  user-visible cleanup described in the README.
- GitHub rename leaves redirects for the old name, but the local remote URL
  must be verified after `gh repo rename`.

## Verification

- `cargo test --release` green before and after the rename.
- `scripts/quotarev-build --plain` installed `~/.local/bin/quotarev`.
- `quotarev --version` prints `quotarev 0.1.0`; `--help` uses the new name.
- `scripts/quotarev-bench --runs 5 --plain` at load 12.49: A1 50.6 ms,
  A2 61.3 ms, A3 first frame 1.0 ms with 5 frames and a snapshot, A4F 3 frames,
  A5 green. A4 measured 53.3 ms against a 50 ms budget (over by 3.3 ms under
  heavy load; it passed at 44.8 ms on a quiet machine on 2026-12-23).
- `gh repo view --json name,description,repositoryTopics` shows `quotarev`,
  the new About text and `benchmark`/`performance` topics.
- Local `origin` is `git@github.com:Kevin-Mok/quotarev.git`.
