//! Database migration (up/down/re-up), LRU tracking, and SQL injection immunity (`TEST-SEC-009`).

mod common;

use common::EphemeralDir;
use vargo::db::migrations::{migrate_down, migrate_up, schema_version, CURRENT_VERSION};
use vargo::db::CasDb;

#[test]
fn migration_v1_up_down_and_reup() {
    let tmp = EphemeralDir::new("db_mig");
    let cas = tmp.path().join("cas");
    let db = CasDb::open(&cas).expect("open db");

    assert_eq!(schema_version(db.connection()).unwrap(), CURRENT_VERSION);

    // Idempotent second migrate_up.
    migrate_up(db.connection()).expect("idempotent migrate_up");
    assert_eq!(schema_version(db.connection()).unwrap(), 1);

    // Roll back v1 -> 0 cleanly.
    migrate_down(db.connection(), 0).expect("migrate_down to 0");
    assert_eq!(schema_version(db.connection()).unwrap(), 0);

    // Verify core tables were dropped.
    let count: i64 = db
        .connection()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('cas_blobs','cas_entries','entry_blobs','build_runs')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);

    // Re-apply v1 cleanly.
    migrate_up(db.connection()).expect("re-apply migrate_up");
    assert_eq!(schema_version(db.connection()).unwrap(), 1);
}

#[test]
fn lru_and_orphan_blob_cleanup() {
    let tmp = EphemeralDir::new("db_lru");
    let cas = tmp.path().join("cas");
    let db = CasDb::open(&cas).expect("open db");

    let shared_blob = "a".repeat(64);
    let unique_blob = "b".repeat(64);
    let key1 = "1".repeat(64);
    let key2 = "2".repeat(64);

    db.record_entry(
        &key1,
        "crate_a",
        "entries/1.manifest",
        &[(shared_blob.clone(), 100), (unique_blob.clone(), 200)],
    )
    .unwrap();
    db.record_entry(
        &key2,
        "crate_b",
        "entries/2.manifest",
        &[(shared_blob.clone(), 100)],
    )
    .unwrap();

    db.record_hit(&key2).unwrap();
    let (entries, blobs, hits) = db.summary_counts().unwrap();
    assert_eq!((entries, blobs, hits), (2, 2, 1));

    // Deleting key1 must orphan ONLY unique_blob, keeping shared_blob referenced by key2.
    let orphans = db.delete_entry(&key1).unwrap();
    assert_eq!(orphans, vec![(unique_blob, 200)]);

    // Deleting key2 now orphans shared_blob.
    let orphans2 = db.delete_entry(&key2).unwrap();
    assert_eq!(orphans2, vec![(shared_blob, 100)]);

    db.record_build_run("build", 42, 3, 1, "wild").unwrap();
    let runs = db.recent_runs(5).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].subcmd, "build");
    assert_eq!(runs[0].hits, 3);
    assert_eq!(runs[0].linker, "wild");
}

#[test]
fn test_sec_009_sql_injection_immunity() {
    let tmp = EphemeralDir::new("sec_sqli");
    let cas = tmp.path().join("cas");
    let db = CasDb::open(&cas).expect("open db");

    let payload = "'); DROP TABLE cas_entries; --";
    let key = "c".repeat(64);
    let blob = "d".repeat(64);

    db.record_entry(&key, payload, payload, &[(blob.clone(), 64)])
        .expect("parameterized insert handles SQLi payload safely");
    db.record_build_run(payload, 10, 1, 0, payload)
        .expect("parameterized build_run insert handles SQLi payload safely");

    let (entries, blobs, _) = db.summary_counts().expect("tables still intact");
    assert_eq!(entries, 1);
    assert_eq!(blobs, 1);

    let lru = db.list_entries_lru().expect("LRU query works");
    assert_eq!(lru.len(), 1);
    assert_eq!(lru[0].manifest_path, payload);
}
