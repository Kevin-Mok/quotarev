#!/usr/bin/env python3
"""gen_write.py: record the write-path golden cases for ai-pace-rust.

Self-contained: it loads `dot_local/bin/executable_ai-pace` with
`importlib.machinery.SourceFileLoader` (the hyphenated filename cannot be
imported by name) and never imports `gen.py`.

Modes:
  --write   regenerate `write_cases.jsonl`
  --check   regenerate in memory, exit 1 listing cases that differ or the
            missing output file (default mode)

Every case is one JSON object per line in `write_cases.jsonl`:

    {"id", "argv", "setup", "expected_files", "stdout", "stderr", "exit", "now"}

  id              stable case name (W1..W8)
  argv            argument list passed to Python `main`
  setup           files to write into a fresh temp tree before the run
  expected_files  the whole temp tree after the run
  stdout/stderr   captured output of the run
  exit            `main`'s exit code
  now             the frozen clock the case ran at, Toronto ISO 8601

Conventions a consumer (the Rust `tests/golden_write.rs` harness) must apply:

1. Each case runs in a fresh temp directory that stands in for `$HOME`;
   `cwd` is that directory. `env` is exactly: HOME=<temp>, PATH=<temp>/bin,
   AI_PACE_FREE_FLASH=off, LC_ALL=C, LANG=C, TZ=UTC, PYTHONHASHSEED=0, and no
   AI_PACE_OPENCODE_DB / AI_PACE_STATE / AI_PACE_CODEX_CONFIG / NO_COLOR, so
   every Python constant resolves under the temp tree.
2. `bin/quota-axi` is a `/bin/sh` script that prints the quota payload; it is
   the only `quota-axi` on PATH. No other binary is reachable, so
   `reload_opencode_service` always fails like an uninstalled OpenCode.
3. The clock is frozen at `now`: Python's `datetime.now` is replaced by a
   subclass returning `now` before `main` runs. Backup batch stamps and the
   history `ts` values therefore come from `now`, not wall time.
4. `setup` maps paths relative to the temp tree to either the file content as
   a string (mtimes = the moment setup is written), or an object with
   `content`, optional `mode` (octal int) and optional `mtime_s_ago` (seconds
   before `now`; used by W5 to age `routing-state.json` past 240 s).
5. `<home>` in any setup value, expected file content, stdout or stderr stands
   for the absolute temp tree path; the harness substitutes it on write and
   folds the real path back to `<home>` before comparing.
6. `expected_files` entries are recorded through `strip_volatile`: every
   `generated_at`, `generated_ts`, `ts`, `time`, `checked_at`, `refreshedAt`
   and `at` key is deleted from parsed JSON objects (at every nesting level) and
   from each `history.jsonl` line, then re-serialized with
   `json.dumps(..., sort_keys=True)` for comparison. `setup` is recorded
   verbatim instead, so chained cases (W2/W3/W6) replay the real backup batch
   names and `history.jsonl` timestamps that W1 produced; the harness still
   freezes its own clock at `now` for W1, W5 and W7.
"""

import contextlib
import importlib.machinery
import io
import json
import os
import shutil
import sys
import tempfile
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

GOLDEN = Path(__file__).resolve().parent
# The Python original lives in the dotfiles checkout, not in this repo.
REPO = Path(os.environ.get("AI_PACE_PY_ROOT", Path.home() / "linux-config"))
SCRIPT = REPO / "dot_local" / "bin" / "executable_ai-pace"
OUT = GOLDEN / "write_cases.jsonl"
TORONTO = ZoneInfo("America/Toronto")

NOW = datetime(2026, 12, 15, 14, 0, tzinfo=TORONTO)
VOLATILE = ("generated_at", "generated_ts", "ts", "time", "checked_at",
            "refreshedAt", "at")
HOME_TOKEN = "<home>"

QUOTA_PAYLOAD = {
    "providers": [
        {"provider": "claude", "windows": [
            {"id": "five_hour", "percentRemaining": 100,
             "resetsAt": "2026-12-15T21:00:00+00:00",
             "pace": {"burnMultiple": 0}},
            {"id": "seven_day", "percentRemaining": 70,
             "resetsAt": "2026-12-18T19:00:00+00:00",
             "pace": {"burnMultiple": 0.5}},
        ]},
        {"provider": "zai", "windows": [
            {"id": "weekly", "percentRemaining": 50,
             "resetsAt": "2026-12-21T19:00:00+00:00",
             "pace": {"burnMultiple": 3.5}},
            {"id": "five_hour", "percentRemaining": 80,
             "resetsAt": "2026-12-16T00:00:00+00:00",
             "pace": {"burnMultiple": 0.4}},
        ]},
        {"provider": "codex", "windows": [
            {"id": "window:720h", "percentRemaining": 80,
             "resetsAt": "2027-01-11T19:00:00+00:00",
             "pace": {"burnMultiple": 1.5}},
        ]},
        {"provider": "opencode-go", "windows": [
            {"id": "monthly", "percentRemaining": 50,
             "resetsAt": "2027-01-04T19:00:00+00:00",
             "pace": {"burnMultiple": 2.0}},
            {"id": "rolling", "percentRemaining": 40,
             "resetsAt": "2026-12-15T23:00:00+00:00",
             "pace": {"burnMultiple": 1.2}},
            {"id": "weekly", "percentRemaining": 60,
             "resetsAt": "2026-12-22T00:00:00+00:00",
             "pace": {"burnMultiple": 0.9}},
        ]},
    ]
}

FAKE_QUOTA = "#!/bin/sh\n# recorded by ai-pace-rust/tests/golden/gen_write.py\n/bin/cat <<'JSON'\n%s\nJSON\n" % json.dumps(
    QUOTA_PAYLOAD, indent=2, sort_keys=True)

CODEX_CONFIG = 'model = "opendesign/deepseek-v4.1-flash-eco"\n'

OPENCODE_DRIFTED = {
    "model": "opencode-go/deepseek-v4.1-flash",
    "small_model": "opencode-go/deepseek-v4.1-flash",
    "agents": {
        "general": {"model": "opencode-go/deepseek-v4.1-flash"},
        "explore": {"model": "opencode-go/deepseek-v4.1-flash"},
    },
    "provider": {
        "zai-coding-plan": {"models": {"glm-5.4": {"options": {}}}},
        "opencode-go": {"models": {"deepseek-v4.1-flash": {"options": {}}}},
    },
}

CLAUDE_MD = "# Claude memory\n\nExisting user notes stay below the managed block.\n"

CACHED_STATE = {
    "schema_version": 1,
    "free_flash": {"enabled": False, "source": "override",
                   "reason": "AI_PACE_FREE_FLASH=off manual override to paid Go Flash"},
    "generated_ts": 1765807200.0,
}

MINIMAL_SETUP = {
    "bin/quota-axi": {"content": FAKE_QUOTA, "mode": 0o755},
    "linux-config/dot_config/opencode/opencode.json":
        json.dumps(OPENCODE_DRIFTED, indent=2, sort_keys=True) + "\n",
    "linux-config/dot_codex/config.toml": CODEX_CONFIG,
    ".codex/config.toml": CODEX_CONFIG,
}


def jdump(value):
    return json.dumps(value, indent=2, sort_keys=True) + "\n"


class FixedDatetime(datetime):
    """datetime with a frozen `now`, used to freeze Python's clock."""

    @classmethod
    def now(cls, tz=None):
        if tz is None:
            return NOW.replace(tzinfo=None)
        return NOW.astimezone(tz)


def fold(text, home):
    return text.replace(str(home), HOME_TOKEN)


def strip_volatile(value):
    if isinstance(value, dict):
        return {k: strip_volatile(v) for k, v in value.items()
                if k not in VOLATILE}
    if isinstance(value, list):
        return [strip_volatile(item) for item in value]
    return value


def normalize(name, text):
    if name.endswith(".jsonl"):
        lines = []
        for raw in text.splitlines():
            try:
                lines.append(json.dumps(strip_volatile(json.loads(raw)),
                                        sort_keys=True))
            except ValueError:
                lines.append(raw)
        return "\n".join(lines) + "\n"
    if name.endswith(".json"):
        try:
            return jdump(strip_volatile(json.loads(text)))
        except ValueError:
            return text
    return text


def write_setup(root, setup, now):
    for rel, spec in setup.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(spec, dict):
            content = spec["content"]
            mode = spec.get("mode", 0o644)
            age = spec.get("mtime_s_ago")
        else:
            content, mode, age = spec, 0o644, None
        content = content.replace(HOME_TOKEN, str(root))
        path.write_text(content, encoding="utf-8")
        os.chmod(path, mode)
        if age is not None:
            stamp = now.timestamp() - age
            os.utime(path, (stamp, stamp))


def read_tree(root):
    files = {}
    for dirpath, dirnames, names in os.walk(root):
        dirnames.sort()
        for name in sorted(names):
            path = Path(dirpath) / name
            rel = str(path.relative_to(root))
            files[rel] = fold(path.read_text(encoding="utf-8"), root)
    return files


def load_module(home, tag):
    os.environ.clear()
    os.environ.update({
        "HOME": str(home),
        "PATH": str(home / "bin"),
        "AI_PACE_FREE_FLASH": "off",
        "LC_ALL": "C",
        "LANG": "C",
        "TZ": "UTC",
        "PYTHONHASHSEED": "0",
    })
    if str(SCRIPT.parent) not in sys.path:
        sys.path.insert(0, str(SCRIPT.parent))
    loader = importlib.machinery.SourceFileLoader("ai_pace_write_%s" % tag, str(SCRIPT))
    module = loader.load_module()
    module.datetime = FixedDatetime
    return module


def run_case(case):
    tmp = Path(tempfile.mkdtemp(prefix="ai-pace-write-%s-" % case["id"]))
    home = tmp / "home"
    home.mkdir()
    original_env = dict(os.environ)
    original_cwd = os.getcwd()
    original_argv = sys.argv
    try:
        write_setup(home, case["setup"], NOW)
        os.chdir(home)
        module = load_module(home, case["id"])
        out, err = io.StringIO(), io.StringIO()
        sys.argv = [str(SCRIPT)] + case["argv"]
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = module.main()
        except SystemExit as exc:
            code = exc.code if isinstance(exc.code, int) else 2
        if code is None:
            code = 0
        tree = read_tree(home)
        record = {
            "id": case["id"],
            "argv": list(case["argv"]),
            "setup": case["setup"],
            "expected_files": {rel: normalize(rel, text)
                               for rel, text in tree.items()},
            "stdout": fold(out.getvalue(), home),
            "stderr": fold(err.getvalue(), home),
            "exit": int(code),
            "now": NOW.isoformat(),
        }
        return record, tree
    finally:
        os.chdir(original_cwd)
        sys.argv = original_argv
        os.environ.clear()
        os.environ.update(original_env)
        shutil.rmtree(tmp, ignore_errors=True)


def seeded(tree):
    """Use a recorded tree as the next case's setup, keeping the executable bit."""
    setup = dict(tree)
    if setup.get("bin/quota-axi") == FAKE_QUOTA:
        setup["bin/quota-axi"] = {"content": FAKE_QUOTA, "mode": 0o755}
    return setup


def cases():
    now = NOW.isoformat()
    w1_setup = dict(MINIMAL_SETUP)
    w1_setup.update({
        ".config/opencode/opencode.json":
            json.dumps(OPENCODE_DRIFTED, indent=2, sort_keys=True) + "\n",
        ".claude/CLAUDE.md": CLAUDE_MD,
    })

    results = []
    w1, w1_tree = run_case(
        {"id": "W1", "argv": ["--at", now, "--apply", "--yes"], "setup": w1_setup})
    results.append(w1)
    w1_next = seeded(w1_tree)

    results.append(run_case({"id": "W2", "argv": ["--revert"],
                             "setup": dict(w1_next)})[0])
    results.append(run_case({"id": "W3", "argv": ["--history"],
                             "setup": dict(w1_next)})[0])

    fresh = dict(MINIMAL_SETUP)
    fresh.update({
        ".config/opencode/opencode.json":
            json.dumps(OPENCODE_DRIFTED, indent=2, sort_keys=True) + "\n",
        ".cache/ai-pace/routing-state.json": jdump(CACHED_STATE),
    })
    results.append(run_case({"id": "W4", "argv": ["--sync-if-due"],
                             "setup": dict(fresh)})[0])

    stale = dict(fresh)
    stale[".cache/ai-pace/routing-state.json"] = {
        "content": jdump(CACHED_STATE), "mtime_s_ago": 600}
    results.append(run_case({"id": "W5", "argv": ["--sync-if-due"],
                             "setup": stale})[0])
    results.append(run_case({"id": "W6", "argv": ["--route-opencode"],
                             "setup": dict(w1_next)})[0])
    results.append(run_case({"id": "W7",
                             "argv": ["--at", now, "--export-history", "ledger.json"],
                             "setup": dict(MINIMAL_SETUP)})[0])
    results.append(run_case({"id": "W8", "argv": ["--revert"],
                             "setup": dict(MINIMAL_SETUP)})[0])
    return results


def load(path):
    if not path.is_file():
        return None
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip()]


def compare(expected, actual):
    diffs = []
    if actual is None:
        return ["%s: missing" % OUT.name]
    by_id = {case["id"]: case for case in actual}
    for case in expected:
        old = by_id.pop(case["id"], None)
        if old is None:
            diffs.append("%s: %s missing from %s" % (case["id"], case["id"], OUT.name))
        elif old != case:
            changed = sorted(k for k in case if old.get(k) != case[k])
            diffs.append("%s: differs in %s" % (case["id"], ", ".join(changed)))
    for extra in by_id:
        diffs.append("%s: unexpected extra case" % extra)
    return diffs


def main(argv):
    mode = argv[0] if argv else "--check"
    if mode not in ("--write", "--check"):
        print("gen_write.py: unknown mode %s; use --write or --check" % mode,
              file=sys.stderr)
        return 2
    if not SCRIPT.is_file():
        print("gen_write.py: missing %s" % SCRIPT, file=sys.stderr)
        return 1
    expected = cases()
    if mode == "--write":
        OUT.write_text("".join(json.dumps(case, sort_keys=True) + "\n"
                               for case in expected), encoding="utf-8")
        print("gen_write.py: wrote %d cases to %s" % (len(expected), OUT))
        return 0
    diffs = compare(expected, load(OUT))
    if diffs:
        print("gen_write.py: %s is stale (%d difference(s)); run "
              "python3 %s --write" % (OUT.name, len(diffs),
                                      Path(__file__).resolve()), file=sys.stderr)
        for line in diffs:
            print("  " + line, file=sys.stderr)
        return 1
    print("gen_write.py: %d cases match %s" % (len(expected), OUT.name))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
