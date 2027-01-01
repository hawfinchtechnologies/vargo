//! Sound BLAKE3 CAS key computation with explicit non-secret env allowlist (`REQ-004`, `SEC-004`).

use crate::cas::link::write_private_file;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ALLOWLISTED_ENV_PREFIX: &str = "CARGO_PKG_";
pub const ALLOWLISTED_ENV_EXACT: &[&str] = &[
    "CARGO_CRATE_NAME",
    "CARGO_BIN_NAME",
    "CARGO_PRIMARY_PACKAGE",
];

#[derive(Debug, Clone)]
pub struct KeyContext {
    pub key: String,
    pub out_dir: String,
    pub crate_name: String,
    pub extra_filename: String,
    pub src_file: String,
}

/// Computes lowercase 64-char BLAKE3 hex digest of an in-memory byte slice.
pub fn hash_bytes(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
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

/// Returns true if an environment variable name is explicitly allowlisted for CAS key hashing.
pub fn is_allowlisted_env(name: &str) -> bool {
    name.starts_with(ALLOWLISTED_ENV_PREFIX) || ALLOWLISTED_ENV_EXACT.contains(&name)
}

/// Caches `rustc -vV` output keyed by binary path, file size, and mtime.
pub fn rustc_version_id(cas_dir: &Path, rustc: &str) -> String {
    let stamp = match fs::metadata(rustc) {
        Ok(m) => {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("{rustc}:{}:{mtime}", m.len())
        }
        Err(_) => rustc.to_string(),
    };
    let stamp_hash = hash_bytes(stamp.as_bytes());
    let ver_file = cas_dir
        .join("tmp")
        .join(format!("ver_{}.txt", &stamp_hash[..16]));
    if let Ok(cached) = fs::read_to_string(&ver_file) {
        if !cached.is_empty() {
            return cached;
        }
    }
    let out = Command::new(rustc)
        .arg("-vV")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if !out.is_empty() {
        let _ = write_private_file(&ver_file, out.as_bytes());
    }
    out
}

/// Computes a deterministic, worktree-portable BLAKE3 cache key for a `rustc` invocation.
pub fn compute_cache_key(cas_dir: &Path, rustc: &str, args: &[String]) -> Option<KeyContext> {
    let mut out_dir = String::new();
    let mut crate_name = String::new();
    let mut extra_filename = String::new();
    let mut src_file = String::new();

    let mut hasher = blake3::Hasher::new();
    hasher.update(b"vargo-cas-v2\n");
    hasher.update(rustc_version_id(cas_dir, rustc).as_bytes());
    hasher.update(b"\0");

    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if a == "--out-dir" && i + 1 < args.len() {
            out_dir = args[i + 1].clone();
            i += 2;
            continue;
        }
        if a == "-L" && i + 1 < args.len() {
            i += 2;
            continue;
        }
        if a == "-C" && i + 1 < args.len() {
            let v = &args[i + 1];
            if v.starts_with("incremental=") {
                i += 2;
                continue;
            }
            if let Some(ext) = v.strip_prefix("extra-filename=") {
                extra_filename = ext.to_string();
            }
            hasher.update(b"-C\0");
            hasher.update(v.as_bytes());
            hasher.update(b"\0");
            i += 2;
            continue;
        }
        if a == "--crate-name" && i + 1 < args.len() {
            crate_name = args[i + 1].clone();
            hasher.update(b"--crate-name\0");
            hasher.update(crate_name.as_bytes());
            hasher.update(b"\0");
            i += 2;
            continue;
        }
        if a == "--extern" && i + 1 < args.len() {
            let spec = &args[i + 1];
            hasher.update(b"--extern\0");
            if let Some((name, path)) = spec.split_once('=') {
                hasher.update(name.as_bytes());
                hasher.update(b"=");
                if let Ok((fh, _)) = hash_file(Path::new(path)) {
                    hasher.update(fh.as_bytes());
                } else {
                    hasher.update(path.as_bytes());
                }
            } else {
                hasher.update(spec.as_bytes());
            }
            hasher.update(b"\0");
            i += 2;
            continue;
        }
        if a.ends_with(".rs") && !a.starts_with('-') {
            src_file = a.clone();
            hasher.update(b"SRC\0");
            i += 1;
            continue;
        }
        hasher.update(a.as_bytes());
        hasher.update(b"\0");
        i += 1;
    }

    if out_dir.is_empty() || crate_name.is_empty() || src_file.is_empty() {
        return None;
    }

    hash_crate_sources(&mut hasher, Path::new(&src_file));
    hash_allowlisted_env(&mut hasher);
    hash_build_out_dir(&mut hasher);

    Some(KeyContext {
        key: hasher.finalize().to_hex().to_string(),
        out_dir,
        crate_name,
        extra_filename,
        src_file,
    })
}

fn hash_crate_sources(hasher: &mut blake3::Hasher, src_path: &Path) {
    let base = src_path.parent().unwrap_or_else(|| Path::new("."));
    let mut rs_files = Vec::new();
    collect_regular_files(base, Some("rs"), &mut rs_files);
    if rs_files.is_empty() && src_path.is_file() {
        rs_files.push(src_path.to_path_buf());
    }
    rs_files.sort();

    for f in &rs_files {
        if let Ok((digest, len)) = hash_file(f) {
            let rel = f.strip_prefix(base).unwrap_or(f);
            hasher.update(b"RS\0");
            hasher.update(rel.to_string_lossy().as_bytes());
            hasher.update(b"\0");
            hasher.update(&len.to_le_bytes());
            hasher.update(digest.as_bytes());
            hasher.update(b"\0");
        }
    }
}

fn hash_allowlisted_env(hasher: &mut blake3::Hasher) {
    let mut env_pairs: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| is_allowlisted_env(k))
        .collect();
    env_pairs.sort();
    for (k, v) in env_pairs {
        hasher.update(b"ENV\0");
        hasher.update(k.as_bytes());
        hasher.update(b"=");
        hasher.update(v.as_bytes());
        hasher.update(b"\0");
    }
}

fn hash_build_out_dir(hasher: &mut blake3::Hasher) {
    let Ok(build_out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    let root = Path::new(&build_out_dir);
    if !root.is_dir() {
        return;
    }
    let mut gen_files = Vec::new();
    collect_regular_files(root, None, &mut gen_files);
    gen_files.sort();

    for gf in &gen_files {
        if let Ok((digest, len)) = hash_file(gf) {
            let rel = gf.strip_prefix(root).unwrap_or(gf);
            hasher.update(b"OUT\0");
            hasher.update(rel.to_string_lossy().as_bytes());
            hasher.update(b"\0");
            hasher.update(&len.to_le_bytes());
            hasher.update(digest.as_bytes());
            hasher.update(b"\0");
        }
    }
}

/// Recursively collects regular files without following symbolic links.
fn collect_regular_files(dir: &Path, ext_filter: Option<&str>, out: &mut Vec<PathBuf>) {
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
            collect_regular_files(&p, ext_filter, out);
        } else if meta.is_file() {
            let keep = match ext_filter {
                Some(ext) => p.extension().and_then(|e| e.to_str()) == Some(ext),
                None => true,
            };
            if keep {
                out.push(p);
            }
        }
    }
}
