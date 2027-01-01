//! Cache key computation and inode-aware disk statistics for the Rust POC.

use crate::blake2b::{hex32, Blake2b};
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn hash_bytes(data: &[u8]) -> String {
    let mut h = Blake2b::new();
    h.update(data);
    hex32(&h.finish())
}

pub fn hash_file(path: &Path) -> std::io::Result<String> {
    let data = fs::read(path)?;
    Ok(hash_bytes(&data))
}

/// Caches `rustc -vV` output keyed by rustc path + file size + mtime.
pub fn rustc_version_id(cas_dir: &Path, rustc: &str) -> String {
    let meta = fs::metadata(rustc).ok();
    let stamp = match meta {
        Some(m) => format!("{}:{}:{}", rustc, m.len(), m.mtime()),
        None => rustc.to_string(),
    };
    let stamp_hash = hash_bytes(stamp.as_bytes());
    let ver_file = cas_dir.join(format!("ver_{}.txt", &stamp_hash[..16]));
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
        let _ = fs::write(&ver_file, &out);
    }
    out
}

/// Computes deterministic BLAKE2b key for a `rustc` invocation.
pub fn compute_cache_key(
    cas_dir: &Path,
    rustc: &str,
    args: &[String],
) -> Option<(String, String, String, String)> {
    let mut out_dir = String::new();
    let mut crate_name = String::new();
    let mut extra_filename = String::new();
    let mut src_file = String::new();

    let mut h = Blake2b::new();
    h.update(b"rfb-v1\n");
    h.update(rustc_version_id(cas_dir, rustc).as_bytes());
    h.update(b"\0");

    let mut i = 0;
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
            h.update(b"-C\0");
            h.update(v.as_bytes());
            h.update(b"\0");
            i += 2;
            continue;
        }
        if a == "--crate-name" && i + 1 < args.len() {
            crate_name = args[i + 1].clone();
            h.update(b"--crate-name\0");
            h.update(crate_name.as_bytes());
            h.update(b"\0");
            i += 2;
            continue;
        }
        if a == "--extern" && i + 1 < args.len() {
            let spec = &args[i + 1];
            h.update(b"--extern\0");
            if let Some((name, path)) = spec.split_once('=') {
                h.update(name.as_bytes());
                h.update(b"=");
                if let Ok(fh) = hash_file(Path::new(path)) {
                    h.update(fh.as_bytes());
                } else {
                    h.update(path.as_bytes());
                }
            } else {
                h.update(spec.as_bytes());
            }
            h.update(b"\0");
            i += 2;
            continue;
        }
        if a.ends_with(".rs") && !a.starts_with('-') {
            src_file = a.clone();
            h.update(b"SRC\0");
            i += 1;
            continue;
        }
        h.update(a.as_bytes());
        h.update(b"\0");
        i += 1;
    }

    if out_dir.is_empty() || crate_name.is_empty() || src_file.is_empty() {
        return None;
    }

    let src_path = Path::new(&src_file);
    let mut rs_files = Vec::new();
    if let Some(parent) = src_path.parent() {
        collect_rs_files(parent, &mut rs_files);
    }
    if rs_files.is_empty() {
        rs_files.push(src_path.to_path_buf());
    }
    rs_files.sort();
    for f in &rs_files {
        if let Ok(bytes) = fs::read(f) {
            if let Some(name) = f.file_name().and_then(|n| n.to_str()) {
                h.update(name.as_bytes());
            }
            h.update(b"\0");
            h.update(&(bytes.len() as u64).to_le_bytes());
            h.update(&bytes);
            h.update(b"\0");
        }
    }

    let mut env_pairs: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            k.starts_with("CARGO_PKG_")
                || k == "CARGO_CRATE_NAME"
                || k == "CARGO_BIN_NAME"
                || k == "CARGO_PRIMARY_PACKAGE"
        })
        .collect();
    env_pairs.sort();
    for (k, v) in env_pairs {
        h.update(k.as_bytes());
        h.update(b"=");
        h.update(v.as_bytes());
        h.update(b"\0");
    }

    if let Ok(build_out_dir) = std::env::var("OUT_DIR") {
        let p = Path::new(&build_out_dir);
        if p.is_dir() {
            let mut gen_files = Vec::new();
            collect_all_files_sorted(p, &mut gen_files);
            for gf in &gen_files {
                if let Ok(bytes) = fs::read(gf) {
                    let rel = gf.strip_prefix(p).unwrap_or(gf);
                    h.update(b"OUT\0");
                    h.update(rel.to_string_lossy().as_bytes());
                    h.update(b"\0");
                    h.update(&(bytes.len() as u64).to_le_bytes());
                    h.update(&bytes);
                    h.update(b"\0");
                }
            }
        }
    }

    Some((hex32(&h.finish()), out_dir, crate_name, extra_filename))
}

fn collect_all_files_sorted(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_all_files_sorted(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
    out.sort();
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_rs_files(&p, out);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// Computes `(logical_bytes, physical_unique_bytes, file_count, unique_inodes)` across dirs.
pub fn disk_stats(dirs: &[PathBuf]) -> (u64, u64, u64, u64) {
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    let mut logical = 0u64;
    let mut physical = 0u64;
    let mut files = 0u64;
    for d in dirs {
        walk_stats(d, &mut seen, &mut logical, &mut physical, &mut files);
    }
    (logical, physical, files, seen.len() as u64)
}

fn walk_stats(
    dir: &Path,
    seen: &mut HashSet<(u64, u64)>,
    logical: &mut u64,
    physical: &mut u64,
    files: &mut u64,
) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_stats(&p, seen, logical, physical, files);
        } else if let Ok(m) = fs::symlink_metadata(&p) {
            if m.is_file() {
                *files += 1;
                *logical += m.len();
                if seen.insert((m.dev(), m.ino())) {
                    *physical += m.len();
                }
            }
        }
    }
}
