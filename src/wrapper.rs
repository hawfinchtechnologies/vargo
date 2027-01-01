//! `RUSTC_WRAPPER` interceptor with live `stderr` tee streaming (`REQ-003`, `SEC-005`).

use crate::cas::key::{
    compute_cache_key, has_incremental_arg, has_native_link_inputs, strip_incremental_args,
};
use crate::cas::link::ensure_cas_layout;
use crate::cas::manifest::MAX_STREAM_BYTES;
use crate::cas::{
    load_entry, purge_entry, resolve_lookup_key, restore_verified, rewrite_tokens, store_entry,
};
use crate::cli::default_cas_dir;
use crate::db::CasDb;
use crate::ram_guard::{acquire_slot, RamConfig};
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

/// Returns true if `arg` looks like a `rustc` binary path (used when Cargo invokes `RUSTC_WRAPPER`).
pub fn is_rustc_arg(arg: &str) -> bool {
    let base = Path::new(arg)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(arg);
    base == "rustc" || base == "rustc.exe"
}

/// Returns true if this `rustc` invocation should bypass CAS caching.
pub fn should_passthrough(args: &[String]) -> bool {
    let mut has_out_dir = false;
    let mut i = 0usize;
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

/// Returns true when Cargo is compiling a `build.rs` build script.
pub fn is_build_script(args: &[String]) -> bool {
    let mut i = 0usize;
    while i + 1 < args.len() {
        if args[i] == "--crate-name" && args[i + 1] == "build_script_build" {
            return true;
        }
        i += 1;
    }
    false
}

/// Executes a wrapped `rustc` invocation with sound CAS lookup, RAM Guard pacing,
/// and live `stderr` streaming.
pub fn run_wrapper(rustc: &str, args: &[String]) -> i32 {
    if std::env::var("VARGO_DISABLE").ok().as_deref() == Some("1") {
        return exec_passthrough(rustc, args);
    }

    let cas_dir = match default_cas_dir() {
        Ok(d) => d,
        Err(err) => {
            eprintln!("[vargo] warning: {err}; bypassing cache");
            return exec_passthrough(rustc, args);
        }
    };

    if should_passthrough(args) {
        if is_build_script(args) && ensure_cas_layout(&cas_dir).is_ok() {
            let _guard = acquire_slot(&cas_dir, RamConfig::from_env());
            return exec_passthrough(rustc, args);
        }
        return exec_passthrough(rustc, args);
    }

    if let Err(err) = ensure_cas_layout(&cas_dir) {
        if err.starts_with("E5001:") {
            eprintln!("vargo: {err}");
            return 1;
        }
        eprintln!("[vargo] warning: cache unavailable ({err}); bypassing cache");
        return exec_passthrough(rustc, args);
    }

    // Preserve Cargo incremental compilation for active primary workspace crates so 1-line
    // edit-rebuild loops stay at full vanilla speed under RAM Guard; strip incremental flags
    // on non-primary dependency crates so ~95-98% of the workspace hits Hardlink CAS cleanly.
    let is_primary = std::env::var("CARGO_PRIMARY_PACKAGE").is_ok();
    if is_primary && has_incremental_arg(args) {
        let _guard = acquire_slot(&cas_dir, RamConfig::from_env());
        return exec_passthrough(rustc, args);
    }
    let effective_args = if !is_primary && has_incremental_arg(args) {
        strip_incremental_args(args)
    } else {
        args.to_vec()
    };

    // Native-linked binaries/cdylibs/tests bypass CAS but remain under RAM Guard (`H4`).
    if has_native_link_inputs(&effective_args) {
        if is_verbose() {
            eprintln!("[vargo] skipping CAS for target with native link flags (-l)");
        }
        let _guard = acquire_slot(&cas_dir, RamConfig::from_env());
        return exec_passthrough(rustc, &effective_args);
    }

    let db = CasDb::open(&cas_dir).ok();
    let Some(ctx) = compute_cache_key(&cas_dir, rustc, &effective_args) else {
        let _guard = acquire_slot(&cas_dir, RamConfig::from_env());
        return exec_passthrough(rustc, &effective_args);
    };

    // Fast path: attempt verified CAS hit restore (`SEC-001`, `SEC-002`, `H3`, `N3`).
    let lookup_key = resolve_lookup_key(&cas_dir, &ctx.key);
    match load_entry(&cas_dir, &lookup_key) {
        Ok(Some(entry)) => match restore_verified(&cas_dir, &ctx.out_dir, &entry) {
            Ok(()) => {
                let build_out = std::env::var("OUT_DIR").ok();
                let stdout_s = rewrite_tokens(
                    &String::from_utf8_lossy(&entry.stdout),
                    &ctx.out_dir,
                    build_out.as_deref(),
                );
                let stderr_s = rewrite_tokens(
                    &String::from_utf8_lossy(&entry.stderr),
                    &ctx.out_dir,
                    build_out.as_deref(),
                );
                let _ = io::stdout().write_all(stdout_s.as_bytes());
                let _ = io::stderr().write_all(stderr_s.as_bytes());
                if let Some(ref d) = db {
                    let _ = d.record_hit(&lookup_key);
                }
                record_run_counter(&cas_dir, "hits");
                return 0;
            }
            Err(err) if err.contains("tracked environment dependency changed") => {
                // Env-dep mismatch is a clean cache miss, not corruption: keep existing blobs (`N3`).
            }
            Err(_) => {
                // Fail closed: purge corrupted or stale entry and recompile cleanly.
                purge_entry(&cas_dir, db.as_ref(), &lookup_key);
            }
        },
        Ok(None) => {}
        Err(_) => {
            purge_entry(&cas_dir, db.as_ref(), &lookup_key);
        }
    }

    // Cache miss: acquire RAM Guard slot and run `rustc` with live stderr streaming.
    let guard = acquire_slot(&cas_dir, RamConfig::from_env());
    let (code, stdout_buf, stderr_buf, truncated) = match run_streaming(rustc, &effective_args) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("vargo: E2001: failed to spawn compiler: {e}");
            return 1;
        }
    };
    drop(guard);

    if code == 0 {
        if truncated {
            // Never cache truncated diagnostics (`M2`).
            if is_verbose() {
                eprintln!(
                    "[vargo] skip cache store for {}: diagnostics exceeded {} bytes",
                    ctx.crate_name, MAX_STREAM_BYTES
                );
            }
        } else {
            let artifacts =
                collect_crate_artifacts(&ctx.out_dir, &ctx.crate_name, &ctx.extra_filename);
            if let Err(err) = store_entry(
                &cas_dir,
                db.as_ref(),
                &ctx,
                &artifacts,
                &stdout_buf,
                &stderr_buf,
            ) {
                if is_verbose() {
                    eprintln!("[vargo] cache store failed for {}: {err}", ctx.crate_name);
                }
                record_run_counter(&cas_dir, "errors");
            }
        }
        record_run_counter(&cas_dir, "misses");
    }
    code
}

/// Spawns `rustc` via direct `argv` execution (zero shell) and streams `stdout`/`stderr`
/// live in 8 KiB chunks while teeing into bounded buffers (`<= 4 MB`).
/// Removes `VARGO_WRAPPER_MODE` from child env so grandchildren invoking `vargo` are not misrouted (`L2`).
fn run_streaming(rustc: &str, args: &[String]) -> io::Result<(i32, Vec<u8>, Vec<u8>, bool)> {
    let mut child = Command::new(rustc)
        .args(args)
        .env_remove("VARGO_WRAPPER_MODE")
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let child_out = child.stdout.take();
    let child_err = child.stderr.take();

    let out_thread = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut trunc = false;
        if let Some(mut reader) = child_out {
            let mut tmp = [0u8; 8192];
            let mut stdout = io::stdout();
            while let Ok(n) = reader.read(&mut tmp) {
                if n == 0 {
                    break;
                }
                let _ = stdout.write_all(&tmp[..n]);
                let _ = stdout.flush();
                if append_bounded(&mut buf, &tmp[..n], MAX_STREAM_BYTES) {
                    trunc = true;
                }
            }
        }
        (buf, trunc)
    });

    let mut err_buf = Vec::new();
    let mut err_trunc = false;
    if let Some(mut reader) = child_err {
        let mut tmp = [0u8; 8192];
        let mut stderr = io::stderr();
        while let Ok(n) = reader.read(&mut tmp) {
            if n == 0 {
                break;
            }
            let _ = stderr.write_all(&tmp[..n]);
            let _ = stderr.flush();
            if append_bounded(&mut err_buf, &tmp[..n], MAX_STREAM_BYTES) {
                err_trunc = true;
            }
        }
    }

    let (out_buf, out_trunc) = out_thread.join().unwrap_or_default();
    let status = child.wait()?;
    Ok((
        status.code().unwrap_or(1),
        out_buf,
        err_buf,
        out_trunc || err_trunc,
    ))
}

/// Appends up to `limit` bytes into `buf`. Returns `true` if any bytes were truncated (`M2`).
fn append_bounded(buf: &mut Vec<u8>, chunk: &[u8], limit: usize) -> bool {
    if buf.len() >= limit {
        return !chunk.is_empty();
    }
    let remaining = limit - buf.len();
    let take = chunk.len().min(remaining);
    buf.extend_from_slice(&chunk[..take]);
    chunk.len() > remaining
}

fn exec_passthrough(rustc: &str, args: &[String]) -> i32 {
    match Command::new(rustc)
        .args(args)
        .env_remove("VARGO_WRAPPER_MODE")
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
    {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("vargo: E2001: failed to run compiler: {e}");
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
    let dot_stem = format!("{stem}.");
    let dot_lib_stem = format!("{lib_stem}.");

    for entry in rd.flatten() {
        let fname = entry.file_name();
        let Some(name) = fname.to_str() else { continue };
        let matches =
            name == stem || name.starts_with(&dot_stem) || name.starts_with(&dot_lib_stem);
        if matches {
            if let Ok(meta) = fs::symlink_metadata(entry.path()) {
                if !meta.file_type().is_symlink() && meta.is_file() {
                    found.push(name.to_string());
                }
            }
        }
    }
    found.sort();
    found
}

fn is_verbose() -> bool {
    std::env::var("VARGO_VERBOSE").ok().as_deref() == Some("1")
}

fn record_run_counter(cas_dir: &Path, suffix: &str) {
    let Ok(run_id) = std::env::var("VARGO_RUN_ID") else {
        return;
    };
    if run_id.is_empty()
        || !run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return;
    }
    let path = cas_dir.join("tmp").join(format!("run_{run_id}.{suffix}"));
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    if let Ok(mut f) = opts.open(path) {
        let _ = f.write_all(b"1");
    }
}
