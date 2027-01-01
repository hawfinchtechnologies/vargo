//! Cargo subcommand driver: cold-build tuning, fast linker wiring, RAM Guard, and run metrics.

pub use crate::cargo_config::{
    build_tuning_plan, is_non_dev_profile, splice_changed_packages, TuningPlan,
};

use crate::cargo_config::{
    detect_cli_config_overrides, detect_env_config_rustflags, merge_encoded_rustflags,
    resolve_project_dir, scan_cargo_configs,
};
use crate::cas::key::query_rustc_version_id;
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

/// Executes `cargo <subcmd>` with `vargo` as `RUSTC_WRAPPER` and cold-build tuning.
pub fn run_cargo(subcmd: &str, opts: &CargoOpts) -> i32 {
    // Kill switch: bypass vargo entirely and invoke vanilla cargo (`REQ-001`).
    if std::env::var("VARGO_DISABLE").ok().as_deref() == Some("1") {
        return exec_vanilla_cargo(opts.toolchain.as_deref(), subcmd, &opts.cargo_args);
    }

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let project_dir = resolve_project_dir(&cwd, &opts.cargo_args);
    let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vargo"));
    let cfg_scan = scan_cargo_configs(&project_dir);
    let (cli_has_rf, cli_wrapper) = detect_cli_config_overrides(&opts.cargo_args);

    // Do not silently overwrite an existing non-vargo RUSTC_WRAPPER (`M10`, `N1`).
    if let Some(existing) = detect_external_wrapper(
        &self_exe,
        cfg_scan.rustc_wrapper.as_ref(),
        cli_wrapper.as_deref(),
    ) {
        eprintln!(
            "[vargo] warning: existing rustc wrapper '{existing}' detected; running cargo without overriding wrapper"
        );
        return exec_vanilla_cargo(opts.toolchain.as_deref(), subcmd, &opts.cargo_args);
    }

    let cas_dir = match opts.cas_dir.clone() {
        Some(d) => d,
        None => match default_cas_dir() {
            Ok(d) => d,
            Err(err) => {
                eprintln!("[vargo] warning: {err}; falling back to vanilla cargo");
                return exec_vanilla_cargo(opts.toolchain.as_deref(), subcmd, &opts.cargo_args);
            }
        },
    };

    if let Err(err) = ensure_cas_layout(&cas_dir) {
        if err.starts_with("E5001:") {
            eprintln!("vargo: {err}");
            return 1;
        }
        eprintln!("[vargo] warning: cache unavailable ({err}); falling back to vanilla cargo");
        return exec_vanilla_cargo(opts.toolchain.as_deref(), subcmd, &opts.cargo_args);
    }

    let db = match CasDb::open(&cas_dir) {
        Ok(d) => Some(d),
        Err(err) => {
            eprintln!(
                "[vargo] warning: cache index unavailable ({err}); falling back to vanilla cargo"
            );
            return exec_vanilla_cargo(opts.toolchain.as_deref(), subcmd, &opts.cargo_args);
        }
    };

    let mut cargo_args = opts.cargo_args.clone();
    if opts.changed && subcmd == "test" {
        match changed_packages(&project_dir) {
            Ok(pkgs) if pkgs.is_empty() => {
                eprintln!("[vargo] test --changed: no affected workspace packages");
                return 0;
            }
            Ok(pkgs) => splice_changed_packages(&mut cargo_args, &pkgs),
            Err(err) => {
                eprintln!("vargo: {err}");
                return 1;
            }
        }
    }

    let start = Instant::now();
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
    let errors_file = cas_dir.join("tmp").join(format!("run_{run_id}.errors"));
    let _ = fs::remove_file(&hits_file);
    let _ = fs::remove_file(&misses_file);
    let _ = fs::remove_file(&errors_file);

    // Precompute exact `rustc -vV` once per build in `project_dir` so `rust-toolchain.toml` is honored (`M1`, `N5`).
    let rustc_bin = std::env::var("RUSTC")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "rustc".to_string());
    let rustc_ver_id =
        query_rustc_version_id(&rustc_bin, opts.toolchain.as_deref(), Some(&project_dir));

    let cargo_bin = cargo_executable();
    let mut cmd = Command::new(&cargo_bin);
    if let Some(ref tc) = opts.toolchain {
        cmd.arg(tc);
    }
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

    if !rustc_ver_id.is_empty() {
        cmd.env("VARGO_RUSTC_VERSION_ID", &rustc_ver_id);
    }
    if plan.incremental_off {
        cmd.env("CARGO_INCREMENTAL", "0");
    }
    if opts.strict {
        cmd.env("VARGO_STRICT", "1");
    } else {
        cmd.env_remove("VARGO_STRICT");
    }
    if let Some(jobs) = plan.build_jobs {
        cmd.env("CARGO_BUILD_JOBS", jobs.to_string());
    }

    // Preserve project rustflags from `--config`, `CARGO_BUILD_RUSTFLAGS`, `CARGO_TARGET_*_RUSTFLAGS`,
    // or `.cargo/config*` rather than wiping them via CARGO_ENCODED_RUSTFLAGS (`H1`, `N1`).
    let env_has_rustflags = std::env::var("CARGO_ENCODED_RUSTFLAGS")
        .ok()
        .filter(|s| !s.is_empty())
        .is_some()
        || std::env::var("RUSTFLAGS")
            .ok()
            .filter(|s| !s.is_empty())
            .is_some();

    let project_rf_source: Option<String> = if cli_has_rf {
        Some("--config argument".to_string())
    } else if let Some(env_var) = detect_env_config_rustflags() {
        Some(format!("env {env_var}"))
    } else {
        cfg_scan
            .rustflags_source
            .as_ref()
            .map(|p| p.display().to_string())
    };

    let mut effective_debug = plan.debug_label.clone();
    let mut effective_linker = plan.linker_name.clone();
    if !env_has_rustflags {
        if let Some(ref src_label) = project_rf_source {
            eprintln!(
                "[vargo] preserving project rustflags from {src_label} (skipping vargo rustflags tuning)"
            );
            effective_debug = "config".to_string();
            effective_linker = "config".to_string();
        } else {
            let encoded_flags = merge_encoded_rustflags(&plan.rustflags);
            if !encoded_flags.is_empty() {
                cmd.env_remove("RUSTFLAGS");
                cmd.env("CARGO_ENCODED_RUSTFLAGS", encoded_flags);
            }
        }
    } else {
        let encoded_flags = merge_encoded_rustflags(&plan.rustflags);
        if !encoded_flags.is_empty() {
            cmd.env_remove("RUSTFLAGS");
            cmd.env("CARGO_ENCODED_RUSTFLAGS", encoded_flags);
        }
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
    let store_errors = file_len(&errors_file) as i64;
    let _ = fs::remove_file(&hits_file);
    let _ = fs::remove_file(&misses_file);
    let _ = fs::remove_file(&errors_file);

    let elapsed_ms = start.elapsed().as_millis() as i64;
    if let Some(ref d) = db {
        let _ = d.record_build_run(subcmd, elapsed_ms, hits, misses, &effective_linker);
    }

    let jobs_label = plan
        .build_jobs
        .map(|j| j.to_string())
        .unwrap_or_else(|| "default".to_string());
    let inc_label = plan.inc_label.as_str();
    let err_suffix = if store_errors > 0 {
        format!(" store_errors={store_errors}")
    } else {
        String::new()
    };

    eprintln!(
        "[vargo] {} exit={} time_ms={} hits={} misses={}{} mode={} debug={} jobs={} inc={} linker={} ram_avail_mb={}/{} ram_slots={}",
        subcmd,
        code,
        elapsed_ms,
        hits,
        misses,
        err_suffix,
        plan.mode,
        effective_debug,
        jobs_label,
        inc_label,
        effective_linker,
        mem.avail_mb,
        mem.total_mb,
        slots
    );
    code
}

fn detect_external_wrapper(
    self_exe: &Path,
    cfg_wrapper: Option<&(PathBuf, String)>,
    cli_wrapper: Option<&str>,
) -> Option<String> {
    for var in ["RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"] {
        if let Ok(val) = std::env::var(var) {
            if !val.is_empty() && !is_vargo_wrapper(&val, self_exe) {
                return Some(val);
            }
        }
    }
    if let Some(val) = cli_wrapper {
        if !val.is_empty() && !is_vargo_wrapper(val, self_exe) {
            return Some(val.to_string());
        }
    }
    if let Some((_, val)) = cfg_wrapper {
        if !val.is_empty() && !is_vargo_wrapper(val, self_exe) {
            return Some(val.clone());
        }
    }
    None
}

fn is_vargo_wrapper(val: &str, self_exe: &Path) -> bool {
    let p = Path::new(val);
    if p == self_exe {
        return true;
    }
    let base = p.file_name().and_then(|s| s.to_str()).unwrap_or(val);
    base == "vargo" || base == "vargo.exe"
}

fn cargo_executable() -> String {
    std::env::var("CARGO")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "cargo".to_string())
}

fn exec_vanilla_cargo(toolchain: Option<&str>, subcmd: &str, cargo_args: &[String]) -> i32 {
    let cargo_bin = cargo_executable();
    let mut cmd = Command::new(&cargo_bin);
    if let Some(tc) = toolchain {
        cmd.arg(tc);
    }
    match cmd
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
