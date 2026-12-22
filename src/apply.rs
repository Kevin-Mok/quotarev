//! Apply, sync and route writes, ported from `apply_context_file`,
//! `route_knobs`, `desired_opencode_knobs`, `apply_opencode_knobs`,
//! `auto_sync_if_due`, `reload_opencode_service`, `route_opencode`,
//! `sync_if_due` and `apply_all` in `dot_local/bin/executable_ai-pace`.
//!
//! `new_backup_batch`, `backup_file` and `log_change` already live in
//! `crate::backup`; the `*_at` variants take the clock the write cases freeze.
//! owned by card apply

use crate::backup::{atomic_write, backup_file, log_change_at, new_backup_batch_at};
use crate::context::{abbrev_ds, context_block};
use crate::paths::Paths;
use crate::types::{FreeFlash, State};
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// OpenDesign 1214 eco, the daily driver and the only route target.
const OPENDESIGN_ECO: &str = "opendesign/deepseek-v4.1-flash-eco";

/// Knobs `route_opencode` owns; `auto_sync_if_due` never applies them.
const ROUTE_KNOBS: [&str; 4] = ["model", "small_model", "general_model", "explore_model"];

/// Claude managed-block markers.
const CLAUDE_START: &str = "<!-- ai-pace:start -->";
const CLAUDE_END: &str = "<!-- ai-pace:end -->";

/// Python `age < 240`: a fresher `routing-state.json` skips the quota refresh.
const SYNC_FRESH_SECONDS: f64 = 240.0;
/// Python `6 * 3600`: one auto-sync write per knob every six hours.
const AUTO_QUIET_SECONDS: f64 = 6.0 * 3600.0;
/// Python `now - pend["since"] >= 900`: two ticks fifteen minutes apart apply.
const AUTO_CONFIRM_SECONDS: f64 = 900.0;

/// One knob set: Python's `dict` of knob name to JSON value.
pub type Knobs = Map<String, Value>;

/// One applied edit: `(path, knob, new value)`, Python's `applied` tuples.
pub type Applied = (PathBuf, String, Value);

fn context_file(paths: &Paths) -> PathBuf {
    paths.state_dir.join("context.md")
}

fn state_file(paths: &Paths) -> PathBuf {
    paths.state_dir.join("routing-state.json")
}

fn auto_file(paths: &Paths) -> PathBuf {
    paths.state_dir.join("auto.json")
}

fn lock_file(paths: &Paths) -> PathBuf {
    paths.state_dir.join("sync.lock")
}

/// `now.timestamp()` as the float Python compares against file mtimes.
fn seconds(now: DateTime<Utc>) -> f64 {
    now.timestamp() as f64 + f64::from(now.timestamp_subsec_nanos()) / 1e9
}

/// Python `apply_context_file`: write the routing block as `context.md`.
pub fn apply_context_file(paths: &Paths, state: &State) -> io::Result<Vec<PathBuf>> {
    let path = context_file(paths);
    atomic_write(&path, &(context_block(state) + "\n"))?;
    Ok(vec![path])
}

/// Python `route_knobs`: every route knob points at OpenDesign 1214 eco.
///
/// The advisory free Flash pool never changes the route, so the Python
/// `free_flash` argument is accepted and ignored.
pub fn route_knobs(_free_flash: &FreeFlash) -> Knobs {
    ROUTE_KNOBS
        .iter()
        .map(|knob| (knob.to_string(), json!(OPENDESIGN_ECO)))
        .collect()
}

/// Python `desired_opencode_knobs`: route knobs plus the two effort knobs.
pub fn desired_opencode_knobs(state: &State) -> Knobs {
    let mut knobs = route_knobs(&state.free_flash);
    let mut effort = "low";
    for lane in &state.lanes {
        if lane.provider == "zai" && lane.status == "SURPLUS" {
            effort = "high";
        }
    }
    knobs.insert("reasoningEffort".to_string(), json!(effort));
    knobs.insert("flashReasoningEffort".to_string(), json!("low"));
    knobs
}

/// Reads the six knobs `auto_sync_if_due` compares, with `null` for a missing
/// value, exactly like Python `current`.
fn current_knobs(paths: &Paths) -> Knobs {
    let cfg: Value = fs::read_to_string(&paths.opencode_live)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Object(Map::new()));
    let mut current = Knobs::new();
    current.insert(
        "model".to_string(),
        cfg.get("model").cloned().unwrap_or(Value::Null),
    );
    current.insert(
        "small_model".to_string(),
        cfg.get("small_model").cloned().unwrap_or(Value::Null),
    );
    for (agent, knob) in [("general", "general_model"), ("explore", "explore_model")] {
        let model = get_path(&cfg, &["agents", agent, "model"]).cloned();
        current.insert(knob.to_string(), model.unwrap_or(Value::Null));
    }
    for (knob, keys) in [
        (
            "reasoningEffort",
            [
                "provider",
                "zai-coding-plan",
                "models",
                "glm-5.4",
                "options",
                "reasoningEffort",
            ],
        ),
        (
            "flashReasoningEffort",
            [
                "provider",
                "opencode-go",
                "models",
                "deepseek-v4.1-flash",
                "options",
                "reasoningEffort",
            ],
        ),
    ] {
        let effort = get_path(&cfg, &keys).cloned();
        current.insert(knob.to_string(), effort.unwrap_or(Value::Null));
    }
    current
}

/// Python's `d.get(a, {}).get(b, {}).get(c)`: the value at `keys`, if present.
fn get_path<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for key in keys {
        current = current.as_object()?.get(*key)?;
    }
    Some(current)
}

/// Python's `d.setdefault(a, {}).setdefault(b, {})[c] = value`.
fn set_path(root: &mut Value, keys: &[&str], value: Value) -> io::Result<()> {
    let mut current = root;
    for key in keys {
        let object = current
            .as_object_mut()
            .ok_or_else(|| io::Error::other(format!("{key} parent is not an object")))?;
        current = object
            .entry(key.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    *current = value;
    Ok(())
}

/// Python `apply_opencode_knobs`: write the knobs that drifted into each
/// config, backing it up and logging every change first.
///
/// `files` overrides the default `[opencode_live, opencode_src]`. The Python
/// `state` and `commit` parameters are unused there and not ported.
pub fn apply_opencode_knobs(
    paths: &Paths,
    knobs: &Knobs,
    reason: &str,
    batch: Option<&Path>,
    files: Option<&[PathBuf]>,
    now: DateTime<Utc>,
) -> io::Result<Vec<Applied>> {
    let targets = match files {
        Some(files) => files.to_vec(),
        None => vec![paths.opencode_live.clone(), paths.opencode_src.clone()],
    };
    let mut applied = Vec::new();
    let mut active_batch = batch.map(Path::to_path_buf);
    for path in targets {
        if !path.is_file() {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        let mut cfg: Value = serde_json::from_str(&text)
            .map_err(|err| io::Error::other(format!("{}: {err}", path.display())))?;
        let changes = cfg_changes(&cfg, knobs);
        if changes.is_empty() {
            continue;
        }
        if active_batch.is_none() {
            active_batch = Some(new_backup_batch_at(paths, now)?);
        }
        let batch = active_batch.as_ref().expect("batch was just created");
        backup_file(paths, &path, Some(batch))?;
        for (knob, old, new) in &changes {
            match knob.as_str() {
                "model" => {
                    cfg["model"] = new.clone();
                }
                "small_model" => {
                    cfg["small_model"] = new.clone();
                }
                "general_model" | "explore_model" => {
                    let agent = knob.split('_').next().unwrap_or(knob);
                    set_path(&mut cfg, &["agents", agent, "model"], new.clone())?;
                }
                "reasoningEffort" => set_path(
                    &mut cfg,
                    &[
                        "provider",
                        "zai-coding-plan",
                        "models",
                        "glm-5.4",
                        "options",
                        "reasoningEffort",
                    ],
                    new.clone(),
                )?,
                _ => set_path(
                    &mut cfg,
                    &[
                        "provider",
                        "opencode-go",
                        "models",
                        "deepseek-v4.1-flash",
                        "options",
                        "reasoningEffort",
                    ],
                    new.clone(),
                )?,
            }
            log_change_at(
                paths,
                now,
                knob,
                &path,
                &json!({"old": old, "new": new, "reason": reason}),
            )?;
            applied.push((path.clone(), knob.clone(), new.clone()));
        }
        atomic_write(&path, &(serde_json::to_string_pretty(&cfg)? + "\n"))?;
    }
    Ok(applied)
}

/// The `(knob, old, new)` drift list Python builds before it writes a config.
fn cfg_changes(cfg: &Value, knobs: &Knobs) -> Vec<(String, Value, Value)> {
    let mut changes = Vec::new();
    let mut push = |knob: &str, old: Option<&Value>| {
        if let Some(new) = knobs.get(knob) {
            let old = old.cloned().unwrap_or(Value::Null);
            if old != *new {
                changes.push((knob.to_string(), old, new.clone()));
            }
        }
    };
    push("model", cfg.get("model"));
    push("small_model", cfg.get("small_model"));
    push(
        "general_model",
        get_path(cfg, &["agents", "general", "model"]),
    );
    push(
        "explore_model",
        get_path(cfg, &["agents", "explore", "model"]),
    );
    push(
        "reasoningEffort",
        get_path(
            cfg,
            &[
                "provider",
                "zai-coding-plan",
                "models",
                "glm-5.4",
                "options",
                "reasoningEffort",
            ],
        ),
    );
    push(
        "flashReasoningEffort",
        get_path(
            cfg,
            &[
                "provider",
                "opencode-go",
                "models",
                "deepseek-v4.1-flash",
                "options",
                "reasoningEffort",
            ],
        ),
    );
    changes
}

/// Python `auto_sync_if_due`: confirm effort knobs on two ticks and apply.
///
/// Route knobs are never applied here; `route_opencode` owns them.
pub fn auto_sync_if_due(
    paths: &Paths,
    state: &State,
    now: DateTime<Utc>,
) -> io::Result<Vec<Applied>> {
    fs::create_dir_all(&paths.state_dir)?;
    let now_s = seconds(now);
    let mut auto = fs::read_to_string(auto_file(paths))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"pending": {}, "last_change": {}}));
    let mut pending = auto
        .get("pending")
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let mut last_change = auto
        .get("last_change")
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));

    let desired = desired_opencode_knobs(state);
    let current = current_knobs(paths);
    let batch = new_backup_batch_at(paths, now)?;
    let mut changed = Vec::new();

    for (knob, value) in &desired {
        let entries = pending.as_object_mut().expect("pending is an object");
        if ROUTE_KNOBS.contains(&knob.as_str()) {
            entries.remove(knob);
            continue;
        }
        if current.get(knob) == Some(value) {
            entries.remove(knob);
            continue;
        }
        let last = last_change.get(knob).and_then(Value::as_f64).unwrap_or(0.0);
        if now_s - last < AUTO_QUIET_SECONDS {
            continue;
        }
        let confirmed = entries.get(knob).and_then(|pend| pend.get("value")) == Some(value);
        if !confirmed {
            entries.insert(
                knob.clone(),
                json!({"value": value, "since": now_s, "count": 1}),
            );
            continue;
        }
        let pend = entries
            .get_mut(knob)
            .and_then(Value::as_object_mut)
            .expect("pending entry is an object");
        let count = pend.get("count").and_then(Value::as_i64).unwrap_or(0) + 1;
        pend.insert("count".to_string(), json!(count));
        let since = pend.get("since").and_then(Value::as_f64).unwrap_or(0.0);
        if count >= 2 && now_s - since >= AUTO_CONFIRM_SECONDS {
            let mut single = Knobs::new();
            single.insert(knob.clone(), value.clone());
            let applied =
                apply_opencode_knobs(paths, &single, "auto-sync", Some(&batch), None, now)?;
            if !applied.is_empty() {
                last_change[knob] = json!(now_s);
                pending
                    .as_object_mut()
                    .expect("pending is an object")
                    .remove(knob);
                changed.extend(applied);
            }
        }
    }

    if !batch.join("manifest.json").is_file() {
        fs::remove_dir(&batch)?;
    }
    auto["pending"] = pending;
    auto["last_change"] = last_change;
    atomic_write(
        &auto_file(paths),
        &(serde_json::to_string_pretty(&auto)? + "\n"),
    )?;
    Ok(changed)
}

/// Python `reload_opencode_service`: best-effort hot reload, errors ignored.
pub fn reload_opencode_service(paths: &Paths) -> bool {
    std::process::Command::new(&paths.opencode_bin)
        .args(["api", "POST", "/api/location/reload"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Python `route_opencode`: point the live OpenCode config at OpenDesign 1214
/// eco, then reload the service only when a knob changed.
///
/// `free_flash` defaults to Python's `free_flash_guard(now)` call at the
/// caller; only its reason reaches the message, and the knob set is constant.
pub fn route_opencode(
    paths: &Paths,
    now: DateTime<Utc>,
    free_flash: Option<&FreeFlash>,
    reload: bool,
    err: &mut dyn Write,
) -> io::Result<Value> {
    let fallback = FreeFlash {
        enabled: false,
        source: "unknown".to_string(),
        reason: None,
        limits: None,
        quota: None,
        catalog_source: None,
    };
    let free_flash = free_flash.unwrap_or(&fallback);
    let knobs = route_knobs(free_flash);
    let live = [paths.opencode_live.clone()];
    let applied = apply_opencode_knobs(paths, &knobs, "route", None, Some(&live), now)?;
    let changed = !applied.is_empty();
    let reloaded = changed && reload && reload_opencode_service(paths);
    if changed {
        let note = if reloaded || !reload {
            ""
        } else {
            "; reload failed, run: opencode service restart"
        };
        let why = free_flash
            .quota
            .as_ref()
            .map(|quota| quota.reason.as_str())
            .filter(|reason| !reason.is_empty())
            .or_else(|| {
                free_flash
                    .reason
                    .as_deref()
                    .filter(|reason| !reason.is_empty())
            })
            .unwrap_or("route");
        let model = knobs
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or_default();
        writeln!(
            err,
            "{}",
            abbrev_ds(&format!("ai-pace: OpenCode -> {model} ({why}){note}"))
        )?;
    }
    Ok(json!({
        "model": knobs.get("model").cloned().unwrap_or(Value::Null),
        "changed": changed,
        "reloaded": reloaded,
    }))
}

/// Python `sync_if_due`: refresh the state when stale, converge routing, and
/// stay silent when another process holds the lock.
///
/// `quota` is the injected `quota-axi --json` payload; `build` turns it into a
/// `State` (`crate::build::build` once card `build` lands).
pub fn sync_if_due(
    paths: &Paths,
    now: DateTime<Utc>,
    quota: &Value,
    force: bool,
    build: &dyn Fn(&Value) -> State,
    err: &mut dyn Write,
) -> io::Result<i32> {
    fs::create_dir_all(&paths.state_dir)?;
    // Python `open(LOCK_FILE, "w")`: truncate, then take the lock for the run.
    let _lock = fs::File::create(lock_file(paths))?;
    if !try_lock_exclusive(&_lock) {
        return Ok(0);
    }
    if !force {
        let state_path = state_file(paths);
        if state_path.is_file() {
            let age = seconds(now) - modified_seconds(&state_path)?;
            if age < SYNC_FRESH_SECONDS {
                // Fresh quota state: skip refresh, but still converge routing.
                let cached = load_state(paths);
                let free_flash = cached
                    .as_ref()
                    .and_then(|state| state.get("free_flash"))
                    .and_then(|value| serde_json::from_value::<FreeFlash>(value.clone()).ok());
                route_opencode(paths, now, free_flash.as_ref(), true, err)?;
                return Ok(0);
            }
        }
    }
    let state = build(quota);
    write_state(paths, &state)?;
    apply_context_file(paths, &state)?;
    auto_sync_if_due(paths, &state, now)?;
    route_opencode(paths, now, Some(&state.free_flash), true, err)?;
    Ok(0)
}

/// Python `load_state`: the parsed `routing-state.json`, or `None`.
fn load_state(paths: &Paths) -> Option<Value> {
    let text = fs::read_to_string(state_file(paths)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Python `write_state`: `json.dumps(state, indent=2)` with no trailing newline.
fn write_state(paths: &Paths, state: &State) -> io::Result<()> {
    fs::create_dir_all(&paths.state_dir)?;
    atomic_write(&state_file(paths), &serde_json::to_string_pretty(state)?)
}

/// Python `os.path.getmtime` as float seconds.
fn modified_seconds(path: &Path) -> io::Result<f64> {
    let modified = fs::metadata(path)?.modified()?;
    let since = modified
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?;
    Ok(since.as_secs() as f64 + f64::from(since.subsec_nanos()) / 1e9)
}

/// Python `fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)`.
fn try_lock_exclusive(file: &fs::File) -> bool {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: `file` owns a valid descriptor for the lock's lifetime.
        unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        true
    }
}

/// Python `apply_all`: print the plan, then write knobs, context and the
/// managed Claude block into one backup batch.
pub fn apply_all(
    paths: &Paths,
    state: &State,
    yes: bool,
    now: DateTime<Utc>,
    out: &mut dyn Write,
) -> io::Result<i32> {
    let ctx = context_block(state);
    let desired = desired_opencode_knobs(state);
    writeln!(out, "{ctx}")?;
    writeln!(out, "\nProposed linux-config/live edits:")?;
    let model = desired
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let small = desired
        .get("small_model")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let effort = desired
        .get("reasoningEffort")
        .and_then(Value::as_str)
        .unwrap_or_default();
    for path in [&paths.opencode_live, &paths.opencode_src] {
        writeln!(
            out,
            "{}",
            abbrev_ds(&format!(
                "  - {}: model={model} small/general/explore={small} reasoningEffort={effort}",
                path.display()
            ))
        )?;
    }
    writeln!(
        out,
        "  - {}: caveman + routing context block",
        paths.claude_md.display()
    )?;
    writeln!(out, "  - {}: context block", context_file(paths).display())?;
    if !yes {
        write!(out, "\nApply these changes? [y/N] ")?;
        out.flush()?;
        let mut line = String::new();
        let answer = match io::stdin().read_line(&mut line) {
            Ok(_) => line.trim().to_lowercase(),
            Err(_) => String::new(),
        };
        if answer != "y" && answer != "yes" {
            writeln!(out, "Not applied.")?;
            return Ok(1);
        }
    }
    let batch = new_backup_batch_at(paths, now)?;
    let mut applied = apply_opencode_knobs(paths, &desired, "approve", Some(&batch), None, now)?;
    atomic_write(&context_file(paths), &(ctx.clone() + "\n"))?;
    if paths.claude_md.is_file() {
        let text = fs::read_to_string(&paths.claude_md)?;
        let new = match (text.find(CLAUDE_START), text.find(CLAUDE_END)) {
            (Some(start), Some(end)) => {
                format!(
                    "{}{}{}",
                    &text[..start],
                    ctx,
                    &text[end + CLAUDE_END.len()..]
                )
            }
            _ => format!("{}\n\n{ctx}\n", text.trim_end_matches('\n')),
        };
        if new != text {
            backup_file(paths, &paths.claude_md, Some(&batch))?;
            atomic_write(&paths.claude_md, &new)?;
            applied.push((
                paths.claude_md.clone(),
                "context".to_string(),
                json!("updated"),
            ));
        }
    }
    if !batch.join("manifest.json").is_file() {
        fs::remove_dir(&batch)?;
    }
    for (path, knob, _new) in &applied {
        writeln!(out, "  applied: {} ({knob})", path.display())?;
    }
    writeln!(
        out,
        "Done. Review diff in ~/linux-config before committing."
    )?;
    Ok(0)
}
