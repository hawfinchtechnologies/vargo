//! Automatic fast-linker detection (`wild` -> `mold` -> `ld.lld` -> `ld.gold`).

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkerChoice {
    pub name: String,
    pub rustflags: Vec<String>,
}

/// Detects the fastest available linker on `PATH` and returns its label and `rustc` flags.
pub fn detect_fast_linker() -> LinkerChoice {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    detect_fast_linker_in_dirs(&dirs)
}

/// Deterministic linker detection over an explicit list of directories (testable without mutating `PATH`).
pub fn detect_fast_linker_in_dirs(dirs: &[PathBuf]) -> LinkerChoice {
    let has_clang = find_in_dirs("clang", dirs).is_some();

    if let Some(wild) = find_in_dirs("wild", dirs) {
        if has_clang {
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
        if has_clang {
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
