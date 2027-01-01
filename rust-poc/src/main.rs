//! Fast Rust Builder POC (Rust implementation).

mod blake2b;
mod cas;
mod cas_key;
mod ram_guard;
mod wrapper;

use crate::cas::{disk_stats, ensure_cas_dirs, hash_file};
use crate::ram_guard::{allowed_slots, read_mem_mb, RamConfig};
use crate::wrapper::{default_cas_dir, detect_fast_linker, run_wrapper};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        print_usage();
        process::exit(0);
    }

    // Cargo RUSTC_WRAPPER mode: argv[1] is rustc path or RFB_WRAPPER_MODE=1
    let is_wrapper = std::env::var("RFB_WRAPPER_MODE").ok().as_deref() == Some("1")
        || is_rustc_arg(&args[1]);
    if is_wrapper {
        let code = run_wrapper(&args[1], &args[2..]);
        process::exit(code);
    }

    match args[1].as_str() {
        "build" => process::exit(cmd_cargo("build", &args[2..])),
        "bench" => process::exit(cmd_cargo("bench", &args[2..])),
        "stats" => cmd_stats(&args[2..]),
        "gc" => cmd_gc(&args[2..]),
        "bench-hash" => cmd_bench_hash(&args[2..]),
        "noop" => {}
        _ => {
            print_usage();
            process::exit(1);
        }
    }
}

fn is_rustc_arg(arg: &str) -> bool {
    let base = Path::new(arg)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(arg);
    base == "rustc" || base == "rustc.exe"
}

fn cmd_cargo(subcmd: &str, args: &[String]) -> i32 {
    let start = Instant::now();
    let mut cas_dir = default_cas_dir();
    let mut fast_dev = false;
    let mut use_fast_linker = true;
    let mut cargo_args: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cas" if i + 1 < args.len() => {
                cas_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--fast-dev" => {
                fast_dev = true;
                i += 1;
            }
            "--no-fast-linker" => {
                use_fast_linker = false;
                i += 1;
            }
            _ => {
                cargo_args.push(args[i].clone());
                i += 1;
            }
        }
    }

    ensure_cas_dirs(&cas_dir);
    let hits_before = file_len(&cas_dir.join("hits.log"));
    let misses_before = file_len(&cas_dir.join("misses.log"));

    let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("rfb-rs"));
    let ram_cfg = RamConfig::from_env();
    let (total_mb, avail_mb) = read_mem_mb();
    let slots = allowed_slots(ram_cfg);

    let mut rustflags = std::env::var("RUSTFLAGS").unwrap_or_default();
    let linker_name = if use_fast_linker {
        let (name, flags) = detect_fast_linker();
        if !flags.is_empty() {
            if !rustflags.is_empty() {
                rustflags.push(' ');
            }
            rustflags.push_str(&flags);
        }
        name
    } else {
        "default-ld".to_string()
    };
    let mut cmd = Command::new("cargo");
    let is_release = subcmd == "bench" || cargo_args.iter().any(|a| a == "--release" || a == "-r");
    let user_set_jobs = cargo_args.iter().any(|a| a == "-j" || a == "--jobs" || a.starts_with("-j"));
    if !is_release {
        if fast_dev {
            append_flag(&mut rustflags, "-C debuginfo=0");
        } else {
            append_flag(&mut rustflags, "-C debuginfo=line-tables-only");
        }
        if !user_set_jobs {
            let smart_cap = if fast_dev { 4 } else { 6 };
            let jobs = slots.min(smart_cap).max(1);
            cmd.env("CARGO_BUILD_JOBS", jobs.to_string());
        }
    }
    cmd.arg(subcmd)
        .args(&cargo_args)
        .env("RUSTC_WRAPPER", &self_exe)
        .env("RFB_CAS_DIR", &cas_dir)
        .env("CARGO_INCREMENTAL", "0")
        .env("MALLOC_ARENA_MAX", "2")
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    if !rustflags.is_empty() {
        cmd.env("RUSTFLAGS", &rustflags);
    }

    let status = match cmd.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("rfb-rs: failed to start cargo: {e}");
            1
        }
    };

    let hits = file_len(&cas_dir.join("hits.log")).saturating_sub(hits_before);
    let misses = file_len(&cas_dir.join("misses.log")).saturating_sub(misses_before);
    let elapsed_ms = start.elapsed().as_millis();
    eprintln!(
        "[rfb-rs] {} exit={} time_ms={} hits={} misses={} linker={} ram_avail_mb={}/{} ram_slots={}",
        subcmd, status, elapsed_ms, hits, misses, linker_name, avail_mb, total_mb, slots
    );
    status
}

fn cmd_stats(args: &[String]) {
    let mut dirs: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    if dirs.is_empty() {
        dirs.push(default_cas_dir());
    }
    let (logical, physical, files, inodes) = disk_stats(&dirs);
    let saved_pct = if logical > 0 {
        ((logical.saturating_sub(physical)) as f64 / logical as f64) * 100.0
    } else {
        0.0
    };
    println!(
        "logical_bytes={} physical_bytes={} saved_pct={:.1} files={} unique_inodes={}",
        logical, physical, saved_pct, files, inodes
    );
}

fn cmd_gc(args: &[String]) {
    let cas_dir = if args.len() >= 2 && args[0] == "--cas" {
        PathBuf::from(&args[1])
    } else {
        default_cas_dir()
    };
    let _ = fs::remove_dir_all(&cas_dir);
    ensure_cas_dirs(&cas_dir);
    println!("cleared {}", cas_dir.display());
}

fn cmd_bench_hash(args: &[String]) {
    if args.is_empty() {
        eprintln!("usage: rfb-rs bench-hash <dir> [rounds]");
        process::exit(1);
    }
    let dir = Path::new(&args[0]);
    let rounds: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5);
    let mut files = Vec::new();
    collect_all_files(dir, &mut files);
    files.sort();

    let start = Instant::now();
    let mut total_bytes = 0u64;
    let mut last_hex = String::new();
    for _ in 0..rounds {
        for f in &files {
            if let Ok(m) = fs::metadata(f) {
                total_bytes += m.len();
            }
            if let Ok(hex) = hash_file(f) {
                last_hex = hex;
            }
        }
    }
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "lang=rust files={} rounds={} total_bytes={} time_ms={:.2} digest_prefix={}",
        files.len(),
        rounds,
        total_bytes,
        elapsed_ms,
        last_hex.get(..16).unwrap_or("")
    );
}

fn collect_all_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_all_files(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

fn append_flag(flags: &mut String, extra: &str) {
    if !flags.is_empty() {
        flags.push(' ');
    }
    flags.push_str(extra);
}

fn file_len(p: &Path) -> u64 {
    fs::metadata(p).map(|m| m.len()).unwrap_or(0)
}

fn print_usage() {
    println!("rfb-rs: Fast Rust Builder POC (Rust)");
    println!("  rfb-rs build [--cas DIR] [--fast-dev] [--no-fast-linker] [cargo args...]");
    println!("  rfb-rs bench [--cas DIR] [--no-fast-linker] [cargo bench args...]");
    println!("  rfb-rs stats [dirs...]");
    println!("  rfb-rs gc [--cas DIR]");
    println!("  rfb-rs bench-hash <dir> [rounds]");
}
