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

use crate::db::CasDb;
use link::{remove_file_force, validate_hex_digest};
use manifest::{read_manifest_file, CachedEntry, BUILD_OUT_DIR_TOKEN, OUT_DIR_TOKEN};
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
