//! RED-first test for card `usage-opencode`: `cache::refresh` keeps the
//! incremental OpenCode usage cache consistent with a full parse.
//!
//! Every case builds its own SQLite database and state directory under
//! `std::env::temp_dir()`; nothing here reads or writes the live
//! `~/.local/share/opencode/opencode.db` or `~/.cache/ai-pace/`.

use ai_pace_rs::cache;
use ai_pace_rs::paths::Paths;
use ai_pace_rs::types::UsageRow;
use ai_pace_rs::usage::{self, RowPred};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const DAY_MS: i64 = 86_400_000;

struct Fixture {
    paths: Paths,
}

fn fixture(tag: &str) -> Fixture {
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ai-pace-rs-cache-{tag}-{}-{counter}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let db = dir.join("opencode.db");
    let state = dir.join("state");
    let paths = Paths {
        home: dir.clone(),
        lc: dir.join("linux-config"),
        state_dir: state,
        opencode_db: db,
        claude_projects: dir.join("claude-projects"),
        opencode_live: dir.join("opencode.json"),
        opencode_src: dir.join("opencode-src.json"),
        claude_md: dir.join("CLAUDE.md"),
        codex_config: dir.join("config.toml"),
        codex_config_src: dir.join("config-src.toml"),
        opencode_bin: PathBuf::from("opencode"),
        quota_bin: PathBuf::from("quota-axi"),
        quota_file: None,
    };
    Fixture { paths }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_millis() as i64
}

/// One `session_message` row: `(id, created_ms, updated_ms, json data)`.
type RawRow = (String, i64, i64, String);

fn go_flash_row(id: &str, created_ms: i64, input: i64) -> RawRow {
    let data = format!(
        "{{\"model\": {{\"providerID\": \"opencode-go\", \"id\": \"deepseek-v4.1-flash\"}}, \
         \"tokens\": {{\"input\": {input}, \"output\": 10, \"reasoning\": 0, \
         \"cache\": {{\"read\": 0, \"write\": 0}}}}, \"cost\": 0}}"
    );
    (id.to_string(), created_ms, created_ms, data)
}

fn kimi_row(id: &str, created_ms: i64, input: i64) -> RawRow {
    let data = format!(
        "{{\"model\": {{\"providerID\": \"opencode-go\", \"id\": \"kimi-k3.1-pro\"}}, \
         \"tokens\": {{\"input\": {input}, \"output\": 100, \"reasoning\": 0, \
         \"cache\": {{\"read\": 0, \"write\": 0}}}}, \"cost\": 0}}"
    );
    (id.to_string(), created_ms, created_ms, data)
}

fn open_db(path: &Path) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(path).expect("open fixture db");
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_message (\
         id TEXT, time_created INTEGER, time_updated INTEGER, data TEXT)",
    )
    .expect("create session_message");
    db
}

fn insert_row(db: &rusqlite::Connection, row: &RawRow) {
    db.execute(
        "INSERT INTO session_message VALUES (?, ?, ?, ?)",
        rusqlite::params![row.0, row.1, row.2, row.3],
    )
    .expect("insert row");
}

fn write_db(path: &Path, rows: &[RawRow]) {
    let _ = std::fs::remove_file(path);
    let db = open_db(path);
    for row in rows {
        insert_row(&db, row);
    }
}

fn sorted_rows(rows: &[UsageRow]) -> Vec<&UsageRow> {
    let mut refs: Vec<&UsageRow> = rows.iter().collect();
    refs.sort_by(|left, right| left.id.cmp(&right.id));
    refs
}

fn assert_same_rows(actual: &[UsageRow], expected: &[UsageRow], tag: &str) {
    let actual = sorted_rows(actual);
    let expected = sorted_rows(expected);
    assert_eq!(actual.len(), expected.len(), "{tag}: row count differs");
    for (left, right) in actual.iter().zip(expected.iter()) {
        assert_eq!(*left, *right, "{tag}: row {} differs", left.id);
    }
}

/// The full parse the incremental cache must converge on: rows younger than
/// 32 days, plus the Kimi all-time map.
fn full_parse(db: &Path, now: i64) -> Vec<UsageRow> {
    usage::read_rows(db, now - 32 * DAY_MS, RowPred::All)
}

#[test]
fn cold_refresh_equals_full_parse() {
    let now = now_ms();
    let fx = fixture("cold");
    let rows = [
        go_flash_row("a", now - 3 * 3_600_000, 100),
        go_flash_row("b", now - 30 * 3_600_000, 200),
        kimi_row("k1", now - 2 * 3_600_000, 1000),
    ];
    write_db(&fx.paths.opencode_db, &rows);
    let cached = cache::refresh(&fx.paths, now);
    let expected = full_parse(&fx.paths.opencode_db, now);
    assert_same_rows(&cached, &expected, "cold");
}

#[test]
fn warm_refresh_after_append_equals_full_parse() {
    let now = now_ms();
    let fx = fixture("append");
    write_db(
        &fx.paths.opencode_db,
        &[go_flash_row("a", now - 3 * 3_600_000, 100)],
    );
    let first = cache::refresh(&fx.paths, now);
    assert_eq!(first.len(), 1);
    assert!(cache::read_cache(&fx.paths).is_some(), "cache file written");

    let db = rusqlite::Connection::open(&fx.paths.opencode_db).expect("open db");
    insert_row(&db, &go_flash_row("b", now - 1000, 400));
    drop(db);

    let warm = cache::refresh(&fx.paths, now + 2000);
    let expected = full_parse(&fx.paths.opencode_db, now + 2000);
    assert_same_rows(&warm, &expected, "append");
}

#[test]
fn reconciles_a_row_whose_time_updated_rises() {
    let now = now_ms();
    let fx = fixture("reconcile");
    let created = now - 2 * 3_600_000;
    write_db(&fx.paths.opencode_db, &[go_flash_row("a", created, 100)]);
    cache::refresh(&fx.paths, now);

    let changed = go_flash_row("a", created, 999);
    let db = rusqlite::Connection::open(&fx.paths.opencode_db).expect("open db");
    db.execute(
        "UPDATE session_message SET time_updated = ?, data = ? WHERE id = 'a'",
        rusqlite::params![now + 16_000, changed.3],
    )
    .expect("update row");
    drop(db);

    let reconciled = cache::refresh(&fx.paths, now + 16_000);
    assert_eq!(reconciled.len(), 1);
    assert_eq!(reconciled[0].tokens.input, 999, "reconcile saw the update");
}

#[test]
fn corrupt_cache_file_is_rebuilt() {
    let now = now_ms();
    let fx = fixture("corrupt");
    write_db(
        &fx.paths.opencode_db,
        &[
            go_flash_row("a", now - 60_000, 100),
            kimi_row("k", now - 60_000, 5),
        ],
    );
    std::fs::create_dir_all(&fx.paths.state_dir).expect("create state dir");
    std::fs::write(cache::cache_path(&fx.paths), b"{not json").expect("write corrupt cache");

    let rows = cache::refresh(&fx.paths, now);
    let expected = full_parse(&fx.paths.opencode_db, now);
    assert_same_rows(&rows, &expected, "corrupt");
}

#[test]
fn rows_past_the_window_are_dropped() {
    let now = now_ms();
    let fx = fixture("window");
    let stale = now - 33 * DAY_MS;
    write_db(
        &fx.paths.opencode_db,
        &[
            go_flash_row("old", stale, 100),
            go_flash_row("fresh", now - 3_600_000, 200),
        ],
    );
    let rows = cache::refresh(&fx.paths, now);
    assert_eq!(rows.len(), 1, "the 33-day-old row is dropped");
    assert_eq!(rows[0].id, "fresh");
}

#[test]
fn truncated_kimi_map_is_recounted_after_a_day() {
    let now = now_ms();
    let fx = fixture("kimi");
    write_db(
        &fx.paths.opencode_db,
        &[
            kimi_row("k1", now - 2 * 3_600_000, 1000),
            kimi_row("k2", now - 50 * 3_600_000, 2000),
        ],
    );
    let rows = cache::refresh(&fx.paths, now);
    assert_eq!(rows.len(), 2);
    let mut cache_file = cache::read_cache(&fx.paths).expect("cache exists");
    assert_eq!(cache_file.kimi_all_time.len(), 2, "both Kimi rows counted");

    cache_file.kimi_all_time.retain(|id, _| id == "k1");
    cache_file.kimi_checked_ms = now - DAY_MS - 1000;
    cache::write_cache(&fx.paths, &cache_file).expect("rewrite cache");

    cache::refresh(&fx.paths, now + 1000);
    let recounted = cache::read_cache(&fx.paths).expect("cache exists");
    assert_eq!(recounted.kimi_all_time.len(), 2, "Kimi map recounted");
}
