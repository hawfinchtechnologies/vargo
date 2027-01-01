//! Diff-aware transitive workspace package selector for `vargo test --changed` (`REQ-011`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspacePackage {
    pub name: String,
    pub manifest_dir: PathBuf,
    pub dep_names: Vec<String>,
}

/// Computes all workspace packages affected by uncommitted git changes plus their
/// transitive reverse dependencies.
pub fn changed_packages(repo_dir: &Path) -> Result<Vec<String>, String> {
    let changed_files = collect_git_changed_files(repo_dir)?;
    if changed_files.is_empty() {
        return Ok(Vec::new());
    }
    let packages = load_workspace_packages(repo_dir)?;
    Ok(compute_affected_packages(&packages, &changed_files))
}

/// Pure reverse-dependency closure calculation (unit-testable without spawning git/cargo).
pub fn compute_affected_packages(
    packages: &[WorkspacePackage],
    changed_files: &[PathBuf],
) -> Vec<String> {
    let ws_names: BTreeSet<&str> = packages.iter().map(|p| p.name.as_str()).collect();
    let mut rev_deps: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for pkg in packages {
        for dep in &pkg.dep_names {
            if ws_names.contains(dep.as_str()) {
                rev_deps
                    .entry(dep.as_str())
                    .or_default()
                    .push(pkg.name.as_str());
            }
        }
    }

    let mut affected: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();

    for file in changed_files {
        for pkg in packages {
            if file.starts_with(&pkg.manifest_dir) && affected.insert(pkg.name.clone()) {
                queue.push_back(pkg.name.clone());
            }
        }
    }

    while let Some(cur) = queue.pop_front() {
        if let Some(dependents) = rev_deps.get(cur.as_str()) {
            for &dep in dependents {
                if affected.insert(dep.to_string()) {
                    queue.push_back(dep.to_string());
                }
            }
        }
    }

    affected.into_iter().collect()
}

fn collect_git_changed_files(repo_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = BTreeSet::new();

    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(repo_dir)
        .output()
        .map_err(|e| format!("E2001: failed to run git status: {e}"))?;
    if !status.status.success() {
        return Err("E2001: git status failed (not a git repository?)".to_string());
    }
    let text = String::from_utf8_lossy(&status.stdout);
    for line in text.lines() {
        if line.len() < 4 {
            continue;
        }
        let raw_path = line[3..].trim();
        let target = raw_path
            .rsplit_once(" -> ")
            .map(|(_, dst)| dst)
            .unwrap_or(raw_path)
            .trim_matches('"');
        if !target.is_empty() {
            files.insert(repo_dir.join(target));
        }
    }

    if let Ok(diff) = Command::new("git")
        .args(["diff", "--name-only", "HEAD"])
        .current_dir(repo_dir)
        .output()
    {
        if diff.status.success() {
            for line in String::from_utf8_lossy(&diff.stdout).lines() {
                let p = line.trim();
                if !p.is_empty() {
                    files.insert(repo_dir.join(p));
                }
            }
        }
    }

    Ok(files.into_iter().collect())
}

fn load_workspace_packages(repo_dir: &Path) -> Result<Vec<WorkspacePackage>, String> {
    let out = Command::new("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(repo_dir)
        .output()
        .map_err(|e| format!("E2001: failed to run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err("E2001: cargo metadata failed".to_string());
    }
    let text = std::str::from_utf8(&out.stdout)
        .map_err(|_| "E4001: cargo metadata output is not UTF-8".to_string())?;
    Ok(parse_cargo_metadata_packages(text))
}

/// Minimal zero-dependency parser extracting `name`, `manifest_path`, and `dependencies[].name`
/// from `cargo metadata --no-deps --format-version 1`.
pub fn parse_cargo_metadata_packages(json: &str) -> Vec<WorkspacePackage> {
    let Some(pkgs_start) = json.find("\"packages\":[") else {
        return Vec::new();
    };
    let slice = &json[pkgs_start + "\"packages\":[".len()..];
    let mut packages = Vec::new();
    let mut pos = 0usize;

    while let Some(obj) = extract_next_object(slice, &mut pos) {
        let Some(name) = extract_json_string(obj, "\"name\":") else {
            continue;
        };
        let Some(manifest_path) = extract_json_string(obj, "\"manifest_path\":") else {
            continue;
        };
        let manifest_dir = Path::new(&manifest_path)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        let mut dep_names = Vec::new();
        if let Some(deps_idx) = obj.find("\"dependencies\":[") {
            let dep_slice = &obj[deps_idx + "\"dependencies\":[".len()..];
            let mut dpos = 0usize;
            while let Some(dobj) = extract_next_object(dep_slice, &mut dpos) {
                if let Some(dname) = extract_json_string(dobj, "\"name\":") {
                    dep_names.push(dname);
                }
            }
        }
        packages.push(WorkspacePackage {
            name,
            manifest_dir,
            dep_names,
        });
    }
    packages
}

fn extract_next_object<'a>(s: &'a str, pos: &mut usize) -> Option<&'a str> {
    let bytes = s.as_bytes();
    let mut i = *pos;
    let mut in_str = false;
    let mut esc = false;
    let mut start = None;
    let mut depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b']' if depth == 0 => {
                *pos = i + 1;
                return None;
            }
            b'{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            b'}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    *pos = i + 1;
                    return start.map(|st| &s[st..=i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    *pos = bytes.len();
    None
}

fn extract_json_string(obj: &str, key: &str) -> Option<String> {
    let idx = obj.find(key)?;
    let rest = obj[idx + key.len()..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            _ => out.push(c),
        }
    }
    None
}
