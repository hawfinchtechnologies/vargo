//! CLI argument parser, stable error codes (`E1001`–`E5999`), and subcommand dispatcher.

use crate::cargo_driver::run_cargo;
use crate::cas::stats_gc::{compute_disk_stats, gc_all, gc_lru};
use crate::doctor::{init_snippet, run_doctor};
use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoOpts {
    pub toolchain: Option<String>,
    pub cas_dir: Option<PathBuf>,
    pub fast_dev: bool,
    pub strict: bool,
    pub no_fast_linker: bool,
    pub changed: bool,
    pub cargo_args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CommandAction {
    Cargo {
        subcmd: String,
        opts: CargoOpts,
    },
    Stats {
        cas_dir: Option<PathBuf>,
        dirs: Vec<PathBuf>,
    },
    Gc {
        cas_dir: Option<PathBuf>,
        max_gb: Option<f64>,
        all: bool,
    },
    Doctor {
        cas_dir: Option<PathBuf>,
    },
    Init,
    Help,
    Version,
}

/// Resolves the default CAS directory (`VARGO_CAS_DIR`, `LOCALAPPDATA`, `XDG_CACHE_HOME/vargo`,
/// or `$HOME/.cache/vargo`). Returns `E4001` if none is set rather than falling back to `.` (`L4`).
pub fn default_cas_dir() -> Result<PathBuf, String> {
    if let Ok(v) = std::env::var("VARGO_CAS_DIR") {
        if !v.is_empty() {
            return Ok(PathBuf::from(v));
        }
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.is_empty() {
            return Ok(PathBuf::from(local).join("vargo").join("cache"));
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
        if !xdg.is_empty() {
            return Ok(PathBuf::from(xdg).join("vargo"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return Ok(PathBuf::from(home).join(".cache").join("vargo"));
        }
    }
    Err(
        "E4001: cannot determine cache directory (set VARGO_CAS_DIR, XDG_CACHE_HOME, or HOME)"
            .to_string(),
    )
}

/// Parses CLI arguments (excluding `argv[0]`) into a validated `CommandAction`.
pub fn parse_args(args: &[String]) -> Result<CommandAction, String> {
    if args.is_empty() {
        return Ok(CommandAction::Help);
    }
    for arg in args {
        if arg.contains('\0') {
            return Err("E1001: argument contains invalid NUL byte".to_string());
        }
    }

    // Support leading rustup `+toolchain` selector, e.g. `vargo +nightly build` (`M10`).
    if args[0].starts_with('+') && args[0].len() > 1 {
        let Some(sub) = args.get(1) else {
            return Err("E1001: expected cargo subcommand after toolchain selector".to_string());
        };
        if !is_cargo_subcmd(sub) {
            return Err(format!("E1001: unknown command '{sub}'"));
        }
        let mut opts = parse_cargo_opts(&args[2..])?;
        opts.toolchain = Some(args[0].clone());
        return Ok(CommandAction::Cargo {
            subcmd: sub.clone(),
            opts,
        });
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => Ok(CommandAction::Help),
        "-V" | "--version" | "version" => Ok(CommandAction::Version),
        s if is_cargo_subcmd(s) => Ok(CommandAction::Cargo {
            subcmd: args[0].clone(),
            opts: parse_cargo_opts(&args[1..])?,
        }),
        "stats" => parse_stats_args(&args[1..]),
        "gc" => parse_gc_args(&args[1..]),
        "doctor" => parse_doctor_args(&args[1..]),
        "init" => Ok(CommandAction::Init),
        other => Err(format!("E1001: unknown command '{other}'")),
    }
}

fn is_cargo_subcmd(s: &str) -> bool {
    matches!(s, "build" | "check" | "test" | "run" | "bench")
}

fn req_val<'a>(args: &'a [String], i: usize, msg: &str) -> Result<&'a str, String> {
    args.get(i + 1)
        .map(String::as_str)
        .ok_or_else(|| msg.to_string())
}

fn parse_cargo_opts(args: &[String]) -> Result<CargoOpts, String> {
    let mut opts = CargoOpts::default();
    let mut i = 0usize;
    let mut passthrough_rest = false;

    while i < args.len() {
        if passthrough_rest {
            opts.cargo_args.push(args[i].clone());
            i += 1;
            continue;
        }
        match args[i].as_str() {
            "--" => {
                passthrough_rest = true;
                opts.cargo_args.push(args[i].clone());
                i += 1;
            }
            "--cas" => {
                let v = req_val(args, i, "E1001: --cas requires a directory path")?;
                opts.cas_dir = Some(PathBuf::from(v));
                i += 2;
            }
            "--fast-dev" => {
                opts.fast_dev = true;
                i += 1;
            }
            "--strict" => {
                opts.strict = true;
                i += 1;
            }
            "--no-fast-linker" => {
                opts.no_fast_linker = true;
                i += 1;
            }
            "--changed" => {
                opts.changed = true;
                i += 1;
            }
            _ => {
                opts.cargo_args.push(args[i].clone());
                i += 1;
            }
        }
    }
    Ok(opts)
}

fn parse_stats_args(args: &[String]) -> Result<CommandAction, String> {
    let (mut cas_dir, mut dirs, mut i) = (None, Vec::new(), 0);
    while i < args.len() {
        if args[i] == "--cas" {
            let v = req_val(args, i, "E1001: --cas requires a directory path")?;
            cas_dir = Some(PathBuf::from(v));
            i += 2;
        } else {
            dirs.push(PathBuf::from(&args[i]));
            i += 1;
        }
    }
    Ok(CommandAction::Stats { cas_dir, dirs })
}

fn parse_gc_args(args: &[String]) -> Result<CommandAction, String> {
    let mut cas_dir = None;
    let mut max_gb = None;
    let mut all = false;
    let mut i = 0usize;

    while i < args.len() {
        match args[i].as_str() {
            "--cas" => {
                cas_dir = Some(PathBuf::from(req_val(
                    args,
                    i,
                    "E1001: --cas requires a directory path",
                )?));
                i += 2;
            }
            "--max-gb" => {
                let val = req_val(args, i, "E1001: --max-gb requires a number")?;
                let parsed: f64 = val
                    .parse()
                    .map_err(|_| "E1001: --max-gb must be a non-negative number".to_string())?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return Err("E1001: --max-gb must be a non-negative finite number".to_string());
                }
                max_gb = Some(parsed);
                i += 2;
            }
            "--all" => {
                all = true;
                i += 1;
            }
            other => return Err(format!("E1001: unknown gc flag '{other}'")),
        }
    }
    Ok(CommandAction::Gc {
        cas_dir,
        max_gb,
        all,
    })
}

fn parse_doctor_args(args: &[String]) -> Result<CommandAction, String> {
    let (mut cas_dir, mut i) = (None, 0);
    while i < args.len() {
        if args[i] == "--cas" {
            let v = req_val(args, i, "E1001: --cas requires a directory path")?;
            cas_dir = Some(PathBuf::from(v));
            i += 2;
        } else {
            return Err(format!("E1001: unknown doctor flag '{}'", args[i]));
        }
    }
    Ok(CommandAction::Doctor { cas_dir })
}

fn resolve_cas_dir(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    explicit.map(Ok).unwrap_or_else(default_cas_dir)
}

/// Runs the parsed CLI command and returns the process exit code.
pub fn run_cli(args: &[String]) -> i32 {
    let action = match parse_args(args) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("vargo: {err}");
            return 2;
        }
    };

    match action {
        CommandAction::Help => {
            print_usage();
            0
        }
        CommandAction::Version => {
            println!("vargo {VERSION}");
            0
        }
        CommandAction::Cargo { subcmd, opts } => run_cargo(&subcmd, &opts),
        CommandAction::Stats { cas_dir, mut dirs } => {
            if dirs.is_empty() {
                match resolve_cas_dir(cas_dir) {
                    Ok(d) => dirs.push(d),
                    Err(e) => return report_err(&e),
                }
            }
            let st = compute_disk_stats(&dirs);
            println!(
                "logical_bytes={} physical_bytes={} saved_pct={:.1} files={} unique_inodes={}",
                st.logical_bytes, st.physical_bytes, st.saved_pct, st.files, st.unique_inodes
            );
            0
        }
        CommandAction::Gc {
            cas_dir,
            max_gb,
            all,
        } => run_gc_cmd(cas_dir, max_gb, all),
        CommandAction::Doctor { cas_dir } => {
            match resolve_cas_dir(cas_dir).and_then(|d| run_doctor(&d)) {
                Ok(report) => {
                    print!("{report}");
                    0
                }
                Err(e) => report_err(&e),
            }
        }
        CommandAction::Init => {
            print!("{}", init_snippet());
            0
        }
    }
}

fn run_gc_cmd(cas_dir: Option<PathBuf>, max_gb: Option<f64>, all: bool) -> i32 {
    let dir = match resolve_cas_dir(cas_dir) {
        Ok(d) => d,
        Err(e) => return report_err(&e),
    };
    if all {
        return match gc_all(&dir) {
            Ok(()) => {
                println!("cleared {}", dir.display());
                0
            }
            Err(e) => report_err(&e),
        };
    }
    let max_bytes = (max_gb.unwrap_or(10.0) * 1024.0 * 1024.0 * 1024.0) as u64;
    match gc_lru(&dir, max_bytes) {
        Ok(rep) => {
            println!(
                "entries_removed={} blobs_removed={} bytes_freed={} remaining_bytes={}",
                rep.entries_removed, rep.blobs_removed, rep.bytes_freed, rep.remaining_bytes
            );
            0
        }
        Err(e) => report_err(&e),
    }
}

fn report_err(err: &str) -> i32 {
    eprintln!("vargo: {err}");
    1
}

pub fn print_usage() {
    print!(
        "vargo {VERSION} — Fast Cargo build accelerator\nUsage:\n  vargo [+toolchain] build|check|test|run|bench [--cas DIR] [--fast-dev] [--strict] [--no-fast-linker] [--changed] [cargo args...]\n  vargo stats [--cas DIR] [dirs...]\n  vargo gc [--cas DIR] [--max-gb N | --all]\n  vargo doctor [--cas DIR]\n  vargo init\n"
    );
}
