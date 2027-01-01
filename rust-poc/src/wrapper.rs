//! Cargo RUSTC_WRAPPER interceptor and fast-linker auto-detection.

use crate::cas::{
    compute_cache_key, ensure_cas_dirs, load_manifest, record_metric, restore_entry, store_entry,
    OUT_DIR_TOKEN,
};
use crate::ram_guard::{acquire_slot, RamConfig};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

pub fn default_cas_dir() -> PathBuf {
    if let Ok(v) = std::env::var("RFB_CAS_DIR") {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".cache").join("rfb-cas")
}

pub fn should_passthrough(args: &[String]) -> bool {
    let mut has_out_dir = false;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "-vV" || a == "-V" || a == "--version" || a.starts_with("--print") {
            return true;
        }
        if a == "--crate-name" && i + 1 < args.len() {
            let n = &args[i + 1];
            if n == "___" || n == "build_script_build" {
                return true;
            }
        }
        if a == "--out-dir" {
            has_out_dir = true;
        }
        i += 1;
    }
    !has_out_dir
}

pub fn is_build_script(args: &[String]) -> bool {
    let mut i = 0;
    while i + 1 < args.len() {
        if args[i] == "--crate-name" && args[i + 1] == "build_script_build" {
            return true;
        }
        i += 1;
    }
    false
}

pub fn run_wrapper(rustc: &str, args: &[String]) -> i32 {
    if should_passthrough(args) {
        if is_build_script(args) {
            let cas_dir = default_cas_dir();
            ensure_cas_dirs(&cas_dir);
            let _guard = acquire_slot(&cas_dir, RamConfig::from_env());
            return exec_passthrough(rustc, args);
        }
        return exec_passthrough(rustc, args);
    }

    let cas_dir = default_cas_dir();
    ensure_cas_dirs(&cas_dir);

    let Some((key, out_dir, crate_name, extra)) = compute_cache_key(&cas_dir, rustc, args) else {
        return exec_passthrough(rustc, args);
    };

    if let Some(entry) = load_manifest(&cas_dir, &key) {
        if restore_entry(&cas_dir, &out_dir, &entry).is_ok() {
            let stdout_s = String::from_utf8_lossy(&entry.stdout).replace(OUT_DIR_TOKEN, &out_dir);
            let stderr_s = String::from_utf8_lossy(&entry.stderr).replace(OUT_DIR_TOKEN, &out_dir);
            let _ = std::io::stdout().write_all(stdout_s.as_bytes());
            let _ = std::io::stderr().write_all(stderr_s.as_bytes());
            record_metric(&cas_dir, true);
            return 0;
        }
    }

    let cfg = RamConfig::from_env();
    let _guard = acquire_slot(&cas_dir, cfg);

    let (code, stdout_buf, stderr_buf) = match run_streaming(rustc, args) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("rfb-rs: failed to spawn {rustc}: {e}");
            return 1;
        }
    };
    drop(_guard);

    if code == 0 {
        let artifacts = collect_crate_artifacts(&out_dir, &crate_name, &extra);
        let _ = store_entry(
            &cas_dir,
            &key,
            &out_dir,
            &artifacts,
            &stdout_buf,
            &stderr_buf,
        );
        record_metric(&cas_dir, false);
    }
    code
}

/// Runs `rustc` streaming stdout/stderr live to Cargo (preserving pipelined compilation).
fn run_streaming(rustc: &str, args: &[String]) -> std::io::Result<(i32, Vec<u8>, Vec<u8>)> {
    let mut child = Command::new(rustc)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let mut child_out = child.stdout.take().unwrap();
    let mut child_err = child.stderr.take().unwrap();

    let out_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 8192];
        let mut stdout = std::io::stdout();
        while let Ok(n) = child_out.read(&mut tmp) {
            if n == 0 {
                break;
            }
            let _ = stdout.write_all(&tmp[..n]);
            let _ = stdout.flush();
            buf.extend_from_slice(&tmp[..n]);
        }
        buf
    });

    let mut err_buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let mut stderr = std::io::stderr();
    while let Ok(n) = child_err.read(&mut tmp) {
        if n == 0 {
            break;
        }
        let _ = stderr.write_all(&tmp[..n]);
        let _ = stderr.flush();
        err_buf.extend_from_slice(&tmp[..n]);
    }

    let out_buf = out_thread.join().unwrap_or_default();
    let status = child.wait()?;
    Ok((status.code().unwrap_or(1), out_buf, err_buf))
}

fn exec_passthrough(rustc: &str, args: &[String]) -> i32 {
    match Command::new(rustc)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
    {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("rfb-rs: failed to run {rustc}: {e}");
            1
        }
    }
}

fn collect_crate_artifacts(out_dir: &str, crate_name: &str, extra: &str) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(rd) = fs::read_dir(out_dir) else {
        return found;
    };
    let stem = format!("{crate_name}{extra}");
    let lib_stem = format!("lib{crate_name}{extra}");
    for entry in rd.flatten() {
        let fname = entry.file_name();
        let Some(name) = fname.to_str() else { continue };
        let matches = name == stem
            || name.starts_with(&format!("{stem}."))
            || name.starts_with(&format!("{lib_stem}."));
        if matches && entry.path().is_file() {
            found.push(name.to_string());
        }
    }
    found.sort();
    found
}

/// Auto-detects fastest installed linker and returns `(label, rustflags)`.
pub fn detect_fast_linker() -> (String, String) {
    let has_clang = find_in_path("clang").is_some();
    if let Some(wild) = find_in_path("wild") {
        if has_clang {
            return (
                "wild".to_string(),
                format!("-C linker=clang -C link-arg=--ld-path={}", wild.display()),
            );
        }
    }
    if find_in_path("mold").is_some() {
        return ("mold".to_string(), "-C link-arg=-fuse-ld=mold".to_string());
    }
    if let Some(lld) = find_in_path("ld.lld") {
        if has_clang {
            return (
                "lld".to_string(),
                format!("-C linker=clang -C link-arg=--ld-path={}", lld.display()),
            );
        }
    }
    if find_in_path("ld.gold").is_some() {
        return ("gold".to_string(), "-C link-arg=-fuse-ld=gold".to_string());
    }
    ("default-ld".to_string(), String::new())
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}
