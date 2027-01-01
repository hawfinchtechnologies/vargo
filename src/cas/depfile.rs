//! Bounded Makefile `.d` depfile parser (fuzz target, <= 16 MB cap).
//! Extracts both file dependencies and `# env-dep:NAME[=VALUE]` comments (`H3`).

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const MAX_DEPFILE_BYTES: u64 = 16 * 1024 * 1024;
const ENV_DEP_PREFIX: &str = "# env-dep:";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedDepfile {
    pub files: Vec<String>,
    pub env_deps: Vec<String>,
}

/// Reads and parses a `rustc`-emitted `.d` file with a strict 16 MB upper bound (`SEC-006`).
pub fn read_and_parse_depfile(path: &Path) -> Result<Vec<String>, String> {
    read_and_parse_depfile_full(path).map(|p| p.files)
}

/// Reads and parses a `.d` file into both file paths and `# env-dep:` variable names.
pub fn read_and_parse_depfile_full(path: &Path) -> Result<ParsedDepfile, String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("E4001: failed to stat depfile: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("E3002: depfile is not a regular file".to_string());
    }
    if meta.len() > MAX_DEPFILE_BYTES {
        return Err("E4001: depfile exceeds 16 MB size limit".to_string());
    }

    let file = File::open(path).map_err(|e| format!("E4001: failed to open depfile: {e}"))?;
    let mut buf = Vec::with_capacity(meta.len().min(65536) as usize);
    file.take(MAX_DEPFILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("E4001: failed to read depfile: {e}"))?;
    if buf.len() as u64 > MAX_DEPFILE_BYTES {
        return Err("E4001: depfile exceeded 16 MB during read".to_string());
    }

    parse_depfile_full(&buf)
}

/// Parses Makefile `.d` bytes into a sorted, deduplicated list of dependency file paths.
/// Never panics on malformed input, invalid UTF-8, or truncated escapes (`SEC-006`).
pub fn parse_depfile_bytes(data: &[u8]) -> Result<Vec<String>, String> {
    parse_depfile_full(data).map(|p| p.files)
}

/// Parses Makefile `.d` bytes into sorted file dependencies and `# env-dep:` variable names.
/// Raw env values are intentionally discarded here to preserve secret isolation (`SEC-004`).
pub fn parse_depfile_full(data: &[u8]) -> Result<ParsedDepfile, String> {
    if data.len() as u64 > MAX_DEPFILE_BYTES {
        return Err("E4001: depfile exceeds 16 MB size limit".to_string());
    }
    let text = std::str::from_utf8(data).map_err(|_| "E4001: depfile is not valid UTF-8")?;

    let mut env_deps = BTreeSet::new();
    let mut logical_lines: Vec<String> = Vec::new();
    let mut current = String::new();

    for raw_line in text.lines() {
        let trimmed = raw_line.trim_end_matches('\r');
        if current.is_empty() {
            if let Some(rest) = trimmed.trim_start().strip_prefix(ENV_DEP_PREFIX) {
                let raw_name = rest.split_once('=').map(|(k, _)| k).unwrap_or(rest).trim();
                if is_valid_env_dep_name(raw_name) {
                    env_deps.insert(raw_name.to_string());
                }
                continue;
            }
        }

        if let Some(prefix) = trimmed.strip_suffix('\\') {
            current.push_str(prefix);
            current.push(' ');
        } else {
            current.push_str(trimmed);
            if !current.trim().is_empty() {
                logical_lines.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
    }
    if !current.trim().is_empty() {
        logical_lines.push(current);
    }

    let mut deps = BTreeSet::new();
    for line in &logical_lines {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let Some(rhs) = split_rule_rhs(line) else {
            continue;
        };
        for tok in tokenize_makefile_paths(rhs) {
            if !tok.is_empty() && !tok.contains('\0') {
                deps.insert(tok);
            }
        }
    }
    Ok(ParsedDepfile {
        files: deps.into_iter().collect(),
        env_deps: env_deps.into_iter().collect(),
    })
}

fn is_valid_env_dep_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && !name
            .bytes()
            .any(|b| b == 0 || b == b'\t' || b == b'\n' || b == b'\r')
}

/// Finds the rule separator `:` (skipping Windows drive prefixes like `C:\`) and returns RHS.
fn split_rule_rhs(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b':' {
            let next = bytes.get(i + 1).copied();
            if next.is_none() || matches!(next, Some(b' ' | b'\t')) {
                return Some(&line[i + 1..]);
            }
        }
        i += 1;
    }
    None
}

/// Splits whitespace-separated Makefile dependency tokens, handling `\ ` escaped spaces.
fn tokenize_makefile_paths(rhs: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = rhs.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek().copied() {
                Some(' ') => {
                    chars.next();
                    cur.push(' ');
                }
                Some('#') => {
                    chars.next();
                    cur.push('#');
                }
                Some('\\') => {
                    chars.next();
                    cur.push('\\');
                }
                _ => cur.push('\\'),
            },
            ' ' | '\t' => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
