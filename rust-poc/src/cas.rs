//! Hardlink Content-Addressable Store (CAS) manifest load, store, and restore.

pub use crate::cas_key::{compute_cache_key, disk_stats, hash_file};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

pub const OUT_DIR_TOKEN: &str = "__RFB_OUT_DIR__";

pub struct CachedEntry {
    pub blobs: Vec<(String, String)>,
    pub texts: Vec<(String, Vec<u8>)>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub fn ensure_cas_dirs(cas_dir: &Path) {
    let _ = fs::create_dir_all(cas_dir.join("blobs"));
    let _ = fs::create_dir_all(cas_dir.join("entries"));
    let _ = fs::create_dir_all(cas_dir.join("locks"));
    let _ = fs::create_dir_all(cas_dir.join("tmp"));
}

pub fn load_manifest(cas_dir: &Path, key: &str) -> Option<CachedEntry> {
    let path = cas_dir.join("entries").join(format!("{key}.manifest"));
    let data = fs::read(path).ok()?;
    let mut entry = CachedEntry {
        blobs: Vec::new(),
        texts: Vec::new(),
        stdout: Vec::new(),
        stderr: Vec::new(),
    };
    let mut pos = 0usize;
    while pos < data.len() {
        let nl = data[pos..].iter().position(|&b| b == b'\n')?;
        let line = std::str::from_utf8(&data[pos..pos + nl]).ok()?;
        pos += nl + 1;
        let parts: Vec<&str> = line.split('\t').collect();
        match parts.as_slice() {
            ["B", name, hash] => {
                if !cas_dir.join("blobs").join(hash).exists() {
                    return None;
                }
                entry.blobs.push(((*name).to_string(), (*hash).to_string()));
            }
            ["T", name, len_s] => {
                let len: usize = len_s.parse().ok()?;
                if pos + len > data.len() {
                    return None;
                }
                entry
                    .texts
                    .push(((*name).to_string(), data[pos..pos + len].to_vec()));
                pos += len + 1;
            }
            ["O", len_s] => {
                let len: usize = len_s.parse().ok()?;
                if pos + len > data.len() {
                    return None;
                }
                entry.stdout = data[pos..pos + len].to_vec();
                pos += len + 1;
            }
            ["E", len_s] => {
                let len: usize = len_s.parse().ok()?;
                if pos + len > data.len() {
                    return None;
                }
                entry.stderr = data[pos..pos + len].to_vec();
                pos += len + 1;
            }
            _ => return None,
        }
    }
    Some(entry)
}

pub fn restore_entry(cas_dir: &Path, out_dir: &str, entry: &CachedEntry) -> std::io::Result<()> {
    let out_path = Path::new(out_dir);
    fs::create_dir_all(out_path)?;
    for (name, hash) in &entry.blobs {
        let src = cas_dir.join("blobs").join(hash);
        let dst = out_path.join(name);
        let _ = fs::remove_file(&dst);
        if fs::hard_link(&src, &dst).is_err() {
            fs::copy(&src, &dst)?;
        }
    }
    for (name, bytes) in &entry.texts {
        let text = String::from_utf8_lossy(bytes);
        let rewritten = text.replace(OUT_DIR_TOKEN, out_dir);
        fs::write(out_path.join(name), rewritten.as_bytes())?;
    }
    Ok(())
}

pub fn store_entry(
    cas_dir: &Path,
    key: &str,
    out_dir: &str,
    artifact_names: &[String],
    stdout: &[u8],
    stderr: &[u8],
) -> std::io::Result<()> {
    let out_path = Path::new(out_dir);
    let mut buf = Vec::with_capacity(4096);
    let pid = std::process::id();

    for name in artifact_names {
        let full = out_path.join(name);
        if !full.is_file() {
            continue;
        }
        if name.ends_with(".d") {
            let raw = fs::read_to_string(&full).unwrap_or_default();
            let norm = raw.replace(out_dir, OUT_DIR_TOKEN);
            let nb = norm.as_bytes();
            let _ = writeln!(buf, "T\t{}\t{}", name, nb.len());
            buf.extend_from_slice(nb);
            buf.push(b'\n');
        } else {
            let blob_hash = hash_file(&full)?;
            let blob_path = cas_dir.join("blobs").join(&blob_hash);
            if !blob_path.exists() {
                let tmp = cas_dir.join("tmp").join(format!("b_{pid}_{blob_hash}"));
                let _ = fs::remove_file(&tmp);
                if fs::hard_link(&full, &tmp).is_err() {
                    let _ = fs::copy(&full, &tmp);
                }
                let _ = fs::rename(&tmp, &blob_path);
                let _ = fs::remove_file(&tmp);
            }
            let _ = writeln!(buf, "B\t{}\t{}", name, blob_hash);
        }
    }

    let out_norm = String::from_utf8_lossy(stdout).replace(out_dir, OUT_DIR_TOKEN);
    let err_norm = String::from_utf8_lossy(stderr).replace(out_dir, OUT_DIR_TOKEN);
    let _ = writeln!(buf, "O\t{}", out_norm.len());
    buf.extend_from_slice(out_norm.as_bytes());
    buf.push(b'\n');
    let _ = writeln!(buf, "E\t{}", err_norm.len());
    buf.extend_from_slice(err_norm.as_bytes());
    buf.push(b'\n');

    let tmp_m = cas_dir.join("tmp").join(format!("m_{pid}_{key}"));
    let final_m = cas_dir.join("entries").join(format!("{key}.manifest"));
    fs::write(&tmp_m, &buf)?;
    let _ = fs::rename(&tmp_m, &final_m);
    Ok(())
}

pub fn record_metric(cas_dir: &Path, hit: bool) {
    let file = cas_dir.join(if hit { "hits.log" } else { "misses.log" });
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(file) {
        let _ = f.write_all(b"1");
    }
}
