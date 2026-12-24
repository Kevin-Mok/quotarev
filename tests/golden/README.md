# Golden fixtures for ai-pace-rust

`gen.py` builds every read-path golden file from the Python spec (`dot_local/bin/executable_ai-pace`,
`ai_pace_benchmark.py`, `ai_pace_history.py`) and the lane test helpers in `tests/test_ai_pace_lanes.py`.
Those files live in the dotfiles checkout named by `AI_PACE_PY_ROOT` (default `~/linux-config`).

```sh
python3 tests/golden/gen.py --write   # regenerate after an intended Python change
python3 tests/golden/gen.py --check   # default: verify the committed files
```

`--check` regenerates in memory and compares:

- exit 0: every file matches.
- exit 1: a golden file is missing, stale or unexpected; the changed names are listed.
- exit 2: `BASELINE.json` is missing, or a Python source hash differs from `BASELINE.json`.
  Re-run `--write`, review the diff, and commit `BASELINE.json` with the refreshed fixtures.

## Files

| File | Contents |
| --- | --- |
| `BASELINE.json` | `{"python": {path: sha256}, "generated": <iso>}` for the three Python sources. |
| `width_table.bin` | 196,608 bytes; byte `cp` is Python `dwidth(chr(cp))`, 255 for surrogates. |
| `state_cases.jsonl` | 28 states: four quota payloads crossed with six databases and the Claude project tree. |
| `render_cases.jsonl` | Every state crossed with `render`, `render_wide` and `render_mobile`. |
| `usage_cases.jsonl` | Loader outputs per fixture. |
| `watch_cases.jsonl` | Two `watch_dashboard` frames per state. |
| `cli_cases.jsonl` | Subprocess runs of the Python script, one per flag combination. |
| `fixtures/*.db` | SQLite fixture databases (`session_message`: `id`, `time_created`, `time_updated`, `data`). |
| `fixtures/claude-projects/` | Two Claude transcript JSONL files for `load_claude_usage`. |

All JSONL lines are one object, UTF-8, `sort_keys=True`, `ensure_ascii=False`.

## Schemas

`state_cases.jsonl` fields: `id, at, at_case, quota_kind, quota, free_flash, inputs, state,
context, for_harness, helpers`.

- `at` uses a Toronto offset and covers Tuesday 14:00, Tuesday 22:30, Saturday 11:00 and both
  2026 DST boundaries (`2026-03-08T01:30:00-05:00`, `2026-11-01T01:30:00-04:00`).
- `quota` is `quota_with_cursor()`, `throttled_quota(now)`, `benchmark_quota(now)` or
  `benchmark_quota(now, five_hour=100, monthly=100)`; `quota_kind` names it.
- `free_flash` is the `free_flash_guard` result with an injected zero-cost catalog fetcher and
  `read_only=True`.
- `inputs` holds `load_claude_usage`, `load_opencode_workload`, `load_go_flash_spend` and
  `load_opendesign_spend` output.
- `helpers` holds `human_duration` for 0, 59, 60, 3599, 3600, 86399, 86400, 90061, 604801 and
  -5 seconds; `at_local`; `window_metric` entries per lane window with the `window_metric`,
  `reset_display` and `early_burn_multiple` results; `go_flash_burn_multiple` and
  `claude_local_pace` over the fixture events; `is_zai_peak(local)`; and
  `free_pool_summary`, `free_track_line`, `free_table_pace` and `free_pool_line` on the free
  Flash pool.

`render_cases.jsonl` fields: `id, state, kind, plain, color, details, debug, width, expected`.
`state` is the **id** of the matching `state_cases.jsonl` record, not a copy of the state, so the
state body is stored once. `kind` is `render`, `wide` or `mobile`:

- `render`: widths 120, 100, 80.
- `wide`: widths `null`, 120, 100, 80.
- `mobile`: width 44.
- `plain`/`color` are `(true, false)` and `(false, true)`; `details` and `debug` toggle for
  `render` (they stay false for `wide` and `mobile`).

`usage_cases.jsonl` fields: `id, loader, now, db, expected`. `db` is the path the loader read,
relative to this directory (`fixtures/rolling.db`, `fixtures/claude-projects`, or a deliberately
missing path).

`watch_cases.jsonl` fields: `id, state, interval, frames`. `state` is again a state id. Each
frame is the padded body (`COLUMNS=120`, `LINES=24`) with the alt-screen and cursor sequences
removed; two frames are captured, and the second `sleep` raises `StopIteration`.

`cli_cases.jsonl` fields: `id, argv, env, stdout, stderr, exit`. The script runs with `HOME`
pointed at a temp tree, a fake `quota-axi` first on `PATH`, and the fixture databases through
the `AI_PACE_*` variables. Environment paths are recorded as templates: `<root>` is the case's
`HOME`, and database, Claude and Codex paths are relative to the fixture tree the script
starts in. Absolute temp paths never appear in the golden output.

## Rules

- Never read or write live state: fixture databases, the free-Flash cache and every CLI run use
  throwaway temp trees.
- Fixture `.db` files are compared by schema and rows, not raw bytes, because SQLite headers are
  not byte-stable across rebuilds.
- Python helpers missing from `tests/test_ai_pace_lanes.py` fail `gen.py` with
  `gen.py: tests/test_ai_pace_lanes.py lacks helper <name>; update gen.py`.
