//! Environment diagnostics (`vargo doctor`) and setup snippet generator (`vargo init`).

use crate::cas::link::{ensure_cas_layout, probe_hardlink_support};
use crate::linker::{detect_fast_linker, probe_clang_ld_path_support};
use crate::ram_guard::mem_probe::probe_mem_mb;
use crate::ram_guard::{allowed_slots_for, RamConfig};
use std::path::Path;
use std::process::Command;

/// Runs environment checks (permissions, hardlinks, RAM budget, linker, toolchain).
/// Never prints host environment variables (`SEC-004`, `PRV-002`).
pub fn run_doctor(cas_dir: &Path) -> Result<String, String> {
    ensure_cas_layout(cas_dir)?;

    let hardlinks_ok = probe_hardlink_support(cas_dir);
    let mem = probe_mem_mb();
    let ram_cfg = RamConfig::from_env();
    let slots = allowed_slots_for(mem.avail_mb, ram_cfg);
    let linker = detect_fast_linker();
    let clang_ld_path = match probe_clang_ld_path_support() {
        Some(true) => "supported",
        Some(false) => "unsupported (clang < 12)",
        None => "clang not found",
    };

    let cargo_bin = std::env::var("CARGO")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "cargo".to_string());
    let cargo_ver = tool_version(&cargo_bin);
    let rustc_ver = tool_version("rustc");

    let mut out = String::new();
    out.push_str("vargo doctor\n");
    out.push_str("------------\n");
    out.push_str(&format!("cache_dir:      {}\n", cas_dir.display()));
    out.push_str("cache_perms:    ok (owner-only)\n");
    out.push_str(&format!(
        "hardlinks:      {}\n",
        if hardlinks_ok {
            "supported"
        } else {
            "fallback-copy"
        }
    ));
    out.push_str(&format!(
        "ram_mb:         {} available / {} total\n",
        mem.avail_mb, mem.total_mb
    ));
    out.push_str(&format!(
        "ram_guard:      {} concurrent slots (reserve={} MiB, per_job={} MiB, max={})\n",
        slots, ram_cfg.reserve_mb, ram_cfg.per_job_mb, ram_cfg.max_jobs
    ));
    out.push_str(&format!("linker:         {}\n", linker.name));
    out.push_str(&format!("clang_ld_path:  {clang_ld_path}\n"));
    out.push_str(&format!("cargo:          {cargo_ver}\n"));
    out.push_str(&format!("rustc:          {rustc_ver}\n"));
    Ok(out)
}

/// Returns copy-pasteable configuration snippets for `.cargo/config.toml` and shell profiles.
pub fn init_snippet() -> String {
    let mut out = String::new();
    out.push_str("# Option 1: Enable vargo automatically for Cargo in .cargo/config.toml\n");
    out.push_str("[build]\n");
    out.push_str("rustc-wrapper = \"vargo\"\n\n");
    out.push_str("# Option 2: Enable via shell environment\n");
    out.push_str("export RUSTC_WRAPPER=\"vargo\"\n\n");
    out.push_str("# Temporary bypass (kill switch)\n");
    out.push_str("VARGO_DISABLE=1 vargo build\n");
    out
}

fn tool_version(bin: &str) -> String {
    Command::new(bin)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "not found".to_string())
}
