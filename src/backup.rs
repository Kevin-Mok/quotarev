//! Backups, atomic writes and the change log.
//!
//! Ports Python `atomic_write`, `new_backup_batch`, `backup_file` and
//! `log_change` from `dot_local/bin/executable_ai-pace`. The Python module
//! constants `BACKUP_DIR`, `HISTORY_FILE` and `STATE_DIR` become
//! `paths.state_dir`, so a test home never touches `~/.cache/ai-pace`.
//!
//! The `*_at` variants take an explicit clock for deterministic tests; the
//! plain functions use `Utc::now()` exactly as Python does.
//! owned by card backup

use crate::paths::Paths;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Python `atomic_write`: create the parent directories, write
/// `<path>.tmp`, then rename it over `path`.
pub fn atomic_write(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let tmp = tmp_path(path);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut raw = path.as_os_str().to_owned();
    raw.push(".tmp");
    PathBuf::from(raw)
}

/// The `<state_dir>/backups` directory every batch lives under.
pub fn backup_dir(paths: &Paths) -> PathBuf {
    paths.state_dir.join("backups")
}

/// The `<state_dir>/history.jsonl` change log.
pub fn history_file(paths: &Paths) -> PathBuf {
    paths.state_dir.join("history.jsonl")
}

/// Python `new_backup_batch`: a fresh `<state_dir>/backups/<stamp>` directory.
pub fn new_backup_batch(paths: &Paths) -> io::Result<PathBuf> {
    new_backup_batch_at(paths, Utc::now())
}

/// `new_backup_batch` with an injected clock.
pub fn new_backup_batch_at(paths: &Paths, now: DateTime<Utc>) -> io::Result<PathBuf> {
    let backups = backup_dir(paths);
    fs::create_dir_all(&backups)?;
    let base = batch_stamp(now);
    let mut stamp = base.clone();
    let mut n: u32 = 0;
    while backups.join(&stamp).exists() {
        n += 1;
        stamp = format!("{base}-{n}");
    }
    let batch = backups.join(&stamp);
    fs::create_dir(&batch)?;
    Ok(batch)
}

/// Python `datetime.strftime("%Y%m%dT%H%M%S%fZ")`, where Python `%f` is the
/// six-digit microsecond field.
fn batch_stamp(now: DateTime<Utc>) -> String {
    format!(
        "{}{:06}Z",
        now.format("%Y%m%dT%H%M%S"),
        now.timestamp_subsec_micros()
    )
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Manifest {
    #[serde(default)]
    files: Vec<ManifestEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ManifestEntry {
    path: String,
    backup: String,
    existed: bool,
}

/// Python `backup_file`: copy `path` into `batch` (a new batch when `None`),
/// record it in `manifest.json`, and return the backup path. An unchanged
/// `path` in the same batch returns its recorded path without copying again.
pub fn backup_file(paths: &Paths, path: &Path, batch: Option<&Path>) -> io::Result<PathBuf> {
    let batch = match batch {
        Some(batch) => batch.to_path_buf(),
        None => new_backup_batch(paths)?,
    };
    fs::create_dir_all(&batch)?;
    let manifest_path = batch.join("manifest.json");
    // Python treats an unreadable or unparsable manifest as `{"files": []}`.
    let mut manifest: Manifest = match fs::read_to_string(&manifest_path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => Manifest::default(),
    };
    let path_text = path.to_string_lossy().into_owned();
    if let Some(entry) = manifest.files.iter().find(|entry| entry.path == path_text) {
        return Ok(batch.join(&entry.backup));
    }
    let backup = manifest.files.len().to_string();
    let dst = batch.join(&backup);
    let existed = path.is_file();
    if existed {
        fs::copy(path, &dst)?;
    }
    manifest.files.push(ManifestEntry {
        path: path_text,
        backup,
        existed,
    });
    let text = serde_json::to_string_pretty(&manifest).map_err(io::Error::other)? + "\n";
    atomic_write(&manifest_path, &text)?;
    Ok(dst)
}

/// Python `log_change`: append one JSON object to `<state_dir>/history.jsonl`.
pub fn log_change(paths: &Paths, knob: &str, path: &Path, detail: &Value) -> io::Result<()> {
    log_change_at(paths, Utc::now(), knob, path, detail)
}

/// `log_change` with an injected clock.
pub fn log_change_at(
    paths: &Paths,
    now: DateTime<Utc>,
    knob: &str,
    path: &Path,
    detail: &Value,
) -> io::Result<()> {
    fs::create_dir_all(&paths.state_dir)?;
    let line = serde_json::json!({
        "ts": iso_ts(now),
        "knob": knob,
        "path": path.to_string_lossy(),
        "detail": detail,
    });
    let mut text = serde_json::to_string(&line).map_err(io::Error::other)?;
    text.push('\n');
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(history_file(paths))?
        .write_all(text.as_bytes())
}

/// Python `datetime.isoformat()` for an aware UTC value: microseconds appear
/// only when non-zero, and the offset is always `+00:00`.
fn iso_ts(now: DateTime<Utc>) -> String {
    let timespec = if now.timestamp_subsec_micros() == 0 {
        SecondsFormat::Secs
    } else {
        SecondsFormat::Micros
    };
    now.to_rfc3339_opts(timespec, false)
}
