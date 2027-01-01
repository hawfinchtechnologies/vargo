//! Verified CAS restore path (`SEC-001`, `SEC-002`, `H3`).

use crate::cas::key::{hash_env_var_state, hash_file};
use crate::cas::link::{
    hardlink_or_copy, remove_file_force, validate_artifact_name, validate_hex_digest,
    verify_dir_confinement,
};
use crate::cas::manifest::CachedEntry;
use crate::cas::{restore_depfile_env_values, rewrite_tokens};
use std::fs;
use std::path::Path;

/// Verifies extra `.d` file deps, `# env-dep:` hashes (`H3`), and BLAKE3 integrity of every blob
/// (`SEC-001`), then restores artifacts into `out_dir` with strict path confinement (`SEC-002`).
pub fn restore_verified(cas_dir: &Path, out_dir: &str, entry: &CachedEntry) -> Result<(), String> {
    // 1. Verify all secondary `.d` file dependencies (`include_bytes!`, `include_str!`, etc.).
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

    // 2. Verify all tracked `# env-dep:` variables by re-hashing current presence + value (`H3`).
    for env_dep in &entry.env_deps {
        let actual = hash_env_var_state(&env_dep.name);
        if actual != env_dep.hash {
            return Err("E3001: tracked environment dependency changed".to_string());
        }
    }

    // 3. Verify every cached blob's size and BLAKE3 digest BEFORE restoring anything.
    for blob in &entry.blobs {
        validate_artifact_name(&blob.name)?;
        validate_hex_digest(&blob.hash)?;
        let src = cas_dir.join("blobs").join(&blob.hash);
        let meta =
            fs::symlink_metadata(&src).map_err(|_| "E3001: cached blob missing".to_string())?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            let _ = remove_file_force(&src);
            return Err("E3001: cached blob is not a regular file".to_string());
        }
        if meta.len() != blob.size {
            let _ = remove_file_force(&src);
            return Err("E3001: cached blob size mismatch".to_string());
        }
        let (actual, _) = hash_file(&src).map_err(|_| {
            let _ = remove_file_force(&src);
            "E3001: failed to hash cached blob".to_string()
        })?;
        if actual != blob.hash {
            let _ = remove_file_force(&src);
            return Err("E3001: cached blob integrity mismatch".to_string());
        }
    }

    // 4. Restore verified blobs via atomic hardlink (or copy fallback) with confinement checks.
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

    // 5. Restore text `.d` files with normalized paths rewritten for the current target dir.
    let build_out_dir = std::env::var("OUT_DIR").ok();
    for (name, bytes) in &entry.texts {
        validate_artifact_name(name)?;
        let dst = out_path.join(name);
        verify_dir_confinement(out_path, &dst)?;
        let rewritten = restore_depfile_env_values(&rewrite_tokens(
            &String::from_utf8_lossy(bytes),
            out_dir,
            build_out_dir.as_deref(),
        ));
        fs::write(&dst, rewritten.as_bytes())
            .map_err(|e| format!("E4001: failed to restore depfile: {e}"))?;
    }

    Ok(())
}
