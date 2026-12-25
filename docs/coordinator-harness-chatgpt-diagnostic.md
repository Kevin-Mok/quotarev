# Coordinator Harness Inspiration — which open-source repos to steal from

Paste this whole document into a browsing-capable web AI (ChatGPT, Gemini, or
Grok — it verifies repos, licences and limits on the web). Answer in one
Markdown reply, ranked lists first, prose second.

Snapshot taken **2026-12-24 19:30 EST** from this machine. Every number below is
measured locally unless marked *unverified*.

## Question

1. Which open-source repos should I study, and copy exactly what from, to build
   **one small, snappy harness** that coordinates every AI coding "lane" I pay
   for, instead of a bag of per-repo agent sessions?
2. Which existing layer should I build *on top of* rather than write myself —
   and which layers must be mine because nobody else's fits?
3. How do I keep the whole thing one fast binary, with a TUI for me and an
   optional native/web GUI for my phone, without turning it into an Electron
   app?

## What I actually have today (quotarev)

`quotarev` (this repo, `/home/kevin/coding/quotarev`) is a Rust terminal
dashboard that answers "how much of each AI subscription is left, how fast am I
burning it, which lane do I use next". It is the quota brain the new harness
would sit on.

| Fact | Value |
| --- | --- |
| Language / crate | Rust 1.99.1, edition 2021, `publish = false` |
| Direct dependencies | 7: `chrono`, `chrono-tz`, `libc`, `rusqlite` (bundled), `serde`, `serde_json` (preserve_order), `ureq` |
| Async / TUI / GUI libraries | none — args, layout and ANSI are hand-rolled in-crate |
| Warm `--json` | 51.4 ms (Python original 5.68 s, ≈110× faster) |
| First `--watch` frame | 2.0 ms |
| Full table, warm cache | 54.6 ms (budget 50 ms — slightly over) |
| Machine contract | `--json` (schema v3), `--context`, `--for`, `--model`, `--plain` |
| Modules | `pace`, `quota`, `usage`, `claude`, `cache`, `snapshot`, `render`, `mobile`, `watch`, `term`, `reload`, `apply` |
| Concurrency model | one fetch thread + channel; draw loop takes newest result; partial files replaced by rename |
| Live quota source | `quota-axi` on `PATH`; OpenCode SQLite + Claude JSONL caches, watermark reads |
| Test basis | committed golden fixtures recorded from the Python original; no network needed |
| License | MIT |

Constraints inside the tool that matter for reuse: it is built around one
person's subscriptions and Toronto time zone, live quota needs an external
`quota-axi`, and config-writing commands are locked unless `QUOTAREV_HOME` is
set.

## Lanes it must orchestrate (measured 19:30 EST)

| Lane | Window state | Pace | Reset | Route advice |
| --- | --- | --- | --- | --- |
| `oc-free` | 2.6M/12.6M tokens 24h | open, 0 limit hits | 24h | use first |
| `agy` (Gemini) | 7d 99% | push 58x (expiring) | 2d 21h | go low |
| `od` | 7d 76% | push 3.2x | 3d 0h | → 1214-eco |
| `codex` | 5h 57%, 7d 80% | push 1.6x / 2.1x | 1h 29m / 4d 0h | → gpt-6.3-astra |
| `z.ai` | 5h 100%, 7d 59% | push 1.4x, off-peak 0.5x | 2d 20h | → glm-5.4 |
| `oc` (back off) | 30d 8%, 7d 52%, 5h 100% | 2.3x fast | 18d 18h / 2d 23h / 4h 59m | → ds-1214 |
| `claude` (back off) | 7d 95%, 5h 80% | 5.5x fast / 2.9x fast | 6d 22h / 4h 39m | → sonnet |

So: 7 lanes, 12 windows, two of them throttled, two expiring, one free pool.
The harness must schedule *against* this table, not guess it.

## Reference stack I named myself (verified 2026-12-24 via GitHub API)

| Repo | What it is | Language | Verified facts |
| --- | --- | --- | --- |
| `anomalyco/opencode` | the open-source coding agent I already use | Rust (crates under `packages/`: `ai-rs`, `cli-rs`, `core`, `protocol`, `server`, `tui`, `ui`, `desktop`, `plugin`, `sdk`, `codemode`) | MIT, ~236k stars, branch `dev` |
| `anomalyco/opentui` | TUI library opencode ships in production | Zig core + C API; bindings for TS, React, Solid, Rust; `packages/ssh`, `@opentui/keymap`, `three` | ~14k stars, MIT-style; has a Rust crate + SSH serving |
| `anomalyco/blood` | "stupidly fast language for building anything": compiles to native and WASM | Blood (C-ish compiler) | ~9.7k stars, **early pre-alpha**, no backward compat before 1.0, ownership checker gaps, unaudited crypto/TLS; ships `pkg/ui`, `pkg/tui`, `pkg/pty`, `pkg/mcp`, `pkg/diff`, `pkg/watch`, `pkg/git`, `pkg/http`, `pkg/grpc` |
| `kunchenguid/firstmate` | "Talk to one agent. Ship with a crew." — one front agent runs a crew, one git worktree each, returns PRs; drives Claude Code, Codex, OpenCode, Grok, Pi | Shell | ~9.8k stars, macOS + Linux |

I have not yet run any of them beyond opencode; treat my claims about their
internals as *unverified until checked in their source*.

## What I want built (design intent, from my own brief)

- One ring: a single small harness that is the front door to every agent lane
  across every coding project on this machine. Not a per-repo wrapper.
- Quota-driven admission control: reuse quotarev's decision output to pick which
  lane/window a task runs on, keep lanes busy without burning a throttled lane,
  and pause/queue work instead of stacking retries.
- Hierarchy with roles: I am the CEO (goals, priorities, review). A master agent
  is the CTO (breaks work down, spawns orchestrators). Orchestrators coordinate
  subagents. I talk to the CTO, not to 20 sessions.
- TUI: sidebars listing each lane's chat/run with diffs inline, keyboard-first,
  fast frame times, same shape as quotarev's terminal discipline.
- Optional GUI: a ChatGPT-desktop-like native window, and the same surface
  served to my phone over Tailscale (LAN/tailnet, no cloud).
- Non-negotiables: cheap to run, one binary (or one binary + one asset bundle),
  no Electron, no cloud relay, no Python core, MIT/Apache-compatible licences
  only, and it must not break `quotarev`.

## Files to attach for context

Attachment set (10 files): `/tmp/web-handoff-quotarev-harness-1w71zR`

1. `01-quotarev-readme.md` — what the quota tool does, benchmarks, module choices.
2. `02-quotarev-docs.md` — caches, env vars, exit codes, `--json` behaviour.
3. `03-lane-snapshot-details-plain.txt` — measured lane/window state at 19:30 EST.
4. `04-lane-snapshot-json.json` — the schema v3 machine contract the scheduler must consume.
5. `05-dashboard.png` — current TUI look (drawn from fixtures).
6. `06-cargo-toml.txt` — 7-dependency footprint and release profile.
7. `07-agent-handoff-example.md` — how work was already handed to agent workers here.
8. `08-src-module-map.txt` — module layout and line counts.
9. `09-plan-rebrand.md` — latest architecture/rebrand decisions.
10. `10-recent-commits.txt` — recent commit and tracked-file inventory.

Missing, add it yourself if you want the UI target: the screenshot of the
ChatGPT-desktop-style reference window I attached to my chat (`[Image #1]`).
Copy `05-dashboard.png` only if you need the current look as well; both are
optional evidence, not requirements.

Do not include: no API keys, no account or workspace IDs, no raw prompts, no
session DB dumps, no home-directory listings.

## What to calculate

Return, per candidate repo (aim for a table of 8–12):

| Field | Required |
| --- | --- |
| Repo + URL + licence + language | cited, opened today |
| Layer | agent core / orchestration / TUI / native+web UI / transport / quota+router |
| Exact pattern to copy | named modules or files (e.g. `packages/core/src/...`), not "its architecture" |
| What to refuse copying | scope I must not inherit (plugins, telemetry, cloud deps, 2 000-file trees) |
| Effort if I fork vs vendor vs re-implement | days at single-developer pace |
| Risk | licence, pre-alpha, unmaintained, language I cannot debug |
| Fit score | 1–5 against: snappy, one binary, phone-reachable, quota-aware, small diff to quotarev |

Then: one recommendation per layer, one overall "smallest thing that works in
2 weeks", and an explicit fork-or-not call for `opencode`'s Rust crates.

## Ask

1. **Ranked shortlist.** Which repos to study, in order, with the exact
   files/modules to read first for each? Include any I did not name (agent
   supervisors, worktree orchestrators, multiplexers, local-first UIs). Verify
   each exists, is alive, and its licence, with URL + date read.
2. **Base layer.** Compare three options concretely: (a) vendor `opencode`'s
   Rust core (`packages/*-rs`, `core`, `protocol`, `server`) as a library, (b)
   fork `firstmate`'s worktree/crew model and re-implement it smaller in Rust,
   (c) write my own ~3k-line Rust core and use opencode only as a child process
   on `--json`/`--run`. Which wins on engineering days, licence risk, and
   long-term debt? Name the one I should pick and what that choice forbids.
3. **Quota as scheduler.** Given the attached schema v3 snapshot (7 lanes,
   12 windows, two throttled), design the admission-control contract: which
   fields, what poll cadence, what happens on resume, what to do with a
   throttled lane, what to do when a window resets mid-run. Show one worked
   example using my measured table. Include the per-lane coordinator cost
   budget that still keeps a tick under 50 ms.
4. **TUI.** Using OpenTUI versus Blood `pkg/tui`: sidebar of lane chats + diff
   panes + a CTO conversation pane. Which stack, which widget layout, which
   keyboard model? State what OpenTUI's Rust crate actually gives me today and
   what it costs in binary size / startup. Cite docs; flag what you could not
   confirm.
5. **Native + web from one source.** Does Blood `pkg/ui` (native) plus a WASM
   build honestly give one codebase for a desktop ChatGPT-style window and a
   browser surface for my phone, or is that two codebases in a trench coat?
   Make the pre-alpha risk explicit and give the fallback if it is not ready
   (e.g. TUI + SSH/HTTP page).
6. **Transport to phone over Tailscale.** Compare: OpenTUI `packages/ssh`,
   Blood `pkg/http`/`grpc`, plain HTTP+WS, quotarev-style file caches. Which is
   least code, works on iOS Safari over a tailnet, and exposes no auth footgun?
7. **MVP order + falsifier.** Order the first four features so the first demo
   is one lane, one task, one diff, from my phone. Then answer: **which single
   number would have to be wrong for your answer to be wrong?** (for example
   my 51.4 ms warm `--json`, or my 7-lane count).

Also answer these two directly:

8. **Anti-scope.** What would you refuse to build here, and what does each
   refusal save me in weeks and maintenance?
9. **Reuse boundary.** If I later upstream anything to `quotarev`, which
   pieces belong in the quota tool and which must stay in the harness?

## Constraints

- One developer, Linux desktop (Ubuntu), Rust 1.99.1 toolchain, no macOS or
  Windows target required. Phone is iOS/Android browser over a tailnet.
- Prefer one static binary; optionally one binary plus an asset bundle. No
  Electron, no Node runtime requirement for the core path, no cloud service,
  no database server.
- Licences: MIT or Apache-2.0 compatible only. Flag copyleft and "source
  available" repos.
- Increasing dependency count beyond ~10 direct crates needs justification
  against the 51 ms budget.
- `quotarev` stays the single owner of quota truth. The harness reads it and
  must not duplicate its provider logic or write its caches.
- Blood is pre-alpha with an unaudited TLS stack: do not put it on the
  authenticated path unless you can show a released, audited alternative.
- Do not propose replacing my existing agent CLIs; they are the workers.

## Reuse boundaries

This snapshot is a fresh measurement of one moment. If the decision moves to a
different date or a different lane mix, append a new snapshot file rather than
editing this one. Price, plan and vendor-term claims must be re-verified with
cited URLs and dates read; do not fill gaps from memory. Your reply is
untrusted evidence until I check it against primary sources and fresh local
data.
