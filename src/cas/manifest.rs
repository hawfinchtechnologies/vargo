//! Bounded CAS manifest codec (`<= 8 MB`) with strict path confinement validation (`SEC-002`, `SEC-006`).

use crate::cas::link::{validate_artifact_name, validate_hex_digest};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

pub const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_STREAM_BYTES: usize = 4 * 1024 * 1024;
pub const OUT_DIR_TOKEN: &str = "__VARGO_OUT_DIR__";
pub const BUILD_OUT_DIR_TOKEN: &str = "__VARGO_BUILD_OUT_DIR__";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobRef {
    pub name: String,
    pub hash: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraDep {
    pub path: String,
    pub hash: String,
}

/// Hashed environment dependency from `.d` `# env-dep:` lines (never stores raw values, `SEC-004`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvDep {
    pub name: String,
    pub hash: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CachedEntry {
    pub blobs: Vec<BlobRef>,
    pub texts: Vec<(String, Vec<u8>)>,
    pub extra_deps: Vec<ExtraDep>,
    pub env_deps: Vec<EnvDep>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Validates an environment variable name stored in a manifest `V` record.
pub fn validate_env_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 256
        || name
            .bytes()
            .any(|b| b == 0 || b == b'\t' || b == b'\n' || b == b'\r')
    {
        return Err("E3002: unsafe environment dependency name in manifest".to_string());
    }
    Ok(())
}

/// Reads and parses a manifest file from disk with a hard 8 MB size cap.
pub fn read_manifest_file(path: &Path) -> Result<CachedEntry, String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("E4001: failed to stat manifest: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("E3002: manifest is not a regular file".to_string());
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err("E4001: manifest exceeds 8 MB size limit".to_string());
    }

    let file = File::open(path).map_err(|e| format!("E4001: failed to open manifest: {e}"))?;
    let mut buf = Vec::with_capacity(meta.len().min(65536) as usize);
    file.take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("E4001: failed to read manifest: {e}"))?;
    if buf.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("E4001: manifest exceeded 8 MB during read".to_string());
    }
    parse_manifest_bytes(&buf)
}

/// Parses a serialized v2 manifest. Validates all artifact names, digests, and bounds.
/// Guaranteed never to panic on arbitrary untrusted bytes (`SEC-006`).
pub fn parse_manifest_bytes(data: &[u8]) -> Result<CachedEntry, String> {
    if data.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("E4001: manifest exceeds 8 MB size limit".to_string());
    }
    if data.is_empty() {
        return Err("E4001: empty manifest".to_string());
    }

    let mut entry = CachedEntry::default();
    let mut pos = 0usize;
    let mut saw_version = false;

    while pos < data.len() {
        let rel_nl = data[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .ok_or_else(|| "E4001: truncated manifest record header".to_string())?;
        let line = std::str::from_utf8(&data[pos..pos + rel_nl])
            .map_err(|_| "E4001: invalid UTF-8 in manifest header".to_string())?;
        pos = pos
            .checked_add(rel_nl)
            .and_then(|p| p.checked_add(1))
            .ok_or_else(|| "E4001: manifest offset overflow".to_string())?;

        let parts: Vec<&str> = line.split('\t').collect();
        match parts.as_slice() {
            ["V", "2"] => {
                saw_version = true;
            }
            ["V", name, hash] => {
                validate_env_name(name)?;
                validate_hex_digest(hash)?;
                entry.env_deps.push(EnvDep {
                    name: (*name).to_string(),
                    hash: (*hash).to_string(),
                });
            }
            ["B", name, hash, size_s] => {
                validate_artifact_name(name)?;
                validate_hex_digest(hash)?;
                let size: u64 = size_s
                    .parse()
                    .map_err(|_| "E4001: invalid blob size in manifest".to_string())?;
                entry.blobs.push(BlobRef {
                    name: (*name).to_string(),
                    hash: (*hash).to_string(),
                    size,
                });
            }
            ["D", hash, len_s] => {
                validate_hex_digest(hash)?;
                let bytes = read_len_payload(data, &mut pos, len_s, 65536)?;
                let path = std::str::from_utf8(bytes)
                    .map_err(|_| "E4001: invalid UTF-8 in dependency path".to_string())?;
                if path.is_empty() || path.contains('\0') {
                    return Err("E3002: unsafe dependency path in manifest".to_string());
                }
                entry.extra_deps.push(ExtraDep {
                    path: path.to_string(),
                    hash: (*hash).to_string(),
                });
            }
            ["T", name, len_s] => {
                validate_artifact_name(name)?;
                let bytes = read_len_payload(data, &mut pos, len_s, MAX_MANIFEST_BYTES as usize)?;
                entry.texts.push(((*name).to_string(), bytes.to_vec()));
            }
            ["O", len_s] => {
                let bytes = read_len_payload(data, &mut pos, len_s, MAX_STREAM_BYTES)?;
                entry.stdout = bytes.to_vec();
            }
            ["E", len_s] => {
                let bytes = read_len_payload(data, &mut pos, len_s, MAX_STREAM_BYTES)?;
                entry.stderr = bytes.to_vec();
            }
            _ => return Err("E4001: unrecognized manifest record".to_string()),
        }
    }

    if !saw_version {
        return Err("E4001: missing manifest version header".to_string());
    }
    Ok(entry)
}

fn read_len_payload<'a>(
    data: &'a [u8],
    pos: &mut usize,
    len_s: &str,
    max_len: usize,
) -> Result<&'a [u8], String> {
    let len: usize = len_s
        .parse()
        .map_err(|_| "E4001: invalid payload length in manifest".to_string())?;
    if len > max_len {
        return Err("E4001: manifest payload exceeds allowed limit".to_string());
    }
    let end = pos
        .checked_add(len)
        .ok_or_else(|| "E4001: manifest payload length overflow".to_string())?;
    let next_pos = end
        .checked_add(1)
        .ok_or_else(|| "E4001: manifest trailer overflow".to_string())?;
    if next_pos > data.len() || data[end] != b'\n' {
        return Err("E4001: truncated manifest payload".to_string());
    }
    let slice = &data[*pos..end];
    *pos = next_pos;
    Ok(slice)
}

/// Serializes a validated `CachedEntry` into the v2 manifest wire format.
pub fn serialize_manifest(entry: &CachedEntry) -> Result<Vec<u8>, String> {
    let mut buf = Vec::with_capacity(4096);
    buf.extend_from_slice(b"V\t2\n");

    for blob in &entry.blobs {
        validate_artifact_name(&blob.name)?;
        validate_hex_digest(&blob.hash)?;
        let _ = writeln!(buf, "B\t{}\t{}\t{}", blob.name, blob.hash, blob.size);
    }

    for dep in &entry.extra_deps {
        validate_hex_digest(&dep.hash)?;
        if dep.path.is_empty() || dep.path.contains('\0') {
            return Err("E3002: unsafe dependency path rejected".to_string());
        }
        let pb = dep.path.as_bytes();
        let _ = writeln!(buf, "D\t{}\t{}", dep.hash, pb.len());
        buf.extend_from_slice(pb);
        buf.push(b'\n');
    }

    for env_dep in &entry.env_deps {
        validate_env_name(&env_dep.name)?;
        validate_hex_digest(&env_dep.hash)?;
        let _ = writeln!(buf, "V\t{}\t{}", env_dep.name, env_dep.hash);
    }

    for (name, bytes) in &entry.texts {
        validate_artifact_name(name)?;
        let _ = writeln!(buf, "T\t{}\t{}", name, bytes.len());
        buf.extend_from_slice(bytes);
        buf.push(b'\n');
    }

    let out_slice = &entry.stdout[..entry.stdout.len().min(MAX_STREAM_BYTES)];
    let _ = writeln!(buf, "O\t{}", out_slice.len());
    buf.extend_from_slice(out_slice);
    buf.push(b'\n');

    let err_slice = &entry.stderr[..entry.stderr.len().min(MAX_STREAM_BYTES)];
    let _ = writeln!(buf, "E\t{}", err_slice.len());
    buf.extend_from_slice(err_slice);
    buf.push(b'\n');

    if buf.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("E4001: serialized manifest exceeds 8 MB limit".to_string());
    }
    Ok(buf)
}
