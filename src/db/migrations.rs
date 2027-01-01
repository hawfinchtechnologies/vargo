//! Versioned reversible SQLite schema migrations for the local CAS index.

use rusqlite::{params, Connection};
use std::time::{SystemTime, UNIX_EPOCH};

pub const CURRENT_VERSION: i64 = 1;

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Returns the highest applied schema version (0 if uninitialized).
pub fn schema_version(conn: &Connection) -> Result<i64, String> {
    let exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("failed to inspect schema: {e}"))?;
    if exists == 0 {
        return Ok(0);
    }
    let ver: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |r| r.get(0),
        )
        .map_err(|e| format!("failed to query schema version: {e}"))?;
    Ok(ver)
}

/// Applies all pending forward migrations up to `CURRENT_VERSION`.
pub fn migrate_up(conn: &Connection) -> Result<(), String> {
    let current = schema_version(conn)?;
    if current > CURRENT_VERSION {
        return Err(format!(
            "database schema version {current} is newer than supported version {CURRENT_VERSION}"
        ));
    }
    if current < 1 {
        apply_v1_up(conn)?;
    }
    Ok(())
}

/// Reverts migrations down to `target_version` (e.g. 0 to roll back v1 cleanly).
pub fn migrate_down(conn: &Connection, target_version: i64) -> Result<(), String> {
    let current = schema_version(conn)?;
    if target_version < 0 || target_version > current {
        return Err(format!(
            "invalid rollback target {target_version} from version {current}"
        ));
    }
    if current >= 1 && target_version < 1 {
        apply_v1_down(conn)?;
    }
    Ok(())
}

fn apply_v1_up(conn: &Connection) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("failed to begin migration v1: {e}"))?;

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS cas_blobs (
            hash TEXT PRIMARY KEY,
            size_bytes INTEGER NOT NULL,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS cas_entries (
            cache_key TEXT PRIMARY KEY,
            crate_name TEXT NOT NULL,
            manifest_path TEXT NOT NULL,
            last_used_at INTEGER NOT NULL,
            hit_count INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS entry_blobs (
            cache_key TEXT NOT NULL REFERENCES cas_entries(cache_key) ON DELETE CASCADE,
            blob_hash TEXT NOT NULL REFERENCES cas_blobs(hash),
            PRIMARY KEY (cache_key, blob_hash)
        );
        CREATE TABLE IF NOT EXISTS build_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            subcmd TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            duration_ms INTEGER NOT NULL,
            hits INTEGER NOT NULL,
            misses INTEGER NOT NULL,
            linker TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_cas_entries_lru ON cas_entries(last_used_at);
        CREATE INDEX IF NOT EXISTS idx_entry_blobs_hash ON entry_blobs(blob_hash);",
    )
    .map_err(|e| format!("migration v1 up failed: {e}"))?;

    tx.execute(
        "INSERT OR REPLACE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
        params![1_i64, now_unix()],
    )
    .map_err(|e| format!("failed to record migration v1: {e}"))?;

    tx.commit()
        .map_err(|e| format!("failed to commit migration v1: {e}"))
}

fn apply_v1_down(conn: &Connection) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("failed to begin rollback v1: {e}"))?;

    tx.execute_batch(
        "DROP INDEX IF EXISTS idx_entry_blobs_hash;
        DROP INDEX IF EXISTS idx_cas_entries_lru;
        DROP TABLE IF EXISTS build_runs;
        DROP TABLE IF EXISTS entry_blobs;
        DROP TABLE IF EXISTS cas_entries;
        DROP TABLE IF EXISTS cas_blobs;
        DELETE FROM schema_migrations WHERE version = 1;",
    )
    .map_err(|e| format!("migration v1 down failed: {e}"))?;

    tx.commit()
        .map_err(|e| format!("failed to commit rollback v1: {e}"))
}
