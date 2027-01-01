//! CLI argument parser, stable error codes (`E1001`–`E5999`), and subcommand dispatcher.

use crate::cargo_driver::run_cargo;
use crate::cas::stats_gc::{compute_disk_stats, gc_all, gc_lru};
use crate::doctor::{init_snippet, run_doctor};
use std::path::PathBuf;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CargoOpts {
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

/// Resolves the default CAS directory (`VARGO_CAS_DIR`, `XDG_CACHE_HOME/vargo`, or `~/.cache/vargo`).
pub fn default_cas_dir() -> PathBuf {
    if let Ok(v) = std::env::var("VARGO_CAS_DIR") {
        if !v.is_empty() {
            return PathBuf::from(v);
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if !local.is_empty() {
                return PathBuf::from(local).join("vargo").join("cache");
            }
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("vargo");
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".cache").join("vargo")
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

    match args[0].as_str() {
        "-h" | "--help" | "help" => Ok(CommandAction::Help),
        "-V" | "--version" | "version" => Ok(CommandAction::Version),
        "build" | "check" | "test" | "run" | "bench" => {
            let opts = parse_cargo_opts(&args[1..])?;
            Ok(CommandAction::Cargo {
                subcmd: args[0].clone(),
                opts,
            })
        }
        "stats" => parse_stats_args(&args[1..]),
        "gc" => parse_gc_args(&args[1..]),
        "doctor" => parse_doctor_args(&args[1..]),
        "init" => Ok(CommandAction::Init),
        other => Err(format!("E1001: unknown command '{other}'")),
    }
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
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "E1001: --cas requires a directory path".to_string())?;
                opts.cas_dir = Some(PathBuf::from(val));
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
    let mut cas_dir = None;
    let mut dirs = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--cas" {
            let val = args
                .get(i + 1)
                .ok_or_else(|| "E1001: --cas requires a directory path".to_string())?;
            cas_dir = Some(PathBuf::from(val));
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
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "E1001: --cas requires a directory path".to_string())?;
                cas_dir = Some(PathBuf::from(val));
                i += 2;
            }
            "--max-gb" => {
                let val = args
                    .get(i + 1)
                    .ok_or_else(|| "E1001: --max-gb requires a number".to_string())?;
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
            other => {
                return Err(format!("E1001: unknown gc flag '{other}'"));
            }
        }
    }
    Ok(CommandAction::Gc {
        cas_dir,
        max_gb,
        all,
    })
}

fn parse_doctor_args(args: &[String]) -> Result<CommandAction, String> {
    let mut cas_dir = None;
    let mut i = 0usize;
    while i < args.len() {
        if args[i] == "--cas" {
            let val = args
                .get(i + 1)
                .ok_or_else(|| "E1001: --cas requires a directory path".to_string())?;
            cas_dir = Some(PathBuf::from(val));
            i += 2;
        } else {
            return Err(format!("E1001: unknown doctor flag '{}'", args[i]));
        }
    }
    Ok(CommandAction::Doctor { cas_dir })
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
                dirs.push(cas_dir.unwrap_or_else(default_cas_dir));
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
        } => {
            let dir = cas_dir.unwrap_or_else(default_cas_dir);
            if all {
                match gc_all(&dir) {
                    Ok(()) => {
                        println!("cleared {}", dir.display());
                        0
                    }
                    Err(e) => {
                        eprintln!("vargo: {e}");
                        1
                    }
                }
            } else {
                let budget_gb = max_gb.unwrap_or(10.0);
                let max_bytes = (budget_gb * 1024.0 * 1024.0 * 1024.0) as u64;
                match gc_lru(&dir, max_bytes) {
                    Ok(rep) => {
                        println!(
                            "entries_removed={} blobs_removed={} bytes_freed={} remaining_bytes={}",
                            rep.entries_removed,
                            rep.blobs_removed,
                            rep.bytes_freed,
                            rep.remaining_bytes
                        );
                        0
                    }
                    Err(e) => {
                        eprintln!("vargo: {e}");
                        1
                    }
                }
            }
        }
        CommandAction::Doctor { cas_dir } => {
            let dir = cas_dir.unwrap_or_else(default_cas_dir);
            match run_doctor(&dir) {
                Ok(report) => {
                    print!("{report}");
                    0
                }
                Err(e) => {
                    eprintln!("vargo: {e}");
                    1
                }
            }
        }
        CommandAction::Init => {
            print!("{}", init_snippet());
            0
        }
    }
}

pub fn print_usage() {
    println!("vargo {VERSION} — Fast Cargo build accelerator");
    println!("Usage:");
    println!("  vargo build|check|test|run|bench [--cas DIR] [--fast-dev] [--strict] [--no-fast-linker] [--changed] [cargo args...]");
    println!("  vargo stats [--cas DIR] [dirs...]");
    println!("  vargo gc [--cas DIR] [--max-gb N | --all]");
    println!("  vargo doctor [--cas DIR]");
    println!("  vargo init");
}
