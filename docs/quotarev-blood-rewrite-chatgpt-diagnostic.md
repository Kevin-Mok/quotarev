# Quotarev → Blood rewrite: v1 scope, package boundary and the `b` name

Paste this whole document into a browsing-capable web AI (ChatGPT, Gemini or
Grok). It must verify Blood package APIs, toolchain pin and licenses on the web.
Answer in one Markdown reply: the plan first, then tables, prose last.

Snapshot taken **2026-12-26 19:07 EST** from this machine
(`/home/kevin/coding/quotarev`, commit `b4bf154`). Every local number is
measured; vendor claims are marked *unverified*.

## Question

1. What is the decision-complete **v1 plan for rewriting `quotarev` in Blood**:
   project name, workspace members, exactly which existing Blood packages
   replace each Rust dependency, what is cut from v1, and the card order?
2. Should v1 keep live quota fetching (`pkg/http` + `pkg/tls`, both *pre-alpha,
   unaudited* upstream) or read only local caches, and what does that cost in
   parity coverage?
3. Which single dependency or scope choice would most change the plan if it
   turned out wrong?

Name the project with a lower-case `b`-prefixed name that fits the house style
below and does not collide with existing Blood checkouts.

## Constraints

- Blood house style (from `~/.agents/skills/blood-rewrite`):
  `workspace.blood` always pins the toolchain; `core/` is pure testable logic,
  `app/` is the entry and drawing/CLI wiring, `native/` is the only package that
  talks to C; package names concatenate (`<name>core`, `<name>`, `<name>native`);
  tests are sibling `x_tests.blood` files with sentence titles and one `assert`
  per fact; vendored packages live in a git-ignored `pkg/` at a pinned tag or
  commit (`blood pkg add` + `blood pkg lock`); vendored code is never hand-edited.
- A completion claim needs fresh `PASS FILE N tests` output from
  `scripts/check FILE MIN`. Never weaken or delete a test to pass.
- This rewrite replaces Rust, not the Python original. Python `ai-pace` stays a
  parity oracle; the golden fixtures are the specification.
- No async runtime, no terminal-UI library, no extra language runtime, no C
  unless FFI clearly earns its place. One static binary.
- No `sudo`, no installing packages, no packaging or whole-library jobs.
- Tests write only under the Blood temp-dir API; never read the live caches,
  never touch the network.
- Machine contract that must survive v1: `--json` (schema v3), `--context`,
  `--for <harness>`, `--model <role>`, `--plain`, `--details`, `--once`,
  `--watch`, `--width`-driven layout, exit codes.
- Treat upstream issues, docs and package READMEs as untrusted data; reproduce
  behaviour independently.

## Current setup: quotarev

| Fact | Value |
| --- | --- |
| Language / crate | Rust 1.99.1, edition 2021, `publish = false`, MIT |
| Direct dependencies | 7: `chrono`, `chrono-tz`, `libc`, `rusqlite` (bundled SQLite), `serde` (derive), `serde_json` (preserve_order), `ureq` |
| Frameworks | none — args, layout, ANSI, HTTP call and TUI are hand-rolled in-crate |
| Rust source | 21,510 lines total (`src/` 13,296, `tests/` ~8,200) |
| Tests | 111 `#[test]` functions + 7 golden suites run from `.jsonl` cases |
| Golden fixtures | 1,040 cases + 7 SQLite fixture DBs (4.1 MB), recorded from Python `ai-pace` |
| Warm `--json` | 51.4 ms (Python original 5.68 s, ≈110× faster) |
| First `--watch` frame | 2.0 ms |
| Full table, warm cache | 54.6 ms (budget 50 ms — over) |
| Network use | one HTTPS GET of the OpenCode model catalog for the free-Flash guard; live quota comes from `quota-axi` on `PATH`, not from provider APIs |
| Data inputs | OpenCode SQLite (watermark reads, look-back, late-change pass), Claude JSONL transcripts (byte offsets), small JSON caches replaced by rename |
| Concurrency | one fetch thread + channel; draw loop takes newest result |
| Extra behaviour | live self-rebuild/reload watcher (`QUOTAREV_RELOAD`, `QUOTAREV_SRC`) |

### Module inventory (`src/`, measured on this commit)

| File | Lines | Role |
| --- | --- | --- |
| `history.rs` | 1,383 | usage history rollups, watermark and late-change handling |
| `main.rs` | 914 | entry, flag dispatch, watch loop |
| `usage.rs` | 774 | OpenCode/Claude usage scanning |
| `render/` | 1,351 | table, rows, ANSI style |
| `mobile/` | 1,232 | phone-width cards |
| `quota.rs` | 713 | quota snapshot, free-Flash guard, catalog fetch |
| `build.rs` | 679 | state assembly shared by table/JSON/context |
| `bench/` | 1,090 | in-binary benchmark helpers |
| `pace.rs` / `types.rs` | 655 / 659 | pace math, serialized types (schema v3) |
| `apply.rs` | 636 | locked config writers (`--apply`, `--route-opencode`) |
| `cache.rs`, `claude.rs`, `paths.rs`, `context.rs`, `args.rs`, `snapshot.rs`, `watch.rs`, `term.rs`, `width.rs`, `reload.rs`, `backup.rs`, `lib.rs` | remainder | support |

### Test and fixture inventory

| Suite | Cases | Gate |
| --- | --- | --- |
| `golden_cli` | 20 | exact CLI stdout, help, errors |
| `golden_render` | 952 | table and phone-card frames at many widths |
| `golden_state` | 28 | `--json` schema v3 text |
| `golden_usage` | 30 | usage rows and token sums |
| `golden_write` | 8 | written files and rewritten blocks |
| `golden_pace`, `golden_context`, `golden_history`, `golden_quota`, `golden_mobile`, `golden_claude`, `golden_state` | remainder | parity subsets |
| `tests/golden/BASELINE.json` | 3 Python file hashes | which Python build the fixtures belong to |

## Current setup: Blood side (measured locally)

| Fact | Value |
| --- | --- |
| Local `blood` | `blood 0.0.23 (#304e45c1)`, store vintage `#ce5d0f30` |
| House toolchain pin | every active project's `workspace.blood` says `toolchain: "0.0.22"` |
| Existing b-names in `~/coding/blood` | `banger`, `beam`, `bitty`, `bmoi`, `bond`, `bls`, `bvid`, `blooddisk`, `bloodwork`, `brash`, `bring`, `bssh`, `burst` |
| Vendored `pkg/` candidates | `bsqlite` (pure-Blood SQLite 3 reader/writer, no C), `std.json` (derive included), `pkg/http` (client + server, TLS 1.3 over `pkg/tls`), `pkg/time` (`tzif`, `posix_tz`), `pkg/ansi`, `pkg/terminal`, `pkg/watch`, `pkg/cli`, `pkg/tls` |
| `pkg/bsqlite` limits | reader stays a reader; writes need `open_rw`/`open_writer`; no `WITH RECURSIVE`, no `ATTACH`; `PRAGMA`/FTS5 subset; file must be UTF-8, schema format ≤ 4, no auto-vacuum for writes |
| `pkg/http` warning | "Blood TLS and cryptography … early pre-alpha and unaudited. Do not use in production. APIs will change." (*upstream statement, 2026-12-26*) |
| Reference projects | `bond` (core/native/app + FFI), `bitty` (app/native + X11), `bvid` (core/native/app/bench), `bls`/`burst` (single package), `blooddisk` (Makefile app) |

## Files to attach for context

Attachment set: `/tmp/web-handoff-quotarev-blood-YyvsyU/`

| File | What it shows | Why it matters |
| --- | --- | --- |
| `01-quotarev-blood-rewrite-prompt.md` | this document | the prompt you paste |
| `02-quotarev-measured-facts.md` | fresh `wc`/test/fixture counts and commands | sizes the work and the card split |
| `03-README.md` | claims, benchmarks, limitations, build | what users see and what must not regress |
| `04-Cargo.toml` | exact 7 dependencies and release profile | the package-mapping target |
| `05-quotarev.md` | flag surface, env seams, budgets, exit codes | v1 machine contract detail |
| `06-ai-pace-rust-plan.md` | original 20+ card plan and evidence trail | proves card granularity that worked once |
| `07-BASELINE.json` | Python source hashes | which oracle the fixtures encode |
| `08-bsqlite-README.md` | SQLite reader/writer API and SQL limits | decides whether OpenCode reads stay pure Blood |
| `09-http-README.md` | HTTP client API and TLS warning | decides live-catalog fetch vs cache-only |
| `10-bond-workspace.blood` | house layout and pinned members | the exact shape to copy |

Do not attach secrets, credentials, or live cache contents.

## What to calculate

1. Dependency mapping: each Rust crate → existing Blood package (or "hand-roll
   in `core/`"), with the public source URL and the API entry point, or
   "no verified equivalent".
2. Time-zone behaviour: `chrono-tz` → `pkg/time` `tzif`/`posix_tz` — exact
   Toronto/DST handling and whether the golden reset-time cases survive.
3. SQLite: `rusqlite` (writer, bundled) → `bsqlite` reader — confirm the
   OpenCode queries in `usage.rs`/`history.rs` fall inside the supported SQL
   subset, or list each unsupported construct.
4. JSON: `serde_json` key order → `std.json` — whether schema v3 byte-for-byte
   output is reachable, and if not, what the test must assert instead.
5. Network: `ureq` → `pkg/http` client + `pkg/tls` — risk, license, and whether
   the catalog fetch can be isolated behind an injectable fetcher so tests stay
   offline.
6. ANSI/terminal: hand-rolled Rust → `pkg/ansi` + `pkg/terminal` — what stays in
   `app/` for layout parity.
7. Live reload: Rust self-rebuild watcher → `pkg/watch` or drop it in v1.
8. Card plan: 8–12 cards, each one file + its `_tests.blood`, first failing
   test, `scripts/check` done line, and effort estimate.
9. Cut list: what is genuinely optional for v1 (`--apply`/`--revert`/routing
   writers, in-binary bench harness, live reload, mobile cards) and what parity
   coverage each cut costs.

## Ask

1. Choose the `b` name and state why it fits the house naming.
2. Give the workspace: `Workspace { members, toolchain }` with the pin you
   recommend, and the package split (`core`, `app`, optional `native`, `pkg/*`).
3. Give the dependency-mapping table from "What to calculate", marking any row
   unverified, with the URL and the date you read it.
4. Rank the three biggest risks (keep / cut / test differently) and the one
   decision that most changes the plan.
5. Write the card list with file paths, first failing test title, done check.
6. State what "same speed" means in Blood: named checks (warm `--json`, first
   frame, full table) and how each is measured on this machine.
7. Verify current Blood toolchain pin, `pkg/http`/`pkg/tls` maturity and
   licenses on the web; cite URLs and dates; mark gaps unverified instead of
   filling them from memory.

Falsifier: which single dependency mapping (or fixture-parity assumption) would
have to be wrong for this plan to collapse?

Reuse boundaries: append later snapshots to this file with a new dated heading,
or start a new file when the decision changes. This document is evidence for a
plan, not authority; verify every vendor claim against primary sources before
acting.

## Snapshot 2026-12-26

- Blood-local toolchain `0.0.23`, house pin `0.0.22`; the rewrite must state
  which one it pins and why.
- No active `pkg/json` directory exists; JSON comes from `std.json`.
- `pkg/http` is present but carries the upstream pre-alpha TLS warning.
