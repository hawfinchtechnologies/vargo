//! Atomic CAS store path with read-only blob hardening (`M3`, `L1`, `H3`).

use crate::cas::depfile::read_and_parse_depfile_full;
use crate::cas::key::{hash_env_var_state, hash_file, KeyContext};
use crate::cas::link::{
    atomic_write_private, remove_file_force, set_readonly_blob_perms, validate_artifact_name,
    validate_hex_digest,
};
use crate::cas::manifest::{serialize_manifest, BlobRef, CachedEntry, EnvDep, ExtraDep};
use crate::cas::{normalize_tokens, purge_entry, redact_depfile_env_values, register_env_variant};
use crate::db::CasDb;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Stores compiled crate artifacts, normalized `.d` files, extra `.d` file & env dep hashes,
/// and stdout/stderr into the CAS and updates the SQLite WAL index.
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
    let mut env_map: BTreeMap<String, String> = BTreeMap::new();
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
            if let Ok(parsed) = read_and_parse_depfile_full(&full) {
                for dep in parsed.files {
                    record_extra_dep(
                        &dep,
                        src_parent,
                        &ctx.out_dir,
                        build_out_dir.as_deref(),
                        &mut extra_map,
                    );
                }
                for env_name in parsed.env_deps {
                    env_map.insert(env_name.clone(), hash_env_var_state(&env_name));
                }
            }
            if let Ok(raw) = fs::read_to_string(&full) {
                let redacted = redact_depfile_env_values(&raw);
                let norm = normalize_tokens(&redacted, &ctx.out_dir, build_out_dir.as_deref());
                entry.texts.push((name.clone(), norm.into_bytes()));
            }
        } else {
            let (blob_hash, size) = hash_file(&full)
                .map_err(|e| format!("E4001: failed to hash compiled artifact: {e}"))?;
            let blob_path = cas_dir.join("blobs").join(&blob_hash);
            if !blob_path.exists() {
                let tmp = cas_dir.join("tmp").join(format!("b_{pid}_{blob_hash}"));
                let _ = remove_file_force(&tmp);
                if fs::hard_link(&full, &tmp).is_err() {
                    fs::copy(&full, &tmp)
                        .map_err(|e| format!("E4001: failed to stage cache blob: {e}"))?;
                }
                match fs::rename(&tmp, &blob_path) {
                    Ok(()) => {
                        let _ = set_readonly_blob_perms(&blob_path);
                    }
                    Err(e) => {
                        let _ = remove_file_force(&tmp);
                        if !blob_path.exists() {
                            return Err(format!("E4001: failed to commit cache blob: {e}"));
                        }
                    }
                }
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
    entry.env_deps = env_map
        .into_iter()
        .map(|(name, hash)| EnvDep { name, hash })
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
    // When `# env-dep:` variables exist, store under a bounded variant key indexed by
    // `<base_key>.envkeys` (`MAX_ENV_VARIANTS`), evicting oldest variants if exceeded (`N3`, `R1`).
    let storage_key = if entry.env_deps.is_empty() {
        ctx.key.clone()
    } else {
        let env_names: Vec<String> = entry.env_deps.iter().map(|e| e.name.clone()).collect();
        let (variant_key, evicted) = register_env_variant(cas_dir, &ctx.key, &env_names)?;
        for old_key in evicted {
            purge_entry(cas_dir, db, &old_key);
        }
        variant_key
    };
    let manifest_rel = format!("entries/{storage_key}.manifest");
    let manifest_dst = cas_dir.join(&manifest_rel);
    atomic_write_private(&cas_dir.join("tmp"), &manifest_dst, "m", &wire)
        .map_err(|e| format!("E4001: failed to write cache manifest: {e}"))?;

    if let Some(db) = db {
        db.record_entry(&storage_key, &ctx.crate_name, &manifest_rel, &db_blobs)?;
    }
    Ok(())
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
