//! RED-first test for card `usage-opencode`: `cache::refresh` keeps the
//! incremental OpenCode usage cache consistent with a full parse.
//!
//! Every case builds its own SQLite database and state directory under
//! `std::env::temp_dir()`; nothing here reads or writes the live
//! `~/.local/share/opencode/opencode.db` or `~/.cache/ai-pace/`.
//!
//! The last test is the card `usage-rows` parity check: rows fed from the cache
//! reproduce the database-direct loaders for every committed fixture database.

mod common;

use ai_pace_rust::cache;
use ai_pace_rust::paths::Paths;
use ai_pace_rust::quota;
use ai_pace_rust::types::UsageRow;
use ai_pace_rust::usage::{self, RowPred};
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
        "ai-pace-rust-cache-{tag}-{}-{counter}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let db = dir.join("opencode.db");
    let state = dir.join("state");
    let paths = Paths {
        home: dir.clone(),
        lc: dir.join("linux-config"),
        src_root: dir.join("src-root"),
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
    kimi_row_cost(id, created_ms, input, 0.0)
}

/// A Kimi row carrying the database's own recorded `cost`.
fn kimi_row_cost(id: &str, created_ms: i64, input: i64, cost: f64) -> RawRow {
    let data = format!(
        "{{\"model\": {{\"providerID\": \"opencode-go\", \"id\": \"kimi-k3.1-pro\"}}, \
         \"tokens\": {{\"input\": {input}, \"output\": 100, \"reasoning\": 0, \
         \"cache\": {{\"read\": 0, \"write\": 0}}}}, \"cost\": {cost}}}"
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

/// Card `kimi-cost`: the all-time Kimi map keeps each row's recorded database
/// cost, so a real `cost` on a Kimi row survives the cache round-trip.
#[test]
fn kimi_cost_survives_the_cache() {
    let now = now_ms();
    let fx = fixture("kimi-cost");
    write_db(
        &fx.paths.opencode_db,
        &[kimi_row_cost("k1", now - 3_600_000, 1000, 0.25)],
    );
    let file = cache::refresh_all(&fx.paths, now);
    assert_eq!(file.kimi_all_time.len(), 1, "one Kimi row in the map");

    let cached_spend = usage::kimi_all_time_from_map(&file.kimi_all_time);
    assert_eq!(
        cached_spend.db_cost, 0.25,
        "the recorded Kimi cost survives the cache"
    );
    assert_eq!(cached_spend.total_tokens, 1100, "1000 input + 100 output");
    assert_eq!(
        cached_spend.steps, 1,
        "one step per Kimi row id in the map"
    );
    assert_eq!(
        cached_spend,
        usage::kimi_all_time(&fx.paths.opencode_db).expect("kimi all time is readable"),
        "the cache-fed total equals the database-direct total"
    );
}

/// Card `kimi-cost`: a cache written by the previous schema is rebuilt from
/// scratch rather than mis-read.
#[test]
fn older_schema_cache_is_rebuilt() {
    let now = now_ms();
    let fx = fixture("kimi-cost-schema");
    write_db(
        &fx.paths.opencode_db,
        &[kimi_row_cost("k1", now - 3_600_000, 1000, 0.25)],
    );
    std::fs::create_dir_all(&fx.paths.state_dir).expect("create state dir");
    std::fs::write(
        cache::cache_path(&fx.paths),
        b"{\"schema\":1,\"db_path\":\"\",\"watermark_ms\":0,\"reconciled_ms\":0,\
          \"rows\":[],\"kimi_all_time\":{\"k1\":{\"input\":1000}},\"kimi_checked_ms\":0}",
    )
    .expect("write schema 1 cache");

    let file = cache::refresh_all(&fx.paths, now);
    assert_eq!(file.schema, cache::SCHEMA, "the cache is rewritten at the new schema");
    assert_eq!(file.kimi_all_time.len(), 1, "the Kimi map is rebuilt");
    assert_eq!(
        usage::kimi_all_time_from_map(&file.kimi_all_time).db_cost,
        0.25,
        "a schema mismatch cannot keep a stale token-only map"
    );
}

/// `tests/golden/gen.py`'s `FIXTURE_NOW.timestamp()`.
const GOLDEN_NOW: f64 = 1_797_361_200.0;

/// The committed fixture databases under `tests/golden/fixtures/`.
const GOLDEN_FIXTURES: &[&str] = &[
    "empty",
    "rolling",
    "opendesign",
    "kimi",
    "free-limit",
    "malformed",
];

/// Copies one golden fixture database into a throwaway state tree.
fn golden_fixture(name: &str) -> (Fixture, String) {
    let fx = fixture(name);
    let label = format!("fixtures/{name}.db");
    std::fs::copy(common::golden_dir().join(&label), &fx.paths.opencode_db)
        .expect("copy fixture database");
    (fx, label)
}

/// Card `usage-rows`: every `_from_rows` reducer fed from `read_rows` equals its
/// database-direct twin, and so do the cache-fed loaders.
#[test]
fn cached_rows_reproduce_the_database_direct_loaders() {
    let now = GOLDEN_NOW;
    let now_ms = (now * 1000.0) as i64;
    for name in GOLDEN_FIXTURES {
        let (fx, label) = golden_fixture(name);
        let db = &fx.paths.opencode_db;
        let all_rows = usage::read_rows(db, i64::MIN, RowPred::All);

        assert_eq!(
            usage::workload_from_rows(now, &all_rows, &label),
            usage::workload(now, db, &label),
            "{name}: workload_from_rows"
        );
        assert_eq!(
            usage::go_flash_spend_from_rows(now, &all_rows, &label),
            usage::go_flash_spend(now, db, &label),
            "{name}: go_flash_spend_from_rows"
        );
        assert_eq!(
            usage::opendesign_spend_from_rows(now, &all_rows, &label),
            usage::opendesign_spend(now, db, &label),
            "{name}: opendesign_spend_from_rows"
        );

        let file = cache::refresh_all(&fx.paths, now_ms);
        assert_same_rows(&file.rows, &full_parse(db, now_ms), name);
        assert_eq!(
            usage::workload_from_rows(now, &file.rows, &label),
            usage::workload(now, db, &label),
            "{name}: cached workload"
        );
        assert_eq!(
            usage::go_flash_spend_from_rows(now, &file.rows, &label),
            usage::go_flash_spend(now, db, &label),
            "{name}: cached go flash"
        );
        assert_eq!(
            usage::opendesign_spend_from_rows(now, &file.rows, &label),
            usage::opendesign_spend(now, db, &label),
            "{name}: cached opendesign"
        );
        assert_eq!(
            usage::kimi_all_time_from_map(&file.kimi_all_time),
            usage::kimi_all_time(db).expect("kimi all time is readable"),
            "{name}: kimi_all_time_from_map"
        );
    }
}

/// Card `free-quota-rows`: the persisted cache carries `finish`/`error`, so
/// the row-based quota reducer verdict equals the database-direct twin.
#[test]
fn persisted_cache_rows_reproduce_the_database_direct_quota() {
    let now = GOLDEN_NOW;
    let now_ms = (now * 1000.0) as i64;
    for name in GOLDEN_FIXTURES {
        let (fx, _) = golden_fixture(name);
        let db = &fx.paths.opencode_db;
        cache::refresh_all(&fx.paths, now_ms);
        let cached = cache::read_cache(&fx.paths).expect("cache written by refresh_all");
        assert_eq!(
            quota::detect_free_quota_from_rows(now, &cached.rows),
            quota::detect_free_quota(now, Some(db.as_path())),
            "{name}: cached quota"
        );
    }
}
/// A mirror that no longer matches the JSON file must not hide an external
/// edit or corruption.
#[test]
fn stale_binary_mirror_falls_back_to_json() {
    let now = now_ms();
    let fx = fixture("mirror-stale");
    write_db(
        &fx.paths.opencode_db,
        &[go_flash_row("a", now - 60_000, 100)],
    );
    cache::refresh_all(&fx.paths, now);
    assert!(cache::read_cache(&fx.paths).is_some(), "fast mirror reads");

    std::fs::write(cache::cache_path(&fx.paths), b"{not json").expect("overwrite json");
    assert!(
        cache::read_cache(&fx.paths).is_none(),
        "changed JSON invalidates the mirror"
    );
}
