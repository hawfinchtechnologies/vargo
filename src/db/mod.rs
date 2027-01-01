//! SQLite WAL index for CAS LRU garbage collection, orphan blob tracking, and build metrics.

pub mod migrations;

use crate::cas::link::{ensure_secure_dir, set_private_file_perms};
use rusqlite::{params, Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DB_FILENAME: &str = "index.db";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LruEntry {
    pub cache_key: String,
    pub manifest_path: String,
    pub last_used_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRunRecord {
    pub subcmd: String,
    pub started_at: i64,
    pub duration_ms: i64,
    pub hits: i64,
    pub misses: i64,
    pub linker: String,
}

pub struct CasDb {
    conn: Connection,
    path: PathBuf,
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl CasDb {
    /// Opens `<cas_dir>/index.db` in WAL mode with `0600` permissions and applies migrations.
    pub fn open(cas_dir: &Path) -> Result<Self, String> {
        ensure_secure_dir(cas_dir)?;
        let db_path = cas_dir.join(DB_FILENAME);
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&db_path, flags)
            .map_err(|e| format!("E4001: failed to open index database: {e}"))?;
        let _ = set_private_file_perms(&db_path);

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;",
        )
        .map_err(|e| format!("E4001: failed to configure index database: {e}"))?;

        migrations::migrate_up(&conn)?;
        Ok(Self {
            conn,
            path: db_path,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Records a newly stored CAS entry and all its referenced blobs atomically.
    pub fn record_entry(
        &self,
        cache_key: &str,
        crate_name: &str,
        manifest_path: &str,
        blobs: &[(String, u64)],
    ) -> Result<(), String> {
        let ts = now_unix();
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("E4001: transaction start failed: {e}"))?;

        tx.execute(
            "INSERT INTO cas_entries (cache_key, crate_name, manifest_path, last_used_at, hit_count)
             VALUES (?1, ?2, ?3, ?4, 0)
             ON CONFLICT(cache_key) DO UPDATE SET
               crate_name = excluded.crate_name,
               manifest_path = excluded.manifest_path,
               last_used_at = excluded.last_used_at",
            params![cache_key, crate_name, manifest_path, ts],
        )
        .map_err(|e| format!("E4001: failed to upsert cache entry: {e}"))?;

        tx.execute(
            "DELETE FROM entry_blobs WHERE cache_key = ?1",
            params![cache_key],
        )
        .map_err(|e| format!("E4001: failed to reset entry blob links: {e}"))?;

        for (hash, size) in blobs {
            tx.execute(
                "INSERT OR IGNORE INTO cas_blobs (hash, size_bytes, created_at)
                 VALUES (?1, ?2, ?3)",
                params![hash, *size as i64, ts],
            )
            .map_err(|e| format!("E4001: failed to record blob metadata: {e}"))?;

            tx.execute(
                "INSERT OR IGNORE INTO entry_blobs (cache_key, blob_hash) VALUES (?1, ?2)",
                params![cache_key, hash],
            )
            .map_err(|e| format!("E4001: failed to link entry blob: {e}"))?;
        }

        tx.commit()
            .map_err(|e| format!("E4001: transaction commit failed: {e}"))
    }

    /// Updates `last_used_at` and increments `hit_count` for a cache hit.
    pub fn record_hit(&self, cache_key: &str) -> Result<(), String> {
        let ts = now_unix();
        self.conn
            .execute(
                "UPDATE cas_entries
                 SET last_used_at = ?1, hit_count = hit_count + 1
                 WHERE cache_key = ?2",
                params![ts, cache_key],
            )
            .map_err(|e| format!("E4001: failed to record cache hit: {e}"))?;
        Ok(())
    }

    /// Deletes a cache entry and returns any newly orphaned blob `(hash, size_bytes)` pairs.
    pub fn delete_entry(&self, cache_key: &str) -> Result<Vec<(String, u64)>, String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("E4001: transaction start failed: {e}"))?;

        tx.execute(
            "DELETE FROM cas_entries WHERE cache_key = ?1",
            params![cache_key],
        )
        .map_err(|e| format!("E4001: failed to delete cache entry: {e}"))?;

        let mut orphans = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT b.hash, b.size_bytes
                     FROM cas_blobs b
                     LEFT JOIN entry_blobs eb ON eb.blob_hash = b.hash
                     WHERE eb.blob_hash IS NULL",
                )
                .map_err(|e| format!("E4001: failed to query orphan blobs: {e}"))?;
            let rows = stmt
                .query_map([], |row| {
                    let h: String = row.get(0)?;
                    let sz: i64 = row.get(1)?;
                    Ok((h, sz.max(0) as u64))
                })
                .map_err(|e| format!("E4001: failed to iterate orphan blobs: {e}"))?;
            for row in rows {
                orphans.push(row.map_err(|e| format!("E4001: orphan row error: {e}"))?);
            }
        }

        for (hash, _) in &orphans {
            tx.execute("DELETE FROM cas_blobs WHERE hash = ?1", params![hash])
                .map_err(|e| format!("E4001: failed to prune orphan blob: {e}"))?;
        }

        tx.commit()
            .map_err(|e| format!("E4001: delete commit failed: {e}"))?;
        Ok(orphans)
    }

    /// Lists all cached entries ordered from least-recently used to most-recently used.
    pub fn list_entries_lru(&self) -> Result<Vec<LruEntry>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT cache_key, manifest_path, last_used_at
                 FROM cas_entries
                 ORDER BY last_used_at ASC, cache_key ASC",
            )
            .map_err(|e| format!("E4001: failed to prepare LRU query: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(LruEntry {
                    cache_key: row.get(0)?,
                    manifest_path: row.get(1)?,
                    last_used_at: row.get(2)?,
                })
            })
            .map_err(|e| format!("E4001: failed to run LRU query: {e}"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("E4001: LRU row error: {e}"))?);
        }
        Ok(out)
    }

    /// Records a completed CLI build run summary.
    pub fn record_build_run(
        &self,
        subcmd: &str,
        duration_ms: i64,
        hits: i64,
        misses: i64,
        linker: &str,
    ) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO build_runs (subcmd, started_at, duration_ms, hits, misses, linker)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![subcmd, now_unix(), duration_ms, hits, misses, linker],
            )
            .map_err(|e| format!("E4001: failed to record build run: {e}"))?;
        Ok(())
    }

    /// Returns `(entry_count, blob_count, total_hit_count)`.
    pub fn summary_counts(&self) -> Result<(i64, i64, i64), String> {
        let entries: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM cas_entries", [], |r| r.get(0))
            .map_err(|e| format!("E4001: failed to count entries: {e}"))?;
        let blobs: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM cas_blobs", [], |r| r.get(0))
            .map_err(|e| format!("E4001: failed to count blobs: {e}"))?;
        let hits: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(hit_count), 0) FROM cas_entries",
                [],
                |r| r.get(0),
            )
            .map_err(|e| format!("E4001: failed to sum hits: {e}"))?;
        Ok((entries, blobs, hits))
    }

    /// Returns the most recent build runs (newest first).
    pub fn recent_runs(&self, limit: i64) -> Result<Vec<BuildRunRecord>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT subcmd, started_at, duration_ms, hits, misses, linker
                 FROM build_runs
                 ORDER BY id DESC
                 LIMIT ?1",
            )
            .map_err(|e| format!("E4001: failed to prepare recent runs query: {e}"))?;
        let rows = stmt
            .query_map(params![limit], |row| {
                Ok(BuildRunRecord {
                    subcmd: row.get(0)?,
                    started_at: row.get(1)?,
                    duration_ms: row.get(2)?,
                    hits: row.get(3)?,
                    misses: row.get(4)?,
                    linker: row.get(5)?,
                })
            })
            .map_err(|e| format!("E4001: failed to query recent runs: {e}"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| format!("E4001: build run row error: {e}"))?);
        }
        Ok(out)
    }
}
