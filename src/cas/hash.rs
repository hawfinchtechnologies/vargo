//! Streaming BLAKE3 hashing and bounded source tree walking (`M5`, `H3`, `SEC-004`).

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub const MAX_SRC_DEPTH: usize = 16;
pub const MAX_SRC_FILES: usize = 4096;
const SKIPPED_DIR_NAMES: &[&str] = &["target", ".git", "node_modules"];

/// Computes lowercase 64-char BLAKE3 hex digest of an in-memory byte slice.
pub fn hash_bytes(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// Hashes an environment variable's presence and value without ever persisting raw values (`H3`, `SEC-004`).
pub fn hash_env_var_state(name: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"vargo-env-dep-v1\0");
    hasher.update(name.as_bytes());
    hasher.update(b"\0");
    match std::env::var_os(name) {
        Some(val) => {
            hasher.update(b"1\0");
            hasher.update(val.to_string_lossy().as_bytes());
        }
        None => {
            hasher.update(b"0\0");
        }
    }
    hasher.finalize().to_hex().to_string()
}

/// Streams a file in 64 KiB chunks to compute `(blake3_hex, byte_len)` without OOM.
pub fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = [0u8; 65536];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((hasher.finalize().to_hex().to_string(), total))
}

/// Recursively collects regular files without following symlinks, skipping `target/`, `.git/`,
/// and `node_modules/` and enforcing `MAX_SRC_DEPTH` and `MAX_SRC_FILES` (`M5`).
pub fn collect_regular_files(
    dir: &Path,
    ext_filter: Option<&str>,
    depth: usize,
    out: &mut Vec<PathBuf>,
) -> bool {
    if depth > MAX_SRC_DEPTH {
        return false;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return true;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if SKIPPED_DIR_NAMES.contains(&name) {
                    continue;
                }
            }
            if !collect_regular_files(&p, ext_filter, depth + 1, out) {
                return false;
            }
        } else if meta.is_file() {
            let keep = match ext_filter {
                Some(ext) => p.extension().and_then(|e| e.to_str()) == Some(ext),
                None => true,
            };
            if keep {
                if out.len() >= MAX_SRC_FILES {
                    return false;
                }
                out.push(p);
            }
        }
    }
    true
}
