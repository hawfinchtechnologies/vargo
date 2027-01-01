//! Sound Hardlink CAS orchestration: verified restore (`SEC-001`, `SEC-002`) and atomic store.

pub mod depfile;
pub mod hash;
pub mod key;
pub mod link;
pub mod manifest;
pub mod restore;
pub mod stats_gc;
pub mod store;

pub use restore::restore_verified;
pub use store::store_entry;

use crate::cas::key::hash_env_var_state;
use crate::db::CasDb;
use link::{atomic_write_private, remove_file_force, validate_hex_digest};
use manifest::{read_manifest_file, CachedEntry, BUILD_OUT_DIR_TOKEN, OUT_DIR_TOKEN};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

const MAX_ENVKEYS_BYTES: u64 = 64 * 1024;
const MAX_ENVKEYS_COUNT: usize = 256;
pub const MAX_ENV_VARIANTS: usize = 8;
const VARIANT_LINE_PREFIX: &str = "#variant:";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EnvKeysIndex {
    pub names: Vec<String>,
    pub variants: Vec<String>,
}

/// Resolves the effective manifest key for `base_key`. When `<base_key>.envkeys` exists,
/// computes the BLAKE3 variant key from the observed `# env-dep:` variable names and their
/// current process values so toggling env vars hits each variant with zero churn (`N3`).
pub fn resolve_lookup_key(cas_dir: &Path, base_key: &str) -> String {
    if validate_hex_digest(base_key).is_err() {
        return base_key.to_string();
    }
    let envkeys_path = cas_dir.join("entries").join(format!("{base_key}.envkeys"));
    let Some(idx) = read_envkeys_index(&envkeys_path) else {
        return base_key.to_string();
    };
    if idx.names.is_empty() {
        return base_key.to_string();
    }
    compute_env_variant_key(base_key, &idx.names)
}

/// Computes a deterministic 64-char hex BLAKE3 variant key from `base_key` and sorted env var
/// names using only hashed env states (raw env values are never persisted) (`N3`, `SEC-004`).
pub fn compute_env_variant_key(base_key: &str, env_names: &[String]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"vargo-env-variant-v1\0");
    hasher.update(base_key.as_bytes());
    hasher.update(b"\0");
    for name in env_names {
        hasher.update(name.as_bytes());
        hasher.update(b"\0");
        hasher.update(hash_env_var_state(name).as_bytes());
        hasher.update(b"\0");
    }
    hasher.finalize().to_hex().to_string()
}

/// Reads an existing `<base_key>.envkeys` file (symlink-safe, bounded) returning sorted env names
/// and ordered tracked variant keys (`N3`, `R1`, `R2`).
pub fn read_envkeys_index(path: &Path) -> Option<EnvKeysIndex> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_ENVKEYS_BYTES {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(meta.len().min(4096) as usize);
    file.take(MAX_ENVKEYS_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_ENVKEYS_BYTES {
        return None;
    }
    let text = String::from_utf8(buf).ok()?;
    let mut set = BTreeSet::new();
    let mut variants = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(vkey) = trimmed.strip_prefix(VARIANT_LINE_PREFIX) {
            if validate_hex_digest(vkey).is_ok() && !variants.iter().any(|v| v == vkey) {
                variants.push(vkey.to_string());
            }
            continue;
        }
        if !trimmed.is_empty()
            && !trimmed.starts_with('#')
            && !trimmed.contains('\0')
            && !trimmed.contains('=')
        {
            set.insert(trimmed.to_string());
            if set.len() >= MAX_ENVKEYS_COUNT {
                break;
            }
        }
    }
    Some(EnvKeysIndex {
        names: set.into_iter().collect(),
        variants,
    })
}

/// Writes a normalized `EnvKeysIndex` (env names and tracked variant hashes only, never values)
/// atomically to `<base_key>.envkeys` (`N3`, `R1`, `SEC-004`).
pub fn write_envkeys_index(
    cas_dir: &Path,
    base_key: &str,
    index: &EnvKeysIndex,
) -> Result<(), String> {
    validate_hex_digest(base_key)?;
    let envkeys_path = cas_dir.join("entries").join(format!("{base_key}.envkeys"));
    let mut lines: Vec<String> = index.names.clone();
    for v in &index.variants {
        if validate_hex_digest(v).is_ok() {
            lines.push(format!("{VARIANT_LINE_PREFIX}{v}"));
        }
    }
    let payload = lines.join("\n");
    atomic_write_private(
        &cas_dir.join("tmp"),
        &envkeys_path,
        "ek",
        payload.as_bytes(),
    )
    .map_err(|e| format!("E4001: failed to write envkeys index: {e}"))
}

/// Merges `env_names` into `<base_key>.envkeys`, computes the variant key, enforces the
/// `MAX_ENV_VARIANTS` cap, and returns `(variant_key, evicted_variant_keys)` (`N3`, `R1`).
pub fn register_env_variant(
    cas_dir: &Path,
    base_key: &str,
    env_names: &[String],
) -> Result<(String, Vec<String>), String> {
    validate_hex_digest(base_key)?;
    let envkeys_path = cas_dir.join("entries").join(format!("{base_key}.envkeys"));
    let existing = read_envkeys_index(&envkeys_path).unwrap_or_default();
    let mut merged: BTreeSet<String> = existing.names.into_iter().collect();
    for name in env_names {
        if !name.is_empty() && !name.starts_with('#') && !name.contains('\0') && !name.contains('=')
        {
            merged.insert(name.clone());
            if merged.len() >= MAX_ENVKEYS_COUNT {
                break;
            }
        }
    }
    let names: Vec<String> = merged.into_iter().collect();
    let variant_key = compute_env_variant_key(base_key, &names);
    let mut variants = existing.variants;
    variants.retain(|v| v != &variant_key);
    variants.push(variant_key.clone());

    let mut evicted = Vec::new();
    while variants.len() > MAX_ENV_VARIANTS {
        evicted.push(variants.remove(0));
    }

    let updated = EnvKeysIndex { names, variants };
    write_envkeys_index(cas_dir, base_key, &updated)?;
    Ok((variant_key, evicted))
}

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

/// Purges a corrupted or stale cache entry from disk and SQLite.
pub fn purge_entry(cas_dir: &Path, db: Option<&CasDb>, cache_key: &str) {
    if validate_hex_digest(cache_key).is_err() {
        return;
    }
    let manifest = cas_dir
        .join("entries")
        .join(format!("{cache_key}.manifest"));
    let _ = remove_file_force(&manifest);
    if let Some(db) = db {
        if let Ok(orphans) = db.delete_entry(cache_key) {
            for (hash, _) in orphans {
                if validate_hex_digest(&hash).is_ok() {
                    let _ = remove_file_force(&cas_dir.join("blobs").join(hash));
                }
            }
        }
    }
}

const ENV_DEP_PREFIX: &str = "# env-dep:";
const ENV_REDACTED_MARKER: &str = "__VARGO_ENV_REDACTED__";

/// Strips raw values from `# env-dep:NAME=VALUE` lines before persisting `.d` text (`SEC-004`).
pub fn redact_depfile_env_values(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, nl) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        if let Some(rest) = body.strip_prefix(ENV_DEP_PREFIX) {
            if let Some((name, _)) = rest.split_once('=') {
                out.push_str(ENV_DEP_PREFIX);
                out.push_str(name);
                out.push('=');
                out.push_str(ENV_REDACTED_MARKER);
                out.push_str(nl);
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// Restores `# env-dep:NAME=__VARGO_ENV_REDACTED__` from the verified current process env (`H3`).
pub fn restore_depfile_env_values(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, nl) = match line.strip_suffix('\n') {
            Some(b) => (b, "\n"),
            None => (line, ""),
        };
        if let Some(rest) = body.strip_prefix(ENV_DEP_PREFIX) {
            if let Some((name, val)) = rest.split_once('=') {
                if val == ENV_REDACTED_MARKER {
                    out.push_str(ENV_DEP_PREFIX);
                    out.push_str(name);
                    if let Ok(actual) = std::env::var(name) {
                        out.push('=');
                        out.push_str(&actual);
                    }
                    out.push_str(nl);
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    out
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
