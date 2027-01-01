//! Hardlink / copy fallback, path confinement, and 0700/0600/0444 permission enforcement.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Creates `dir` (and parents) with `0700` permissions on Unix and refuses symlinks or
/// group/world-accessible directories (`SEC-003`).
/// Returns `E5001` strictly for security violations (symlinks, non-dir, unsafe perms)
/// and `E4001` for non-security filesystem I/O failures (read-only FS, disk full).
pub fn ensure_secure_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("E4001: failed to create cache directory: {e}"))?;
        set_private_dir_perms(dir)?;
    }

    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("E4001: failed to inspect cache directory: {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("E5001: cache directory must not be a symbolic link".to_string());
    }
    if !meta.is_dir() {
        return Err("E5001: cache path is not a directory".to_string());
    }

    verify_private_dir_perms(dir)?;
    Ok(())
}

/// Ensures the full CAS directory layout exists with `0700` permissions.
pub fn ensure_cas_layout(cas_dir: &Path) -> Result<(), String> {
    ensure_secure_dir(cas_dir)?;
    for sub in ["blobs", "entries", "locks", "tmp"] {
        ensure_secure_dir(&cas_dir.join(sub))?;
    }
    Ok(())
}

/// Verifies on Unix that `dir` is strictly owner-only (`mode & 0o077 == 0`).
pub fn verify_private_dir_perms(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::symlink_metadata(dir)
            .map_err(|e| format!("E4001: failed to read directory permissions: {e}"))?;
        let mode = meta.permissions().mode() & 0o777;
        if (mode & 0o077) != 0 {
            return Err(format!(
                "E5001: unsafe cache directory permissions ({mode:04o}); expected owner-only (0700)"
            ));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

/// Sets `0700` permissions on a directory on Unix.
pub fn set_private_dir_perms(dir: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("E4001: failed to set 0700 permissions: {e}"))?;
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
    }
    Ok(())
}

/// Sets `0600` permissions on a file on Unix.
pub fn set_private_file_perms(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Sets read-only permissions (`0444`, or `0555` if executable) on a stored CAS blob so
/// accidental in-place edits (`strip`/`patchelf`) cannot silently mutate shared inodes (`M3`).
pub fn set_readonly_blob_perms(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let cur = fs::symlink_metadata(path)?.permissions().mode();
        let mode = if (cur & 0o111) != 0 { 0o555 } else { 0o444 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Removes a file, clearing read-only permissions first if needed (e.g. `0444` blobs).
pub fn remove_file_force(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            let _ = set_private_file_perms(path);
            fs::remove_file(path).map_err(|_| first_err)
        }
    }
}

/// Validates that an artifact filename is a single safe path component (`SEC-002`).
pub fn validate_artifact_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name.starts_with("..")
    {
        return Err("E3002: unsafe artifact filename rejected".to_string());
    }
    let p = Path::new(name);
    let mut comps = p.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err("E3002: unsafe artifact path component rejected".to_string()),
    }
}

/// Validates that a BLAKE3 hex digest is strictly 64 lowercase hexadecimal characters.
pub fn validate_hex_digest(hex: &str) -> Result<(), String> {
    if hex.len() != 64
        || !hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("E3002: invalid content digest format".to_string());
    }
    Ok(())
}

/// Verifies `target` stays strictly inside `parent` and is not a symlink (`SEC-002`).
pub fn verify_dir_confinement(parent: &Path, target: &Path) -> Result<(), String> {
    let canon_parent = fs::canonicalize(parent)
        .map_err(|e| format!("E3002: failed to resolve output directory: {e}"))?;
    let Some(target_parent) = target.parent() else {
        return Err("E3002: target has no parent directory".to_string());
    };
    let canon_target_parent = fs::canonicalize(target_parent)
        .map_err(|e| format!("E3002: failed to resolve target parent: {e}"))?;
    if canon_target_parent != canon_parent {
        return Err("E3002: target path escapes output directory".to_string());
    }
    if let Ok(meta) = fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() {
            return Err("E3002: refusing to overwrite symbolic link target".to_string());
        }
    }
    Ok(())
}

/// Writes `data` to `path` with `0600` permissions on Unix, refusing to follow symlinks.
pub fn write_private_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts.open(path)?;
    file.write_all(data)?;
    file.flush()?;
    Ok(())
}

/// Atomically writes `data` to `dst` via a private temporary file in `tmp_dir`.
pub fn atomic_write_private(
    tmp_dir: &Path,
    dst: &Path,
    prefix: &str,
    data: &[u8],
) -> io::Result<()> {
    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = tmp_dir.join(format!("{prefix}_{pid}_{seq}.tmp"));
    let _ = fs::remove_file(&tmp);
    write_private_file(&tmp, data)?;
    if let Err(e) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Atomically hardlinks `src` to `dst` via a sibling temp file and `rename` (`L5`),
/// falling back to a full copy on cross-device (`EXDEV`) or filesystems without hardlinks.
/// Refuses symlink sources and symlink destinations.
pub fn hardlink_or_copy(src: &Path, dst: &Path) -> io::Result<()> {
    let src_meta = fs::symlink_metadata(src)?;
    if src_meta.file_type().is_symlink() || !src_meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source artifact is not a regular file",
        ));
    }
    if let Ok(dst_meta) = fs::symlink_metadata(dst) {
        if dst_meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refusing to overwrite symbolic link",
            ));
        }
    }

    let dst_dir = dst.parent().unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dst_dir.join(format!(".vargo_tmp_{pid}_{seq}"));
    let _ = remove_file_force(&tmp);

    if fs::hard_link(src, &tmp).is_err() {
        if let Err(e) = fs::copy(src, &tmp) {
            let _ = remove_file_force(&tmp);
            return Err(e);
        }
    }
    if let Err(e) = fs::rename(&tmp, dst) {
        let _ = remove_file_force(&tmp);
        return Err(e);
    }
    Ok(())
}

/// Probes whether the filesystem hosting `cas_dir` supports hardlinks.
pub fn probe_hardlink_support(cas_dir: &Path) -> bool {
    let tmp_dir = cas_dir.join("tmp");
    if fs::create_dir_all(&tmp_dir).is_err() {
        return false;
    }
    let pid = std::process::id();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let src = tmp_dir.join(format!("hl_probe_src_{pid}_{seq}"));
    let dst = tmp_dir.join(format!("hl_probe_dst_{pid}_{seq}"));
    let ok = write_private_file(&src, b"vargo-probe").is_ok() && fs::hard_link(&src, &dst).is_ok();
    let _ = fs::remove_file(&dst);
    let _ = fs::remove_file(&src);
    ok
}
