//! Sound BLAKE3 CAS key computation with explicit non-secret env allowlist (`REQ-004`, `SEC-004`).

pub use crate::cas::hash::{
    hash_bytes, hash_env_var_state, hash_file, MAX_SRC_DEPTH, MAX_SRC_FILES,
};

use crate::cas::hash::collect_regular_files;
use std::path::Path;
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

/// Returns true if an environment variable name is explicitly allowlisted for CAS key hashing.
pub fn is_allowlisted_env(name: &str) -> bool {
    name.starts_with(ALLOWLISTED_ENV_PREFIX) || ALLOWLISTED_ENV_EXACT.contains(&name)
}

/// Returns true when a `rustc` invocation links a final artifact (`bin`, `cdylib`, `dylib`,
/// `staticlib`, or `--test`) against explicit native libraries (`-l`), which must bypass CAS (`H4`).
pub fn has_native_link_inputs(args: &[String]) -> bool {
    let mut is_linked_artifact = false;
    let mut saw_crate_type = false;
    let mut has_native_lib = false;

    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if a == "--test" {
            is_linked_artifact = true;
            i += 1;
            continue;
        }
        if a == "--crate-type" && i + 1 < args.len() {
            saw_crate_type = true;
            if crate_type_is_linked(&args[i + 1]) {
                is_linked_artifact = true;
            }
            i += 2;
            continue;
        }
        if let Some(ct) = a.strip_prefix("--crate-type=") {
            saw_crate_type = true;
            if crate_type_is_linked(ct) {
                is_linked_artifact = true;
            }
            i += 1;
            continue;
        }
        if a == "-l" && i + 1 < args.len() {
            has_native_lib = true;
            i += 2;
            continue;
        }
        if a.starts_with("-l") && a.len() > 2 {
            has_native_lib = true;
            i += 1;
            continue;
        }
        i += 1;
    }

    // `rustc` defaults to `bin` when no `--crate-type` is specified.
    if !saw_crate_type {
        is_linked_artifact = true;
    }
    is_linked_artifact && has_native_lib
}

fn crate_type_is_linked(spec: &str) -> bool {
    spec.split(',')
        .any(|ct| matches!(ct.trim(), "bin" | "cdylib" | "dylib" | "staticlib"))
}

/// Returns true if `rustc` arguments contain `-C incremental=...` or `-Cincremental=...`.
pub fn has_incremental_arg(args: &[String]) -> bool {
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "-C" && i + 1 < args.len() {
            if args[i + 1].starts_with("incremental=") {
                return true;
            }
            i += 2;
            continue;
        }
        if args[i].starts_with("-Cincremental=") {
            return true;
        }
        i += 1;
    }
    false
}

/// Removes `-C incremental=...` / `-Cincremental=...` from `rustc` arguments for non-primary
/// dependency crates so they compile cleanly into the Hardlink CAS with zero incremental bloat.
pub fn strip_incremental_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "-C" && i + 1 < args.len() && args[i + 1].starts_with("incremental=") {
            i += 2;
            continue;
        }
        if args[i].starts_with("-Cincremental=") {
            i += 1;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    out
}

/// Returns the active `rustc -vV` identity (`M1`).
/// Prefers `VARGO_RUSTC_VERSION_ID` computed once per build by `run_cargo`; otherwise
/// invokes `rustc -vV` directly so rustup proxies and `+toolchain` switches never go stale.
pub fn rustc_version_id(_cas_dir: &Path, rustc: &str) -> String {
    if let Ok(precomputed) = std::env::var("VARGO_RUSTC_VERSION_ID") {
        if !precomputed.is_empty() {
            return precomputed;
        }
    }
    query_rustc_version_id(rustc, None, None)
}

/// Executes `rustc [+toolchain] -vV` directly (optionally inside `cwd` so `rust-toolchain.toml`
/// in a `--manifest-path` directory is honored) (`M1`, `N5`).
pub fn query_rustc_version_id(rustc: &str, toolchain: Option<&str>, cwd: Option<&Path>) -> String {
    let mut cmd = Command::new(rustc);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    if let Some(tc) = toolchain {
        cmd.arg(tc);
    }
    cmd.arg("-vV")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Computes a deterministic, worktree-portable BLAKE3 cache key for a `rustc` invocation.
/// Returns `None` when caching must be skipped (e.g., native link inputs or source cap exceeded).
pub fn compute_cache_key(cas_dir: &Path, rustc: &str, args: &[String]) -> Option<KeyContext> {
    if has_native_link_inputs(args) {
        return None;
    }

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
    if !hash_crate_sources(&mut hasher, Path::new(&src_file)) {
        return None;
    }
    hash_allowlisted_env(&mut hasher);
    if !hash_build_out_dir(&mut hasher) {
        return None;
    }

    Some(KeyContext {
        key: hasher.finalize().to_hex().to_string(),
        out_dir,
        crate_name,
        extra_filename,
        src_file,
    })
}

fn hash_crate_sources(hasher: &mut blake3::Hasher, src_path: &Path) -> bool {
    let base = src_path.parent().unwrap_or_else(|| Path::new("."));
    let mut rs_files = Vec::new();
    if !collect_regular_files(base, Some("rs"), 0, &mut rs_files) {
        return false;
    }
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
    true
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

fn hash_build_out_dir(hasher: &mut blake3::Hasher) -> bool {
    let Ok(build_out_dir) = std::env::var("OUT_DIR") else {
        return true;
    };
    let root = Path::new(&build_out_dir);
    if !root.is_dir() {
        return true;
    }
    let mut gen_files = Vec::new();
    if !collect_regular_files(root, None, 0, &mut gen_files) {
        return false;
    }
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
    true
}
