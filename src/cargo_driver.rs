//! Cargo subcommand driver: cold-build tuning, fast linker wiring, RAM Guard, and run metrics.

use crate::cas::link::ensure_cas_layout;
use crate::changed::changed_packages;
use crate::cli::{default_cas_dir, CargoOpts};
use crate::db::CasDb;
use crate::linker::detect_fast_linker;
use crate::ram_guard::mem_probe::probe_mem_mb;
use crate::ram_guard::{allowed_slots_for, RamConfig};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

static RUN_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuningPlan {
    pub rustflags: Vec<String>,
    pub build_jobs: Option<usize>,
    pub linker_name: String,
    pub incremental_off: bool,
}

/// Computes the cold-build tuning flags for a Cargo invocation (pure and unit-testable).
pub fn build_tuning_plan(
    subcmd: &str,
    opts: &CargoOpts,
    slots: usize,
    linker_name: String,
    linker_flags: Vec<String>,
) -> TuningPlan {
    let is_release = subcmd == "bench"
        || opts
            .cargo_args
            .iter()
            .any(|a| a == "--release" || a == "-r");
    let user_set_jobs = opts
        .cargo_args
        .iter()
        .any(|a| a == "-j" || a == "--jobs" || a.starts_with("-j") || a.starts_with("--jobs="));

    let mut rustflags = Vec::new();
    if !opts.no_fast_linker {
        rustflags.extend(linker_flags);
    }

    let mut build_jobs = None;
    if !is_release && !opts.strict {
        if opts.fast_dev {
            rustflags.push("-C".to_string());
            rustflags.push("debuginfo=0".to_string());
        } else {
            rustflags.push("-C".to_string());
            rustflags.push("debuginfo=line-tables-only".to_string());
        }
        if !user_set_jobs {
            let smart_cap = if opts.fast_dev { 4 } else { 6 };
            build_jobs = Some(slots.min(smart_cap).max(1));
        }
    }

    TuningPlan {
        rustflags,
        build_jobs,
        linker_name: if opts.no_fast_linker {
            "default-ld".to_string()
        } else {
            linker_name
        },
        incremental_off: !opts.strict,
    }
}

/// Executes `cargo <subcmd>` with `vargo` as `RUSTC_WRAPPER` and cold-build tuning.
pub fn run_cargo(subcmd: &str, opts: &CargoOpts) -> i32 {
    // Kill switch: bypass vargo entirely and invoke vanilla cargo (`REQ-001`).
    if std::env::var("VARGO_DISABLE").ok().as_deref() == Some("1") {
        return exec_vanilla_cargo(subcmd, &opts.cargo_args);
    }

    let cas_dir = opts.cas_dir.clone().unwrap_or_else(default_cas_dir);
    if let Err(err) = ensure_cas_layout(&cas_dir) {
        eprintln!("vargo: {err}");
        return 1;
    }

    let db = match CasDb::open(&cas_dir) {
        Ok(d) => Some(d),
        Err(err) => {
            eprintln!("vargo: {err}");
            return 1;
        }
    };

    let mut cargo_args = opts.cargo_args.clone();
    if opts.changed && subcmd == "test" {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        match changed_packages(&cwd) {
            Ok(pkgs) if pkgs.is_empty() => {
                eprintln!("[vargo] test --changed: no affected workspace packages");
                return 0;
            }
            Ok(pkgs) => {
                for pkg in pkgs {
                    cargo_args.push("-p".to_string());
                    cargo_args.push(pkg);
                }
            }
            Err(err) => {
                eprintln!("vargo: {err}");
                return 1;
            }
        }
    }

    let start = Instant::now();
    let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vargo"));
    let ram_cfg = RamConfig::from_env();
    let mem = probe_mem_mb();
    let slots = allowed_slots_for(mem.avail_mb, ram_cfg);

    let linker = if opts.no_fast_linker {
        crate::linker::LinkerChoice {
            name: "default-ld".to_string(),
            rustflags: Vec::new(),
        }
    } else {
        detect_fast_linker()
    };
    let plan = build_tuning_plan(subcmd, opts, slots, linker.name, linker.rustflags);

    let run_id = format!(
        "{}_{}",
        std::process::id(),
        RUN_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let hits_file = cas_dir.join("tmp").join(format!("run_{run_id}.hits"));
    let misses_file = cas_dir.join("tmp").join(format!("run_{run_id}.misses"));
    let _ = fs::remove_file(&hits_file);
    let _ = fs::remove_file(&misses_file);

    let mut cmd = Command::new("cargo");
    cmd.arg(subcmd)
        .args(&cargo_args)
        .env("RUSTC_WRAPPER", &self_exe)
        .env("VARGO_WRAPPER_MODE", "1")
        .env("VARGO_CAS_DIR", &cas_dir)
        .env("VARGO_RUN_ID", &run_id)
        .env("MALLOC_ARENA_MAX", "2")
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    if plan.incremental_off {
        cmd.env("CARGO_INCREMENTAL", "0");
    }
    if let Some(jobs) = plan.build_jobs {
        cmd.env("CARGO_BUILD_JOBS", jobs.to_string());
    }

    let encoded_flags = merge_encoded_rustflags(&plan.rustflags);
    if !encoded_flags.is_empty() {
        cmd.env_remove("RUSTFLAGS");
        cmd.env("CARGO_ENCODED_RUSTFLAGS", encoded_flags);
    }

    let code = match cmd.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("vargo: E2001: failed to start cargo: {e}");
            1
        }
    };

    let hits = file_len(&hits_file) as i64;
    let misses = file_len(&misses_file) as i64;
    let _ = fs::remove_file(&hits_file);
    let _ = fs::remove_file(&misses_file);

    let elapsed_ms = start.elapsed().as_millis() as i64;
    if let Some(ref d) = db {
        let _ = d.record_build_run(subcmd, elapsed_ms, hits, misses, &plan.linker_name);
    }

    eprintln!(
        "[vargo] {} exit={} time_ms={} hits={} misses={} linker={} ram_avail_mb={}/{} ram_slots={}",
        subcmd, code, elapsed_ms, hits, misses, plan.linker_name, mem.avail_mb, mem.total_mb, slots
    );
    code
}

fn merge_encoded_rustflags(extra: &[String]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Ok(existing) = std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        if !existing.is_empty() {
            parts.extend(existing.split('\x1f').map(String::from));
        }
    } else if let Ok(existing) = std::env::var("RUSTFLAGS") {
        parts.extend(existing.split_whitespace().map(String::from));
    }
    parts.extend(extra.iter().cloned());
    parts.join("\x1f")
}

fn exec_vanilla_cargo(subcmd: &str, cargo_args: &[String]) -> i32 {
    match Command::new("cargo")
        .arg(subcmd)
        .args(cargo_args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
    {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("vargo: E2001: failed to start cargo: {e}");
            1
        }
    }
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}
