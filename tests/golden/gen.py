#!/usr/bin/env python3
"""Golden-fixture generator for ai-pace-rust.

Regenerates every read-path fixture from the Python ai-pace sources:

    python3 ai-pace-rust/tests/golden/gen.py --write
    python3 ai-pace-rust/tests/golden/gen.py --check

--write rewrites the fixtures here. --check regenerates them in memory and
compares to the committed files: it exits 2 when BASELINE.json is missing or the
Python sources changed since the fixtures were written, and 1 when any golden
file differs.

Nothing reads or writes ~/.cache/ai-pace*: fixture databases, free-Flash cache
and CLI runs all use throwaway temp trees. The CLI fixtures record environment
values with the placeholders <tmp> (the fixture tree) and <root> (each case's
HOME); see README.md.
"""

import argparse
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

GOLDEN = Path(__file__).resolve().parent
CRATE = GOLDEN.parents[1]
# The Python original lives in the dotfiles checkout, not in this repo.
ROOT = Path(os.environ.get("AI_PACE_PY_ROOT", Path.home() / "linux-config"))
SPEC = ROOT / "dot_local/bin/executable_ai-pace"
PYTHON_SOURCES = (
    "dot_local/bin/executable_ai-pace",
    "dot_local/bin/ai_pace_benchmark.py",
    "dot_local/bin/ai_pace_history.py",
)
HELPERS_FILE = "tests/test_ai_pace_lanes.py"
WIDTH_TABLE_BYTES = 0x30000
SURROGATE = range(0xD800, 0xE000)
TORONTO = ZoneInfo("America/Toronto")
FIXTURE_NOW = datetime(2026, 12, 15, 14, 0, tzinfo=TORONTO)


def _load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(name, loader)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    loader.exec_module(module)
    return module


def _helper(module, name):
    value = getattr(module, name, None)
    if value is None:
        raise SystemExit(
            "gen.py: %s lacks helper %s; update gen.py" % (HELPERS_FILE, name))
    return value


def boot():
    """Import the Python spec and its test helpers by file path."""
    sys.path.insert(0, str(ROOT / "dot_local/bin"))
    mod = _load("ai_pace_spec", SPEC)
    lanes = _load("ai_pace_lanes_test", ROOT / HELPERS_FILE)
    for name in ("quota_with_cursor", "throttled_quota", "benchmark_quota",
                 "message_row"):
        _helper(lanes, name)
    return mod, lanes


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 16), b""):
            digest.update(chunk)
    return digest.hexdigest()


def baseline():
    """Python source hashes plus a stable generation stamp."""
    generated = None
    if BASELINE.exists():
        try:
            generated = json.loads(BASELINE.read_text()).get("generated")
        except (OSError, ValueError):
            generated = None
    return {
        "python": {path: sha256(ROOT / path) for path in PYTHON_SOURCES},
        "generated": generated or datetime.now(timezone.utc).isoformat(),
    }


BASELINE = GOLDEN / "BASELINE.json"


# ---------------------------------------------------------------- fixtures


def _row(created_ms, data, updated_ms=None, row_id=None):
    data_text = data if isinstance(data, str) else json.dumps(data)
    return {
        "id": row_id or "row-%012d" % created_ms,
        "created": int(created_ms),
        "updated": int(created_ms if updated_ms is None else updated_ms),
        "data": data_text,
    }


def _free_error_row(created_ms, retry_ms, row_id):
    data = {
        "model": {"providerID": "opencode", "id": "deepseek-v4.1-flash-free"},
        "error": {"message": "Free usage limit reached", "retryAfterMs": retry_ms},
    }
    return _row(created_ms, data, row_id=row_id)


def _free_step_row(created_ms, tokens, row_id, finish="stop"):
    data = {
        "model": {"providerID": "opencode", "id": "deepseek-v4.1-flash-free"},
        "tokens": {"input": tokens, "output": 0, "reasoning": 0,
                   "cache": {"read": 0, "write": 0}},
        "cost": 0,
        "finish": finish,
    }
    return _row(created_ms, data, row_id=row_id)


def _write_db(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        path.unlink()
    db = sqlite3.connect(path)
    try:
        db.execute("CREATE TABLE session_message ("
                   "id TEXT, time_created INTEGER, time_updated INTEGER,"
                   " data TEXT)")
        for row in rows:
            db.execute("INSERT INTO session_message VALUES (?, ?, ?, ?)",
                       (row["id"], row["created"], row["updated"], row["data"]))
        db.commit()
    finally:
        db.close()


def fixture_rows(lanes, mod):
    """Rows for every opencode.db fixture, keyed by fixture name."""
    now = FIXTURE_NOW.timestamp()
    go_flash = mod.GO_FLASH
    opendesign_eco = mod.OPENDESIGN_ECO
    kimi = mod.KIMI_MODEL
    rolling = []
    for hours, inp, out in ((0.25, 1200, 150), (1.0, 4000, 500),
                            (2.5, 2200, 300), (4.0, 9000, 1100),
                            (5.5, 3000, 400)):
        created, data = lanes.message_row(now, go_flash, input_tokens=inp,
                                          output_tokens=out, age_hours=hours)
        updated = created + int(3 * 60000) if hours < 0.5 else created
        rolling.append(_row(created, data, updated_ms=updated))
    opendesign = []
    for hours, inp, out, cost in ((1.0, 1000, 200, 0.02),
                                  (30.0, 5000, 900, 0.0),
                                  (100.0, 800, 100, 0.004)):
        created, data = lanes.message_row(now, opendesign_eco,
                                          input_tokens=inp, output_tokens=out,
                                          age_hours=hours)
        obj = json.loads(data)
        obj["cost"] = cost
        opendesign.append(_row(created, obj))
    kimi_rows = []
    for hours, inp, out in ((2.0, 10000, 4000), (50.0, 20000, 9000),
                            (400.0, 5000, 1000)):
        created, data = lanes.message_row(now, kimi, input_tokens=inp,
                                          output_tokens=out, age_hours=hours)
        kimi_rows.append(_row(created, data))
    free_limit = [
        _free_step_row(int((now - 5 * 3600) * 1000), 1000, "free-s1"),
        _free_step_row(int((now - 4 * 3600) * 1000), 2000, "free-s2"),
        _free_error_row(int((now - 3.5 * 3600) * 1000), 86400000, "free-e1"),
        _free_step_row(int((now - 10 * 60) * 1000), 500, "free-s3"),
        _free_step_row(int((now - 20 * 60) * 1000), 700, "free-s4",
                       finish="error"),
        _free_error_row(int((now - 30 * 60) * 1000), 1800000, "free-e2"),
    ]
    malformed = [
        _row(int((now - 3600) * 1000), "{not json", row_id="bad-json"),
        _row(int((now - 2 * 3600) * 1000),
             '{"model": {"providerID": "opencode-go", "id": "deepseek-v4.1-flash"},'
             ' "tokens": "not-a-dict"}', row_id="bad-tokens"),
        _row(int((now - 3 * 3600) * 1000),
             '{"model": {"providerID": "opencode-go", "id": "deepseek-v4.1-flash"},'
             ' "tokens": {"input": 100, "output": 20}}', row_id="no-cache"),
    ]
    return {
        "empty": [],
        "rolling": rolling,
        "opendesign": opendesign,
        "kimi": kimi_rows,
        "free-limit": free_limit,
        "malformed": malformed,
    }


CLAUDE_TRANSCRIPT_ONE = "project/one.jsonl"
CLAUDE_TRANSCRIPT_TWO = "project/two.jsonl"


def claude_rows(mod):
    def stamp(delta_seconds):
        return mod._iso_ts(FIXTURE_NOW.timestamp() - delta_seconds)

    rows_one = [
        {"type": "assistant", "timestamp": stamp(5 * 3600),
         "message": {"id": "c-1", "model": "claude-sonnet-5-5",
                     "usage": {"input_tokens": 12000, "output_tokens": 3000,
                               "cache_read_input_tokens": 40000,
                               "cache_creation_input_tokens": 2000}}},
        {"type": "assistant", "timestamp": stamp(2 * 3600),
         "message": {"id": "c-2", "model": "claude-opus-5-5",
                     "usage": {"input_tokens": 4000, "output_tokens": 1200,
                               "cache_read_input_tokens": 9000,
                               "cache_creation_input_tokens": 0}}},
        {"type": "user", "timestamp": stamp(3600)},
        # Duplicate message id: load_claude_usage must skip the second copy.
        {"type": "assistant", "timestamp": stamp(1800),
         "message": {"id": "c-1", "model": "claude-sonnet-5-5",
                     "usage": {"input_tokens": 12000, "output_tokens": 3000,
                               "cache_read_input_tokens": 40000,
                               "cache_creation_input_tokens": 2000}}},
    ]
    rows_two = [
        {"type": "assistant", "timestamp": stamp(20 * 3600),
         "message": {"id": "c-3", "model": "claude-haiku-5-5",
                     "usage": {"input_tokens": 3000, "output_tokens": 800,
                               "cache_read_input_tokens": 0,
                               "cache_creation_input_tokens": 0}}},
        {"type": "assistant", "timestamp": stamp(600),
         "message": {"id": "c-4", "model": "<synthetic>",
                     "usage": {"input_tokens": 999, "output_tokens": 999}}},
        {"type": "assistant", "timestamp": "not-a-timestamp",
         "message": {"id": "c-5", "model": "claude-sonnet-5-5",
                     "usage": {"input_tokens": 10, "output_tokens": 10}}},
        {"type": "assistant", "timestamp": stamp(300),
         "message": {"id": "c-6", "model": "claude-sonnet-5-5"}},
    ]
    return {CLAUDE_TRANSCRIPT_ONE: rows_one, CLAUDE_TRANSCRIPT_TWO: rows_two}


CODEX_CONFIG_TEXT = 'model = "gpt-5.5-codex"\n'


def build_fixtures(tmp, mod, lanes):
    """Write fixtures under tmp/fixtures; return db map and Claude root."""
    fixtures = tmp / "fixtures"
    dbs = {}
    for name, rows in fixture_rows(lanes, mod).items():
        path = fixtures / (name + ".db")
        _write_db(path, rows)
        dbs[name] = path
    claude = fixtures / "claude-projects"
    for rel, records in claude_rows(mod).items():
        path = claude / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("w") as fh:
            for record in records:
                fh.write(json.dumps(record, sort_keys=True) + "\n")
    (tmp / "codex-config.toml").write_text(CODEX_CONFIG_TEXT)
    return dbs, claude


# ---------------------------------------------------------------- widths


def width_table(mod):
    table = bytearray(WIDTH_TABLE_BYTES)
    for cp in range(WIDTH_TABLE_BYTES):
        if cp in SURROGATE:
            table[cp] = 255
            continue
        table[cp] = mod.dwidth(chr(cp))
    return bytes(table)


# ---------------------------------------------------------------- cases


AT_CASES = [
    ("tue-1400", "2026-12-15T14:00:00-05:00"),
    ("tue-2230", "2026-12-15T22:30:00-05:00"),
    ("sat-1100", "2026-12-12T11:00:00-05:00"),
    ("dst-spring", "2026-03-08T01:30:00-05:00"),
    ("dst-fall", "2026-11-01T01:30:00-04:00"),
]
QUOTAS = ("cursor", "throttled", "benchmark", "benchmark-100")
SOURCES = ("empty", "rolling", "opendesign", "kimi", "free-limit",
           "malformed", "claude")
HARNESSES = ("opencode", "claude", "codex", "firstmate", "fish", "generic")
HELPER_DURATIONS = [0, 59, 60, 3599, 3600, 86399, 86400, 90061, 604801, -5]
CATALOG = {"data": [{
    "id": "deepseek-v4.1-flash-free",
    "limit": {"context": 200000, "output": 8192},
    "cost": {"text": {"input": {"price": 0, "cache": {"read": 0}},
                      "output": {"price": 0}},
             "cache": {"read": 0, "write": 0}},
}]}


def _quota_payload(lanes, kind, now):
    if kind == "cursor":
        return lanes.quota_with_cursor()
    if kind == "throttled":
        return lanes.throttled_quota(now)
    if kind == "benchmark":
        return lanes.benchmark_quota(now)
    return lanes.benchmark_quota(now, five_hour=100, monthly=100)


def _rel(path, tmp):
    """Fixture paths stay relative so golden files are machine-independent."""
    return os.path.relpath(str(path), str(tmp))


def _set_case_env(tmp, db, claude):
    os.environ["AI_PACE_OPENCODE_DB"] = _rel(db, tmp)
    os.environ["AI_PACE_CLAUDE_PROJECTS"] = _rel(claude, tmp)
    os.environ["AI_PACE_CODEX_CONFIG"] = _rel(tmp / "codex-config.toml", tmp)
    os.environ.pop("AI_PACE_FREE_FLASH", None)
    os.environ.pop("NO_COLOR", None)


def _loader_inputs(mod, now):
    return {
        "claude": mod.load_claude_usage(now),
        "opencode": mod.load_opencode_workload(now),
        "go_flash": mod.load_go_flash_spend(now),
        "opendesign": mod.load_opendesign_spend(now),
    }


def _lane_windows(mod, quota, now):
    """Mirror build's LANES extraction: (pid, window id, raw window, metric)."""
    entries = []
    for pid, _name, unit, spec in mod.LANES:
        if pid == "opendesign":
            continue
        prov = next((p for p in quota.get("providers", [])
                     if p.get("provider") == pid), None)
        if not prov:
            continue
        for win in prov.get("windows", []):
            wid = win.get("id")
            if pid == "agy" and isinstance(wid, str) and wid.startswith("model:"):
                label, pool = win.get("label") or wid[len("model:"):], None
            elif wid in spec:
                label, pool = spec[wid]
            else:
                continue
            metric = mod.window_metric(win, label, pool, unit, now)
            if metric:
                entries.append((pid, wid, win, metric))
    return entries


def _helpers(mod, state, quota, now, local, inputs):
    window_entries = []
    go_entries = []
    claude_entries = []
    for pid, wid, win, metric in _lane_windows(mod, quota, now):
        window_entries.append({
            "provider": pid,
            "window": wid,
            "metric": metric,
            "reset_display": mod.reset_display(metric, now),
            "early_burn_multiple": mod.early_burn_multiple(win, metric, now),
        })
        if pid == "opencode-go":
            go_entries.append({
                "window": wid,
                "burn": mod.go_flash_burn_multiple(
                    metric, inputs["go_flash"].get("events", []), now),
            })
        if pid == "claude":
            claude_entries.append({
                "window": wid,
                "pace": mod.claude_local_pace(
                    metric, inputs["claude"].get("events", []), now),
            })
    pool = state["free_pool"]
    return {
        "human_duration": [[value, mod.human_duration(value)]
                           for value in HELPER_DURATIONS],
        "window_metric": window_entries,
        "go_flash_burn_multiple": go_entries,
        "claude_local_pace": claude_entries,
        "is_zai_peak": mod.is_zai_peak(local),
        "free_pool_summary": mod.free_pool_summary(state["free_flash"], now),
        "free_track_line": mod.free_track_line(pool),
        "free_table_pace": mod.free_table_pace(pool),
        "free_pool_line": mod.free_pool_line(pool),
        "at_local": local.isoformat(),
    }


def state_cases(mod, lanes, tmp, dbs, claude):
    """Cross every quota payload with every fixture source and at-case."""
    records = []
    for si, source in enumerate(SOURCES):
        if source == "claude":
            db, claude_dir = dbs["empty"], claude
        else:
            db, claude_dir = dbs[source], tmp / "missing-claude"
        for qi, quota_kind in enumerate(QUOTAS):
            at_id, at_text = AT_CASES[(si * len(QUOTAS) + qi) % len(AT_CASES)]
            local = datetime.fromisoformat(at_text).replace(tzinfo=TORONTO)
            now = local.timestamp()
            quota = _quota_payload(lanes, quota_kind, now)
            _set_case_env(tmp, db, claude_dir)
            cache_path = tmp / "free-flash" / ("%s.json" % source)
            free_flash = mod.free_flash_guard(
                now, cache_path=cache_path,
                fetcher=lambda _url: CATALOG,
                read_only=True, db_path=_rel(db, tmp))
            state = mod.build(now, local, quota, free_flash=free_flash)
            inputs = _loader_inputs(mod, now)
            records.append({
                "id": "%s-%s" % (source, quota_kind),
                "at": at_text,
                "at_case": at_id,
                "quota_kind": quota_kind,
                "quota": quota,
                "free_flash": free_flash,
                "inputs": inputs,
                "state": state,
                "context": mod.context_block(state),
                "for_harness": {h: mod.for_harness(state, h)
                                for h in HARNESSES},
                "helpers": _helpers(mod, state, quota, now, local, inputs),
            })
    return records


def render_cases(mod, states):
    """Every state case crossed with every kind, width and flag bit.

    The record's ``state`` field is the id of the matching state_cases.jsonl
    line, so the state body is stored once instead of in all 34 outputs.
    """
    records = []
    for state_id, record in states.items():
        state = record["state"]
        for plain, color in ((True, False), (False, True)):
            for width in (120, 100, 80):
                for details, debug in ((False, False), (True, False),
                                       (False, True), (True, True)):
                    records.append({
                        "id": "%s-render-%d-p%d-c%d-d%d-x%d" % (
                            state_id, width, plain, color, details, debug),
                        "state": state_id, "kind": "render", "plain": plain,
                        "color": color, "details": details, "debug": debug,
                        "width": width,
                        "expected": mod.render(
                            state, plain=plain, color=color, details=details,
                            debug=debug, width=width),
                    })
            for width in (None, 120, 100, 80):
                records.append({
                    "id": "%s-wide-%s-p%d-c%d" % (
                        state_id, width, plain, color),
                    "state": state_id, "kind": "wide", "plain": plain,
                    "color": color, "details": False, "debug": False,
                    "width": width,
                    "expected": mod.render_wide(
                        state, plain=plain, color=color),
                })
            records.append({
                "id": "%s-mobile-44-p%d-c%d" % (state_id, plain, color),
                "state": state_id, "kind": "mobile", "plain": plain,
                "color": color, "details": False, "debug": False,
                "width": 44,
                "expected": mod.render_mobile(
                    state, width=44, plain=plain, color=color),
            })
    return records


OPENCODE_LOADERS = ("load_go_flash_spend", "load_opendesign_spend",
                    "load_opencode_workload", "detect_free_quota")


def usage_cases(mod, tmp, dbs, claude):
    now = FIXTURE_NOW.timestamp()
    records = []
    for name, db in dbs.items():
        _set_case_env(tmp, db, tmp / "missing-claude")
        for loader in OPENCODE_LOADERS:
            records.append({
                "id": "%s-%s" % (name, loader),
                "loader": loader, "now": now, "db": _rel(db, tmp),
                "expected": getattr(mod, loader)(now),
            })
    _set_case_env(tmp, dbs["empty"], claude)
    records.append({
        "id": "claude-projects-load_claude_usage",
        "loader": "load_claude_usage", "now": now,
        "db": _rel(claude, tmp),
        "expected": mod.load_claude_usage(now),
    })
    _set_case_env(tmp, dbs["empty"], tmp / "missing-claude")
    records.append({
        "id": "missing-claude-load_claude_usage",
        "loader": "load_claude_usage", "now": now, "db": "missing-claude",
        "expected": mod.load_claude_usage(now),
    })
    _set_case_env(tmp, tmp / "missing.db", tmp / "missing-claude")
    for loader in OPENCODE_LOADERS:
        records.append({
            "id": "missing-db-%s" % loader,
            "loader": loader, "now": now, "db": "missing.db",
            "expected": getattr(mod, loader)(now),
        })
    return records


def watch_cases(mod, states):
    records = []
    for state_id, interval, frame_kwargs in (
            ("rolling-throttled", 1.0, {"plain": True, "details": True}),
            ("free-limit-throttled", 0.25, {"plain": True, "debug": True})):
        state = states[state_id]["state"]
        frame = mod.render(state, width=120, **frame_kwargs)
        out = io.StringIO()
        calls = {"n": 0}

        def sleep(_interval):
            calls["n"] += 1
            if calls["n"] >= 2:
                raise StopIteration

        try:
            mod.watch_dashboard(lambda: frame, interval, plain=True, out=out,
                                sleep=sleep, is_tty=True)
        except StopIteration:
            pass
        marker = "\x1b[H\x1b[2J"
        exit_seq = "\x1b[?1049l"
        frames = []
        for part in out.getvalue().split(marker)[1:]:
            if part.endswith(exit_seq):
                part = part[:-len(exit_seq)]
            if part.endswith("\n"):
                part = part[:-1]
            frames.append(part)
        if len(frames) != 2:
            raise SystemExit(
                "gen.py: watch_dashboard produced %d frames, expected 2"
                % len(frames))
        records.append({
            "id": "%s-watch" % state_id,
            "state": state,
            "interval": interval,
            "frames": frames,
        })
    return records


CLI_AT = "2026-12-15T14:00:00-05:00"
CLI_CASES = [
    ("once-plain-wide", ["--once", "--plain", "--wide"]),
    ("json", ["--json"]),
    ("context", ["--context"]),
    ("for-opencode", ["--for", "opencode"]),
    ("for-claude", ["--for", "claude"]),
    ("for-codex", ["--for", "codex"]),
    ("for-firstmate", ["--for", "firstmate"]),
    ("for-fish", ["--for", "fish"]),
    ("for-generic", ["--for", "generic"]),
    ("for-bogus", ["--for", "bogus"]),
    ("model-editor", ["--model", "editor"]),
    ("model-planning", ["--model", "planning"]),
    ("model-vision", ["--model", "vision"]),
    ("model-overflow", ["--model", "overflow"]),
    ("model-bogus", ["--model", "bogus"]),
    ("command-editor", ["--command", "editor"]),
    ("model-bench", ["--model-bench", "--plain"]),
    ("watch-zero", ["--watch", "0", "--once"]),
    ("mobile-wide", ["--mobile", "--wide"]),
    ("history-empty", ["--history"]),
]


def _seed_cli_root(root, mod, quota, at_text):
    (root / "bin").mkdir(parents=True)
    quota_file = root / "quota.json"
    quota_file.write_text(json.dumps(quota))
    fake = root / "bin" / "quota-axi"
    fake.write_text('#!/bin/sh\ncat "$HOME/quota.json"\n')
    fake.chmod(0o755)
    codex = root / "codex" / "config.toml"
    codex.parent.mkdir(parents=True, exist_ok=True)
    codex.write_text(CODEX_CONFIG_TEXT)
    cache = root / ".cache" / "ai-pace" / "free-flash.json"
    cache.parent.mkdir(parents=True, exist_ok=True)
    at_ts = datetime.fromisoformat(at_text).replace(tzinfo=TORONTO).timestamp()
    cache.write_text(json.dumps({
        "checked_at": at_ts - 60,
        "status": mod.parse_free_flash_catalog(CATALOG),
    }))


def _record_env(env, tmp, root):
    return {key: value.replace(str(root), "<root>").replace(str(tmp), "<tmp>")
            for key, value in env.items()}


def cli_cases(mod, lanes, tmp, dbs, claude):
    local = datetime.fromisoformat(CLI_AT).replace(tzinfo=TORONTO)
    now = local.timestamp()
    quota = _quota_payload(lanes, "throttled", now)
    records = []
    for case_id, extra in CLI_CASES:
        root = tmp / "cli" / case_id
        _seed_cli_root(root, mod, quota, CLI_AT)
        env = {
            "HOME": str(root),
            "PATH": str(root / "bin") + ":/usr/bin:/bin",
            "AI_PACE_OPENCODE_DB": _rel(dbs["rolling"], tmp),
            "AI_PACE_CLAUDE_PROJECTS": _rel(claude, tmp),
            "AI_PACE_CODEX_CONFIG": _rel(root / "codex" / "config.toml", tmp),
            "LANG": "C.UTF-8",
            "PYTHONIOENCODING": "utf-8",
        }
        argv = ["--at", CLI_AT] + extra
        # The loaders record the db path they are given, so run from the
        # fixture tree with relative paths to keep the golden output stable.
        proc = subprocess.run([sys.executable, str(SPEC)] + argv,
                              capture_output=True, text=True, cwd=str(tmp),
                              env=env)
        records.append({
            "id": case_id,
            "argv": argv,
            "env": _record_env(env, tmp, root),
            "stdout": proc.stdout,
            "stderr": proc.stderr,
            "exit": proc.returncode,
        })
    return records


# ---------------------------------------------------------------- outputs


def jsonl(records):
    lines = [json.dumps(record, sort_keys=True, ensure_ascii=False)
             for record in records]
    return ("\n".join(lines) + "\n" if lines else "").encode("utf-8")


def _read_bytes(path):
    return path.read_bytes()


def _json_bytes(value):
    return (json.dumps(value, sort_keys=True, ensure_ascii=False,
                       indent=2) + "\n").encode("utf-8")


def _db_shape(path):
    db = sqlite3.connect("file:%s?mode=ro" % path, uri=True)
    try:
        schema = db.execute(
            "select sql from sqlite_master where type = 'table' "
            "order by name").fetchall()
        rows = db.execute(
            "select id, time_created, time_updated, data "
            "from session_message order by id").fetchall()
    finally:
        db.close()
    return schema, rows


def generate():
    """Return every golden file as bytes, plus the fixture inventory."""
    if BASELINE.exists():
        baseline_value = baseline()
    else:
        baseline_value = {
            "python": {path: sha256(ROOT / path) for path in PYTHON_SOURCES},
            "generated": FIXTURE_NOW.isoformat(),
        }
    tmp = Path(tempfile.mkdtemp(prefix="ai-pace-golden-"))
    try:
        mod, lanes = boot()
        dbs, claude = build_fixtures(tmp, mod, lanes)
        cwd = Path.cwd()
        # Fixed terminal metrics keep the padded watch frames stable.
        saved_env = {key: os.environ.get(key) for key in ("COLUMNS", "LINES")}
        os.environ["COLUMNS"], os.environ["LINES"] = "120", "24"
        try:
            os.chdir(tmp)
            states = state_cases(mod, lanes, tmp, dbs, claude)
            state_index = {record["id"]: record for record in states}
            usage = usage_cases(mod, tmp, dbs, claude)
            cli = cli_cases(mod, lanes, tmp, dbs, claude)
        finally:
            os.chdir(cwd)
            for key, value in saved_env.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value
        files = {
            "BASELINE.json": _json_bytes(baseline_value),
            "width_table.bin": width_table(mod),
            "state_cases.jsonl": jsonl(states),
            "render_cases.jsonl": jsonl(render_cases(mod, state_index)),
            "usage_cases.jsonl": jsonl(usage),
            "watch_cases.jsonl": jsonl(watch_cases(mod, state_index)),
            "cli_cases.jsonl": jsonl(cli),
        }
        for name, path in dbs.items():
            files["fixtures/%s.db" % name] = _read_bytes(path)
        for path in sorted(claude.rglob("*")):
            if path.is_file():
                rel = path.relative_to(tmp)
                files[str(rel)] = _read_bytes(path)
        return files
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def _write(files):
    for name, content in files.items():
        path = GOLDEN / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)


def _check(files):
    problems = []
    expected = set(files)
    for name, content in files.items():
        path = GOLDEN / name
        if not path.is_file():
            problems.append("%s: missing" % name)
            continue
        if name.startswith("fixtures/") and name.endswith(".db"):
            with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as fh:
                fh.write(content)
                tmp_path = Path(fh.name)
            try:
                if _db_shape(tmp_path) != _db_shape(path):
                    problems.append("%s: database contents differ" % name)
            finally:
                tmp_path.unlink()
        elif path.read_bytes() != content:
            problems.append("%s: differs" % name)
    for path in sorted((GOLDEN / "fixtures").rglob("*")):
        if not path.is_file():
            continue
        rel = str(path.relative_to(GOLDEN))
        if rel not in expected:
            problems.append("%s: unexpected fixture" % rel)
    return problems


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true",
                        help="regenerate the committed golden fixtures")
    parser.add_argument("--check", action="store_true",
                        help="verify the committed fixtures (default)")
    args = parser.parse_args(argv)
    if args.write:
        files = generate()
        _write(files)
        print("gen.py: wrote %d golden files" % len(files))
        return 0
    if not BASELINE.is_file():
        print("gen.py: BASELINE.json missing; run gen.py --write")
        return 2
    saved = json.loads(BASELINE.read_text())
    current = {path: sha256(ROOT / path) for path in PYTHON_SOURCES}
    if saved.get("python") != current:
        changed = [path for path in PYTHON_SOURCES
                   if (saved.get("python") or {}).get(path) != current[path]]
        print("gen.py: Python sources changed since the fixtures were written:")
        for path in changed:
            print("  %s" % path)
        print("gen.py: regenerate with gen.py --write and review the diff")
        return 2
    problems = _check(generate())
    if problems:
        print("gen.py: golden files are stale:")
        for problem in problems:
            print("  %s" % problem)
        return 1
    print("gen.py: golden files match")
    return 0


if __name__ == "__main__":
    sys.exit(main())
