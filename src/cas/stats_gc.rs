//! Inode-deduplicated disk statistics and SQLite-backed LRU / full garbage collection.

use crate::cas::link::{
    ensure_cas_layout, remove_file_force, set_private_file_perms, validate_hex_digest,
};
use crate::cas::{read_envkeys_index, write_envkeys_index, EnvKeysIndex};
use crate::db::{CasDb, DB_FILENAME};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskStats {
    pub logical_bytes: u64,
    pub physical_bytes: u64,
    pub files: u64,
    pub unique_inodes: u64,
    pub saved_pct: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcReport {
    pub entries_removed: usize,
    pub blobs_removed: usize,
    pub bytes_freed: u64,
    pub remaining_bytes: u64,
}

/// Computes deduplicated disk usage across `dirs` using `(dev, ino)` pairs on Unix.
pub fn compute_disk_stats(dirs: &[PathBuf]) -> DiskStats {
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut logical = 0u64;
    let mut physical = 0u64;
    let mut files = 0u64;

    for dir in dirs {
        walk_dir_stats(dir, &mut seen, &mut logical, &mut physical, &mut files);
    }

    let saved_pct = if logical > 0 {
        ((logical.saturating_sub(physical)) as f64 / logical as f64) * 100.0
    } else {
        0.0
    };

    DiskStats {
        logical_bytes: logical,
        physical_bytes: physical,
        files,
        unique_inodes: seen.len() as u64,
        saved_pct,
    }
}

fn walk_dir_stats(
    dir: &Path,
    seen: &mut HashSet<(u64, u64)>,
    logical: &mut u64,
    physical: &mut u64,
    files: &mut u64,
) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            walk_dir_stats(&p, seen, logical, physical, files);
        } else if meta.is_file() {
            *files += 1;
            let len = meta.len();
            *logical = logical.saturating_add(len);
            let key = file_identity(&meta, *files);
            if seen.insert(key) {
                *physical = physical.saturating_add(len);
            }
        }
    }
}

fn file_identity(meta: &fs::Metadata, fallback_seq: u64) -> (u64, u64) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = fallback_seq;
        (meta.dev(), meta.ino())
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        (0, fallback_seq)
    }
}

/// Evicts least-recently-used CAS entries and their orphaned blobs until blob storage
/// fits within `max_bytes`.
pub fn gc_lru(cas_dir: &Path, max_bytes: u64) -> Result<GcReport, String> {
    ensure_cas_layout(cas_dir)?;
    let db = CasDb::open(cas_dir)?;
    let blobs_dir = cas_dir.join("blobs");

    let mut current_bytes = compute_disk_stats(std::slice::from_ref(&blobs_dir)).physical_bytes;
    let mut report = GcReport {
        remaining_bytes: current_bytes,
        ..GcReport::default()
    };

    if current_bytes <= max_bytes {
        sweep_orphan_envkeys(cas_dir);
        return Ok(report);
    }

    let lru = db.list_entries_lru()?;
    for item in lru {
        if current_bytes <= max_bytes {
            break;
        }
        if validate_hex_digest(&item.cache_key).is_ok() {
            let mpath = cas_dir
                .join("entries")
                .join(format!("{}.manifest", item.cache_key));
            let _ = fs::remove_file(mpath);
        }
        let orphans = db.delete_entry(&item.cache_key)?;
        report.entries_removed += 1;
        for (hash, size) in orphans {
            if validate_hex_digest(&hash).is_ok() {
                let bpath = blobs_dir.join(&hash);
                let disk_sz = fs::symlink_metadata(&bpath)
                    .map(|m| m.len())
                    .unwrap_or(size);
                if remove_file_force(&bpath).is_ok() {
                    report.blobs_removed += 1;
                    report.bytes_freed = report.bytes_freed.saturating_add(disk_sz);
                    current_bytes = current_bytes.saturating_sub(disk_sz);
                }
            }
        }
    }

    sweep_orphan_envkeys(cas_dir);
    report.remaining_bytes = current_bytes;
    Ok(report)
}

/// Removes orphan `*.envkeys` index files in `entries/` whose tracked variant manifests no longer
/// exist on disk (and prunes evicted variant references from still-live `.envkeys` files) (`R2`).
pub fn sweep_orphan_envkeys(cas_dir: &Path) -> usize {
    let entries_dir = cas_dir.join("entries");
    let Ok(rd) = fs::read_dir(&entries_dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for item in rd.flatten() {
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(base_key) = fname.strip_suffix(".envkeys") else {
            continue;
        };
        if validate_hex_digest(base_key).is_err() {
            let _ = remove_file_force(&path);
            removed += 1;
            continue;
        }
        let Some(idx) = read_envkeys_index(&path) else {
            let _ = remove_file_force(&path);
            removed += 1;
            continue;
        };
        let live_variants: Vec<String> = idx
            .variants
            .iter()
            .filter(|v| entries_dir.join(format!("{v}.manifest")).is_file())
            .cloned()
            .collect();
        let base_manifest_live = entries_dir.join(format!("{base_key}.manifest")).is_file();
        if live_variants.is_empty() && !base_manifest_live {
            if remove_file_force(&path).is_ok() {
                removed += 1;
            }
        } else if live_variants.len() != idx.variants.len() {
            let updated = EnvKeysIndex {
                names: idx.names,
                variants: live_variants,
            };
            let _ = write_envkeys_index(cas_dir, base_key, &updated);
        }
    }
    removed
}

/// Completely wipes all CAS blobs, manifests, locks, temp files, and the SQLite index (`PRV-003`).
pub fn gc_all(cas_dir: &Path) -> Result<(), String> {
    if !cas_dir.exists() {
        return Ok(());
    }
    let meta = fs::symlink_metadata(cas_dir)
        .map_err(|e| format!("E4001: failed to inspect cache directory: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("E5001: refusing to wipe symbolic link cache path".to_string());
    }

    for sub in ["blobs", "entries", "locks", "tmp"] {
        let p = cas_dir.join(sub);
        if p.exists() {
            make_tree_writable(&p);
            fs::remove_dir_all(&p)
                .map_err(|e| format!("E4001: failed to remove cache subdirectory: {e}"))?;
        }
    }
    for fname in [
        DB_FILENAME,
        "index.db-wal",
        "index.db-shm",
        "hits.log",
        "misses.log",
    ] {
        let p = cas_dir.join(fname);
        if p.exists() {
            let _ = remove_file_force(&p);
        }
    }
    Ok(())
}

fn make_tree_writable(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            make_tree_writable(&p);
        } else if meta.is_file() {
            let _ = set_private_file_perms(&p);
        }
    }
}
