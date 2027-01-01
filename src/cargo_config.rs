//! `.cargo/config.toml` scanner and pure Cargo tuning plan helpers (`H1`, `H2`, `M8`, `M9`, `M10`).

pub use crate::cargo_toml_scan::inspect_config_text;
use crate::cli::CargoOpts;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_CONFIG_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoConfigScan {
    pub rustflags_source: Option<PathBuf>,
    pub rustc_wrapper: Option<(PathBuf, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuningPlan {
    pub rustflags: Vec<String>,
    pub build_jobs: Option<usize>,
    pub linker_name: String,
    pub incremental_off: bool,
    pub inc_label: String,
    pub mode: String,
    pub debug_label: String,
}

/// Scans project ancestor `.cargo/config[.toml]` files and user `CARGO_HOME` config
/// for configured `rustflags` (`[build]` or `[target.*]`) and `[build] rustc-wrapper`.
pub fn scan_cargo_configs(cwd: &Path) -> CargoConfigScan {
    let mut scan = CargoConfigScan::default();
    for path in candidate_config_paths(cwd) {
        let Some(text) = read_bounded_text(&path) else {
            continue;
        };
        let (has_rf, wrapper) = inspect_config_text(&text);
        if has_rf && scan.rustflags_source.is_none() {
            scan.rustflags_source = Some(path.clone());
        }
        if let Some(w) = wrapper {
            if scan.rustc_wrapper.is_none() {
                scan.rustc_wrapper = Some((path.clone(), w));
            }
        }
        if scan.rustflags_source.is_some() && scan.rustc_wrapper.is_some() {
            break;
        }
    }
    scan
}

/// Resolves the project directory for `.cargo/config*`, `rust-toolchain.toml`, and `rustc -vV`
/// from `--manifest-path <PATH>` / `--manifest-path=<PATH>` (before `--`), falling back to `cwd` (`N5`).
pub fn resolve_project_dir(cwd: &Path, cargo_args: &[String]) -> PathBuf {
    let mut i = 0usize;
    while i < cargo_args.len() {
        let a = &cargo_args[i];
        if a == "--" {
            break;
        }
        let manifest_opt = if a == "--manifest-path" {
            i += 1;
            cargo_args.get(i).map(String::as_str)
        } else {
            a.strip_prefix("--manifest-path=")
        };
        if let Some(raw) = manifest_opt {
            if !raw.is_empty() {
                let p = Path::new(raw);
                let full = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    cwd.join(p)
                };
                if let Some(parent) = full.parent() {
                    if !parent.as_os_str().is_empty() {
                        return parent.to_path_buf();
                    }
                }
                return cwd.to_path_buf();
            }
        }
        i += 1;
    }
    cwd.to_path_buf()
}

/// Detects Cargo env-config rustflags overrides (`CARGO_BUILD_RUSTFLAGS` or
/// `CARGO_TARGET_<TRIPLE>_RUSTFLAGS`) that `CARGO_ENCODED_RUSTFLAGS` would shadow (`N1`).
pub fn detect_env_config_rustflags() -> Option<String> {
    detect_env_config_rustflags_in(std::env::vars())
}

/// Pure testable core of `detect_env_config_rustflags`.
pub fn detect_env_config_rustflags_in(
    vars: impl IntoIterator<Item = (String, String)>,
) -> Option<String> {
    let mut target_hit: Option<String> = None;
    for (k, v) in vars {
        if v.is_empty() {
            continue;
        }
        if k == "CARGO_BUILD_RUSTFLAGS" {
            return Some(k);
        }
        if k.starts_with("CARGO_TARGET_")
            && k.ends_with("_RUSTFLAGS")
            && k.len() > "CARGO_TARGET__RUSTFLAGS".len()
            && target_hit.is_none()
        {
            target_hit = Some(k);
        }
    }
    target_hit
}

/// Detects `--config <KV>` / `--config=<KV>` CLI arguments setting `rustflags` or `rustc-wrapper` (`N1`).
pub fn detect_cli_config_overrides(cargo_args: &[String]) -> (bool, Option<String>) {
    let mut has_rf = false;
    let mut wrapper: Option<String> = None;
    let mut i = 0usize;
    while i < cargo_args.len() {
        let a = &cargo_args[i];
        if a == "--" {
            break;
        }
        let kv_opt = if a == "--config" {
            i += 1;
            cargo_args.get(i).map(String::as_str)
        } else {
            a.strip_prefix("--config=")
        };
        if let Some(kv) = kv_opt {
            let (rf, w) = inspect_config_text(kv);
            has_rf |= rf;
            if wrapper.is_none() {
                wrapper = w;
            }
        }
        i += 1;
    }
    (has_rf, wrapper)
}

/// Returns true if the Cargo invocation targets a non-dev profile (`--release`, `-r`, `bench`,
/// or `--profile <name>` / `--profile=<name>` where `<name>` is neither `dev` nor `test`) (`M9`).
pub fn is_non_dev_profile(subcmd: &str, cargo_args: &[String]) -> bool {
    if subcmd == "bench" {
        return true;
    }
    let mut i = 0usize;
    while i < cargo_args.len() {
        let a = &cargo_args[i];
        if a == "--" {
            break;
        }
        if a == "--release" || a == "-r" {
            return true;
        }
        if a == "--profile" {
            if let Some(name) = cargo_args.get(i + 1) {
                if name != "dev" && name != "test" {
                    return true;
                }
            }
            i += 2;
            continue;
        }
        if let Some(name) = a.strip_prefix("--profile=") {
            if name != "dev" && name != "test" {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Splices `-p <pkg>` flags before the first `--` separator in `cargo_args` (`H2`).
pub fn splice_changed_packages(cargo_args: &mut Vec<String>, pkgs: &[String]) {
    let insert_at = cargo_args
        .iter()
        .position(|a| a == "--")
        .unwrap_or(cargo_args.len());
    let mut flags = Vec::with_capacity(pkgs.len() * 2);
    for pkg in pkgs {
        flags.push("-p".to_string());
        flags.push(pkg.clone());
    }
    cargo_args.splice(insert_at..insert_at, flags);
}

/// Computes the cold-build tuning flags for a Cargo invocation (pure and unit-testable).
pub fn build_tuning_plan(
    subcmd: &str,
    opts: &CargoOpts,
    slots: usize,
    linker_name: String,
    linker_flags: Vec<String>,
) -> TuningPlan {
    let is_release = is_non_dev_profile(subcmd, &opts.cargo_args);
    let user_set_jobs = opts
        .cargo_args
        .iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| a == "-j" || a == "--jobs" || a.starts_with("-j") || a.starts_with("--jobs="));

    let mut rustflags = Vec::new();
    if !opts.no_fast_linker {
        rustflags.extend(linker_flags);
    }

    let mut build_jobs = None;
    let (mode, debug_label, incremental_off, inc_label) = if is_release {
        (
            "release".to_string(),
            "profile".to_string(),
            !opts.strict,
            if opts.strict { "on" } else { "off" }.to_string(),
        )
    } else if opts.strict {
        (
            "strict".to_string(),
            "profile".to_string(),
            false,
            "on".to_string(),
        )
    } else if opts.fast_dev {
        rustflags.push("-C".to_string());
        rustflags.push("debuginfo=0".to_string());
        if !user_set_jobs {
            build_jobs = Some(slots.clamp(1, 4));
        }
        (
            "fast-dev".to_string(),
            "0".to_string(),
            true,
            "off".to_string(),
        )
    } else {
        rustflags.push("-C".to_string());
        rustflags.push("debuginfo=line-tables-only".to_string());
        if !user_set_jobs {
            build_jobs = Some(slots.clamp(1, 6));
        }
        (
            "default".to_string(),
            "line-tables-only".to_string(),
            false,
            "primary".to_string(),
        )
    };

    TuningPlan {
        rustflags,
        build_jobs,
        linker_name: if opts.no_fast_linker {
            "default-ld".to_string()
        } else {
            linker_name
        },
        incremental_off,
        inc_label,
        mode,
        debug_label,
    }
}

pub fn merge_encoded_rustflags(extra: &[String]) -> String {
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

fn candidate_config_paths(cwd: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let start = fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    for dir in start.ancestors() {
        let dot_cargo = dir.join(".cargo");
        out.push(dot_cargo.join("config.toml"));
        out.push(dot_cargo.join("config"));
    }

    if let Ok(ch) = std::env::var("CARGO_HOME") {
        if !ch.is_empty() {
            let p = PathBuf::from(ch);
            out.push(p.join("config.toml"));
            out.push(p.join("config"));
        }
    } else if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            let p = PathBuf::from(home).join(".cargo");
            out.push(p.join("config.toml"));
            out.push(p.join("config"));
        }
    }
    out
}

fn read_bounded_text(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity(meta.len().min(65536) as usize);
    file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_CONFIG_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}
