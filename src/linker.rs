//! Automatic fast-linker detection (`wild` -> `mold` -> `ld.lld` -> `ld.gold`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const MIN_CLANG_LD_PATH_MAJOR: u32 = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkerChoice {
    pub name: String,
    pub rustflags: Vec<String>,
}

/// Detects the fastest available ELF linker on `PATH` (Linux) and returns its label and `rustc` flags.
/// Non-Linux hosts (macOS Mach-O, Windows PE/MSVC) keep the system default linker to avoid ELF flag mismatches.
pub fn detect_fast_linker() -> LinkerChoice {
    #[cfg(target_os = "linux")]
    {
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
        detect_fast_linker_in_dirs(&dirs)
    }
    #[cfg(not(target_os = "linux"))]
    {
        LinkerChoice {
            name: "default-ld".to_string(),
            rustflags: Vec::new(),
        }
    }
}

/// Deterministic linker detection over an explicit list of directories (testable without mutating `PATH`).
/// Verifies `clang` supports `--ld-path=` (major >= 12) before selecting `wild` or `lld`.
pub fn detect_fast_linker_in_dirs(dirs: &[PathBuf]) -> LinkerChoice {
    let clang_ok = find_in_dirs("clang", dirs)
        .map(|p| clang_supports_ld_path(&p))
        .unwrap_or(false);

    if let Some(wild) = find_in_dirs("wild", dirs) {
        if clang_ok {
            return LinkerChoice {
                name: "wild".to_string(),
                rustflags: vec![
                    "-C".to_string(),
                    "linker=clang".to_string(),
                    "-C".to_string(),
                    format!("link-arg=--ld-path={}", wild.display()),
                ],
            };
        }
    }

    if find_in_dirs("mold", dirs).is_some() {
        return LinkerChoice {
            name: "mold".to_string(),
            rustflags: vec!["-C".to_string(), "link-arg=-fuse-ld=mold".to_string()],
        };
    }

    if let Some(lld) = find_in_dirs("ld.lld", dirs) {
        if clang_ok {
            return LinkerChoice {
                name: "lld".to_string(),
                rustflags: vec![
                    "-C".to_string(),
                    "linker=clang".to_string(),
                    "-C".to_string(),
                    format!("link-arg=--ld-path={}", lld.display()),
                ],
            };
        }
    }

    if find_in_dirs("ld.gold", dirs).is_some() {
        return LinkerChoice {
            name: "gold".to_string(),
            rustflags: vec!["-C".to_string(), "link-arg=-fuse-ld=gold".to_string()],
        };
    }

    LinkerChoice {
        name: "default-ld".to_string(),
        rustflags: Vec::new(),
    }
}

/// Checks whether `clang` on `PATH` supports `--ld-path=` (major version >= 12).
pub fn probe_clang_ld_path_support() -> Option<bool> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    find_in_dirs("clang", &dirs).map(|p| clang_supports_ld_path(&p))
}

/// Runs `<clang> --version` and verifies major version >= 12 (when `--ld-path=` was added).
pub fn clang_supports_ld_path(clang: &Path) -> bool {
    let Ok(out) = Command::new(clang).arg("--version").output() else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_clang_major_version(&text)
        .map(|major| major >= MIN_CLANG_LD_PATH_MAJOR)
        .unwrap_or(false)
}

/// Extracts the major version number from `clang --version` output.
pub fn parse_clang_major_version(text: &str) -> Option<u32> {
    let marker = "clang version ";
    let idx = text.find(marker)?;
    let rest = &text[idx + marker.len()..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

fn find_in_dirs(bin: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in dirs {
        let candidate = dir.join(bin);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{bin}.exe"));
            if is_executable_file(&exe) {
                return Some(exe);
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
