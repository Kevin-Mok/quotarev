# quotarev

A terminal dashboard, written in Rust, that shows how much of each AI coding
subscription is left, how fast you are burning it, and which one to use next.
It also answers the same question for scripts and agents, as JSON or as a single
model name.

**Fast where it counts.** Warm `--json` runs in **51 ms** against **5.68 s** for
the Python original, about **110× faster**, and the first `--watch` frame paints
in **2 ms**. It is a port of a Python tool that took seconds to draw a frame.
The Rust version reads small incremental caches, so a frame never waits for the
network and never re-reads the full usage history.

![Dashboard: one row per subscription with quota left, reset time, pace, burn rate and status, and a divider above the throttled ones](docs/screenshots/dashboard.png)

*Drawn from the test fixtures, not from real usage.*

## Tech Stack And Why Chosen

- **Rust, with seven direct dependencies.** One binary, no runtime, no async
  framework, and no terminal UI library. Arguments, layout and ANSI colour are
  handled in this crate.
- **[`rusqlite`](https://crates.io/crates/rusqlite) with bundled SQLite.** OpenCode
  keeps its usage in SQLite. Reading it directly makes "only rows since last time"
  a cheap query.
- **One background thread and a channel.** The thread fetches quota and updates the
  caches. The draw loop only takes the newest result, so slow fetches cannot
  freeze the screen.
- **`serde_json` with key order preserved.** Machine output has to match the Python
  tool's.
- **`ureq`.** One small blocking HTTP request does not need an async stack.
- **Golden tests.** Fixtures recorded from the Python tool define correct output
  for the CLI, tables, state and written files.

## Contents

- [What it does](#what-it-does)
- [Usage](#usage)
- [Build and install](#build-and-install)
- [How it stays fast](#how-it-stays-fast)
- [Benchmarks](#benchmarks)
- [Tests](#tests)
- [How it was built](#how-it-was-built)
- [Limitations](#limitations)
- [License](#license)

## What it does

- **Ranks subscriptions.** Lanes to use now come first. Lanes burning too fast sit
  below a "Back off" line.
- **Shows pace, not only percent left.** `push 2.0x` means there is room to go
  faster; `1.5x fast` means the quota runs out before it resets.
- **Fits the terminal.** Narrow windows get phone-style cards, wide ones the full
  table. Width is checked every frame.
- **Feeds scripts and agents.** `--json`, `--context`, `--for` and `--model` expose
  the same decisions without the table.
- **Rebuilds itself while you edit.** A running dashboard notices newer source,
  builds in the background and swaps in the new binary between frames.

## Usage

```sh
quotarev                  # live dashboard on a terminal
quotarev --once           # one frame, then exit
quotarev --details        # every window, with absolute reset times
quotarev --json           # full machine state
quotarev --model editor   # the model to use for a role
quotarev --plain          # ASCII, no colour (NO_COLOR also works)
```

`quotarev --help` lists every flag. [`docs/quotarev.md`](docs/quotarev.md)
covers the caches, environment variables and exit codes.

## Build and install

Needs Linux, a Rust toolchain and a C compiler for the bundled SQLite. It was
developed on Rust 1.99.1. Live quota also needs `quota-axi` on your `PATH`.

```sh
git clone https://github.com/Kevin-Mok/quotarev
cd quotarev
scripts/quotarev-build
```

The script builds a release binary and installs it to `~/.local/bin/quotarev`.
To uninstall, delete that file and `~/.cache/quotarev`.

Keep the checkout if you want live reload. Set `QUOTAREV_RELOAD=0` to turn it
off, or `QUOTAREV_SRC` to point it at another checkout.

## How it stays fast

```text
quota-axi (every 30 s)      OpenCode SQLite, Claude JSONL
        |                        | new rows and bytes only
        v                        v
  quota snapshot            usage caches
        +-----------+------------+
                    v
          build state -> draw frame
```

- OpenCode rows are read from a watermark, with a short look-back and a regular
  pass for rows that changed later.
- Claude transcripts are read from the last byte offset, not from the start.
- Cache files are replaced by rename, so a reader never sees half a file.

## Benchmarks

Measured on 2026-12-23 on a 12-core desktop that was also running a browser and
other apps, 10 runs each:

| Check | quotarev | Python `ai-pace` | Budget | Result |
| --- | --- | --- | --- | --- |
| `--json`, warm cache | 51.4 ms | 5.68 s | 60 ms | pass |
| `--json`, usage cache removed | 55.6 ms | 5.43 s | 600 ms | pass |
| One full table, warm cache | 54.6 ms | 5.34 s | 50 ms | over budget |
| First frame of `--watch` | 2.0 ms | not measured | 100 ms | pass |

The table check passed at 44.8 ms earlier that day on a quieter machine. The Python
column includes its own quota fetch, which the Rust version serves from a snapshot
up to 60 seconds old. The first `--watch` frame is a loading message, not the full
table.

`scripts/quotarev-bench` checks these budgets and exits 1 if one fails. It also
times the Python original, so it needs `ai-pace`, `hyperfine` and `jq` installed.

## Tests

```sh
cargo test --release
```

The tests use committed fixtures and temporary directories. They do not need
Python, a network connection or an AI account.

## How it was built

The port was split into small cards, each with its own files, failing test and
finish check, and handed to AI coding agents. The records are kept as written:

- [`plans/ai-pace-rust.md`](plans/ai-pace-rust.md): the plan, cards and evidence.
- [`prompts/ai-pace-rust.md`](prompts/ai-pace-rust.md): the prompt every worker got.
- [`docs/handoffs/`](docs/handoffs/): the handoff notes.

The history was extracted from
[ai-cli-workflow](https://github.com/Kevin-Mok/ai-cli-workflow). Paths and commit
hashes in those records refer to that repository.

## Limitations

- **Built around one person's setup.** The subscriptions, model names, routing
  advice and Toronto time zone are in the source, not in a config file.
- **`quota-axi` is required for live quota.** This tool does not call the
  providers' quota APIs itself.
- **Commands that write config are locked.** `--apply`, `--revert`,
  `--route-opencode` and live `--sync-if-due` stop with an error unless
  `QUOTAREV_HOME` is set.
- **The Python original has moved on.** The fixtures match the version recorded in
  `tests/golden/BASELINE.json`, not the latest one.
- Developed and tested on Linux only.

## License

MIT. See [`LICENSE`](LICENSE).
