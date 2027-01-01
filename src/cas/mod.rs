//! Sound Hardlink CAS orchestration: verified restore (`SEC-001`, `SEC-002`) and atomic store.

pub mod depfile;
pub mod key;
pub mod link;
pub mod manifest;
pub mod stats_gc;

use crate::db::CasDb;
use depfile::read_and_parse_depfile;
use key::{hash_file, KeyContext};
use link::{
    atomic_write_private, hardlink_or_copy, validate_artifact_name, validate_hex_digest,
    verify_dir_confinement,
};
use manifest::{
    read_manifest_file, serialize_manifest, BlobRef, CachedEntry, ExtraDep, BUILD_OUT_DIR_TOKEN,
    OUT_DIR_TOKEN,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Loads a manifest by cache key from `<cas_dir>/entries/<key>.manifest`.
pub fn load_entry(cas_dir: &Path, cache_key: &str) -> Result<Option<CachedEntry>, String> {
    validate_hex_digest(cache_key)?;
    let path = cas_dir
        .join("entries")
        .join(format!("{cache_key}.manifest"));
    if !path.exists() {
        return Ok(None);
    }
    read_manifest_file(&path).map(Some)
}

/// Verifies extra `.d` dependencies and BLAKE3 integrity of every blob (`SEC-001`),
/// then restores artifacts into `out_dir` with strict path confinement (`SEC-002`).
pub fn restore_verified(cas_dir: &Path, out_dir: &str, entry: &CachedEntry) -> Result<(), String> {
    // 1. Verify all secondary `.d` dependencies (`include_bytes!`, `include_str!`, etc.).
    for dep in &entry.extra_deps {
        let p = Path::new(&dep.path);
        let meta = fs::symlink_metadata(p)
            .map_err(|_| "E3001: tracked extra dependency missing".to_string())?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err("E3001: tracked extra dependency is not a regular file".to_string());
        }
        let (actual, _) = hash_file(p)
            .map_err(|_| "E3001: failed to read tracked extra dependency".to_string())?;
        if actual != dep.hash {
            return Err("E3001: tracked extra dependency content changed".to_string());
        }
    }

    // 2. Verify every cached blob's size and BLAKE3 digest BEFORE restoring anything.
    for blob in &entry.blobs {
        validate_artifact_name(&blob.name)?;
        validate_hex_digest(&blob.hash)?;
        let src = cas_dir.join("blobs").join(&blob.hash);
        let meta =
            fs::symlink_metadata(&src).map_err(|_| "E3001: cached blob missing".to_string())?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            let _ = fs::remove_file(&src);
            return Err("E3001: cached blob is not a regular file".to_string());
        }
        if meta.len() != blob.size {
            let _ = fs::remove_file(&src);
            return Err("E3001: cached blob size mismatch".to_string());
        }
        let (actual, _) = hash_file(&src).map_err(|_| {
            let _ = fs::remove_file(&src);
            "E3001: failed to hash cached blob".to_string()
        })?;
        if actual != blob.hash {
            let _ = fs::remove_file(&src);
            return Err("E3001: cached blob integrity mismatch".to_string());
        }
    }

    // 3. Restore verified blobs via hardlink (or safe copy fallback) with confinement checks.
    let out_path = Path::new(out_dir);
    fs::create_dir_all(out_path)
        .map_err(|e| format!("E4001: failed to create output directory: {e}"))?;

    for blob in &entry.blobs {
        let src = cas_dir.join("blobs").join(&blob.hash);
        let dst = out_path.join(&blob.name);
        verify_dir_confinement(out_path, &dst)?;
        hardlink_or_copy(&src, &dst)
            .map_err(|e| format!("E4001: failed to restore artifact: {e}"))?;
    }

    // 4. Restore text `.d` files with normalized paths rewritten for the current target dir.
    let build_out_dir = std::env::var("OUT_DIR").ok();
    for (name, bytes) in &entry.texts {
        validate_artifact_name(name)?;
        let dst = out_path.join(name);
        verify_dir_confinement(out_path, &dst)?;
        let rewritten = rewrite_tokens(
            &String::from_utf8_lossy(bytes),
            out_dir,
            build_out_dir.as_deref(),
        );
        fs::write(&dst, rewritten.as_bytes())
            .map_err(|e| format!("E4001: failed to restore depfile: {e}"))?;
    }

    Ok(())
}

/// Stores compiled crate artifacts, normalized `.d` files, extra `.d` dep hashes, and
/// stdout/stderr into the CAS and updates the SQLite WAL index.
pub fn store_entry(
    cas_dir: &Path,
    db: Option<&CasDb>,
    ctx: &KeyContext,
    artifact_names: &[String],
    stdout: &[u8],
    stderr: &[u8],
) -> Result<(), String> {
    validate_hex_digest(&ctx.key)?;
    let out_path = Path::new(&ctx.out_dir);
    let build_out_dir = std::env::var("OUT_DIR").ok();
    let src_parent = Path::new(&ctx.src_file).parent();

    let mut entry = CachedEntry::default();
    let mut extra_map: BTreeMap<String, String> = BTreeMap::new();
    let mut db_blobs: Vec<(String, u64)> = Vec::new();
    let pid = std::process::id();

    for name in artifact_names {
        if validate_artifact_name(name).is_err() {
            continue;
        }
        let full = out_path.join(name);
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }

        if name.ends_with(".d") {
            if let Ok(deps) = read_and_parse_depfile(&full) {
                for dep in deps {
                    record_extra_dep(
                        &dep,
                        src_parent,
                        &ctx.out_dir,
                        build_out_dir.as_deref(),
                        &mut extra_map,
                    );
                }
            }
            if let Ok(raw) = fs::read_to_string(&full) {
                let norm = normalize_tokens(&raw, &ctx.out_dir, build_out_dir.as_deref());
                entry.texts.push((name.clone(), norm.into_bytes()));
            }
        } else {
            let (blob_hash, size) = hash_file(&full)
                .map_err(|e| format!("E4001: failed to hash compiled artifact: {e}"))?;
            let blob_path = cas_dir.join("blobs").join(&blob_hash);
            if !blob_path.exists() {
                let tmp = cas_dir.join("tmp").join(format!("b_{pid}_{blob_hash}"));
                let _ = fs::remove_file(&tmp);
                if fs::hard_link(&full, &tmp).is_err() {
                    fs::copy(&full, &tmp)
                        .map_err(|e| format!("E4001: failed to stage cache blob: {e}"))?;
                }
                let _ = fs::rename(&tmp, &blob_path);
                let _ = fs::remove_file(&tmp);
            }
            entry.blobs.push(BlobRef {
                name: name.clone(),
                hash: blob_hash.clone(),
                size,
            });
            db_blobs.push((blob_hash, size));
        }
    }

    entry.extra_deps = extra_map
        .into_iter()
        .map(|(path, hash)| ExtraDep { path, hash })
        .collect();
    entry.stdout = normalize_tokens(
        &String::from_utf8_lossy(stdout),
        &ctx.out_dir,
        build_out_dir.as_deref(),
    )
    .into_bytes();
    entry.stderr = normalize_tokens(
        &String::from_utf8_lossy(stderr),
        &ctx.out_dir,
        build_out_dir.as_deref(),
    )
    .into_bytes();

    let wire = serialize_manifest(&entry)?;
    let manifest_rel = format!("entries/{}.manifest", ctx.key);
    let manifest_dst = cas_dir.join(&manifest_rel);
    atomic_write_private(&cas_dir.join("tmp"), &manifest_dst, "m", &wire)
        .map_err(|e| format!("E4001: failed to write cache manifest: {e}"))?;

    if let Some(db) = db {
        let _ = db.record_entry(&ctx.key, &ctx.crate_name, &manifest_rel, &db_blobs);
    }
    Ok(())
}

/// Purges a corrupted or stale cache entry from disk and SQLite.
pub fn purge_entry(cas_dir: &Path, db: Option<&CasDb>, cache_key: &str) {
    if validate_hex_digest(cache_key).is_err() {
        return;
    }
    let manifest = cas_dir
        .join("entries")
        .join(format!("{cache_key}.manifest"));
    let _ = fs::remove_file(manifest);
    if let Some(db) = db {
        if let Ok(orphans) = db.delete_entry(cache_key) {
            for (hash, _) in orphans {
                if validate_hex_digest(&hash).is_ok() {
                    let _ = fs::remove_file(cas_dir.join("blobs").join(hash));
                }
            }
        }
    }
}

fn record_extra_dep(
    dep: &str,
    src_parent: Option<&Path>,
    out_dir: &str,
    build_out_dir: Option<&str>,
    out: &mut BTreeMap<String, String>,
) {
    let p = Path::new(dep);
    if dep.starts_with(out_dir) {
        return;
    }
    if let Some(bod) = build_out_dir {
        if !bod.is_empty() && dep.starts_with(bod) {
            return;
        }
    }
    // Files under `src/` with `.rs` extension are already hashed in the primary key.
    if p.extension().and_then(|e| e.to_str()) == Some("rs") {
        if let Some(sp) = src_parent {
            if p.starts_with(sp) {
                return;
            }
        }
    }
    if let Ok(meta) = fs::symlink_metadata(p) {
        if !meta.file_type().is_symlink() && meta.is_file() {
            if let Ok((digest, _)) = hash_file(p) {
                out.insert(dep.to_string(), digest);
            }
        }
    }
}

pub fn normalize_tokens(text: &str, out_dir: &str, build_out_dir: Option<&str>) -> String {
    let mut s = text.replace(out_dir, OUT_DIR_TOKEN);
    if let Some(bod) = build_out_dir {
        if !bod.is_empty() {
            s = s.replace(bod, BUILD_OUT_DIR_TOKEN);
        }
    }
    s
}

pub fn rewrite_tokens(text: &str, out_dir: &str, build_out_dir: Option<&str>) -> String {
    let mut s = text.replace(OUT_DIR_TOKEN, out_dir);
    if let Some(bod) = build_out_dir {
        if !bod.is_empty() {
            s = s.replace(BUILD_OUT_DIR_TOKEN, bod);
        }
    }
    s
}
