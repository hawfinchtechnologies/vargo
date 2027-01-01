//! CAS unit & security tests: depfile parser, manifest codec, disk stats, LRU GC,
//! `TEST-SEC-001` (blob integrity), `TEST-SEC-002` (path traversal/symlink), `TEST-SEC-006` (bounds).

mod common;

use common::EphemeralDir;
use std::fs;
use vargo::cas::depfile::{parse_depfile_bytes, MAX_DEPFILE_BYTES};
use vargo::cas::key::hash_bytes;
use vargo::cas::link::{ensure_cas_layout, validate_artifact_name};
use vargo::cas::manifest::{
    parse_manifest_bytes, serialize_manifest, BlobRef, CachedEntry, EnvDep, ExtraDep,
    MAX_MANIFEST_BYTES,
};
use vargo::cas::restore_verified;
use vargo::cas::stats_gc::{compute_disk_stats, gc_lru};
use vargo::db::CasDb;

#[test]
fn depfile_parser_handles_continuations_escaped_spaces_and_windows_paths() {
    let sample = b"target/debug/app: src/main.rs \\\n  src/my\\ file.rs C:\\work\\data.bin\n";
    let deps = parse_depfile_bytes(sample).expect("parse valid depfile");
    assert_eq!(
        deps,
        vec![
            "C:\\work\\data.bin".to_string(),
            "src/main.rs".to_string(),
            "src/my file.rs".to_string()
        ]
    );
}

#[test]
fn manifest_round_trip_and_disk_stats_dedup() {
    let tmp = EphemeralDir::new("cas_rt");
    let d1 = tmp.path().join("a");
    let d2 = tmp.path().join("b");
    fs::create_dir_all(&d1).unwrap();
    fs::create_dir_all(&d2).unwrap();

    let payload = vec![42u8; 4096];
    let f1 = d1.join("blob.bin");
    let f2 = d2.join("blob.bin");
    fs::write(&f1, &payload).unwrap();
    fs::hard_link(&f1, &f2).unwrap();

    let stats = compute_disk_stats(&[d1, d2]);
    assert_eq!(stats.files, 2);
    assert_eq!(stats.logical_bytes, 8192);
    #[cfg(unix)]
    {
        assert_eq!(stats.physical_bytes, 4096);
        assert_eq!(stats.unique_inodes, 1);
        assert!((stats.saved_pct - 50.0).abs() < 0.1);
    }

    let hash = hash_bytes(&payload);
    let entry = CachedEntry {
        blobs: vec![BlobRef {
            name: "libfoo.rlib".to_string(),
            hash: hash.clone(),
            size: 4096,
        }],
        texts: vec![(
            "libfoo.d".to_string(),
            b"libfoo.rlib: src/lib.rs\n".to_vec(),
        )],
        extra_deps: vec![ExtraDep {
            path: "assets/data.bin".to_string(),
            hash: hash.clone(),
        }],
        env_deps: vec![EnvDep {
            name: "BUILD_STAMP".to_string(),
            hash,
        }],
        stdout: b"ok\n".to_vec(),
        stderr: b"warn\n".to_vec(),
    };
    let wire = serialize_manifest(&entry).expect("serialize");
    let parsed = parse_manifest_bytes(&wire).expect("parse");
    assert_eq!(parsed, entry);
}

#[test]
fn test_sec_001_corrupted_blob_rejected_and_purged() {
    let tmp = EphemeralDir::new("sec_001");
    let cas = tmp.path().join("cas");
    let out_dir = tmp.path().join("out");
    ensure_cas_layout(&cas).unwrap();

    let original = b"legitimate rlib artifact contents";
    let digest = hash_bytes(original);
    let blob_path = cas.join("blobs").join(&digest);

    // Corrupt a single byte in the cached blob on disk.
    let mut tampered = original.to_vec();
    tampered[0] ^= 0xFF;
    fs::write(&blob_path, &tampered).unwrap();

    let entry = CachedEntry {
        blobs: vec![BlobRef {
            name: "libdemo.rlib".to_string(),
            hash: digest,
            size: original.len() as u64,
        }],
        ..CachedEntry::default()
    };

    let err = restore_verified(&cas, out_dir.to_str().unwrap(), &entry)
        .expect_err("corrupted blob MUST fail closed");
    assert!(err.contains("E3001"), "unexpected error: {err}");
    assert!(!blob_path.exists(), "corrupted blob must be purged");
    assert!(
        !out_dir.join("libdemo.rlib").exists(),
        "corrupted artifact must never be written to out_dir"
    );
}

#[test]
fn test_sec_002_path_traversal_and_symlink_rejected() {
    let bad_names = [
        "",
        ".",
        "..",
        "../evil",
        "../../.bashrc",
        "sub/file.rlib",
        "sub\\file.rlib",
        "bad\0name",
    ];
    for name in bad_names {
        let err = validate_artifact_name(name).expect_err("traversal name must fail");
        assert!(err.contains("E3002"), "name={name:?} err={err}");
    }

    // Crafted raw manifest with `../../.bashrc`.
    let digest = "a".repeat(64);
    let crafted = format!("V\t2\nB\t../../.bashrc\t{digest}\t10\nO\t0\n\nE\t0\n\n");
    let err = parse_manifest_bytes(crafted.as_bytes()).expect_err("crafted manifest must fail");
    assert!(err.contains("E3002"), "err={err}");

    // Symlink target inside out_dir must also be refused.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let tmp = EphemeralDir::new("sec_002_sym");
        let cas = tmp.path().join("cas");
        let out_dir = tmp.path().join("out");
        let outside = tmp.path().join("outside_secret.txt");
        ensure_cas_layout(&cas).unwrap();
        fs::create_dir_all(&out_dir).unwrap();
        fs::write(&outside, b"do-not-overwrite").unwrap();

        let data = b"cached-data";
        let hash = hash_bytes(data);
        fs::write(cas.join("blobs").join(&hash), data).unwrap();
        symlink(&outside, out_dir.join("libevil.rlib")).unwrap();

        let entry = CachedEntry {
            blobs: vec![BlobRef {
                name: "libevil.rlib".to_string(),
                hash,
                size: data.len() as u64,
            }],
            ..CachedEntry::default()
        };
        let err = restore_verified(&cas, out_dir.to_str().unwrap(), &entry)
            .expect_err("symlink target must be rejected");
        assert!(err.contains("E3002"), "err={err}");
        assert_eq!(fs::read(&outside).unwrap(), b"do-not-overwrite");
    }
}

#[test]
fn test_sec_006_malformed_and_oversized_parsers_never_panic() {
    let malformed_inputs: &[&[u8]] = &[
        b"",
        b"V\t2\n",
        b"V\t2\nO\t999999999999999999999999\n",
        b"V\t2\nT\tfoo.d\t10\nabc",
        b"V\t2\nB\tfoo.rlib\tnot_a_hex_hash\t12\n",
        b"\xff\xfe\xfd\x00\x01",
    ];
    for sample in malformed_inputs {
        let _ = parse_manifest_bytes(sample);
        let _ = parse_depfile_bytes(sample);
    }

    // Oversized manifest (> 8 MB) and depfile (> 16 MB) must be rejected cleanly.
    let big_manifest = vec![b'a'; (MAX_MANIFEST_BYTES as usize) + 1];
    assert!(parse_manifest_bytes(&big_manifest).is_err());

    let big_depfile = vec![b'a'; (MAX_DEPFILE_BYTES as usize) + 1];
    assert!(parse_depfile_bytes(&big_depfile).is_err());
}

#[test]
fn gc_lru_evicts_oldest_entries_to_budget() {
    let tmp = EphemeralDir::new("gc_lru");
    let cas = tmp.path().join("cas");
    ensure_cas_layout(&cas).unwrap();
    let db = CasDb::open(&cas).unwrap();

    let b1 = vec![1u8; 4096];
    let b2 = vec![2u8; 4096];
    let h1 = hash_bytes(&b1);
    let h2 = hash_bytes(&b2);
    let k1 = "1".repeat(64);
    let k2 = "2".repeat(64);

    fs::write(cas.join("blobs").join(&h1), &b1).unwrap();
    fs::write(cas.join("blobs").join(&h2), &b2).unwrap();
    fs::write(cas.join("entries").join(format!("{k1}.manifest")), b"m1").unwrap();
    fs::write(cas.join("entries").join(format!("{k2}.manifest")), b"m2").unwrap();

    db.record_entry(
        &k1,
        "old_crate",
        "entries/1.manifest",
        &[(h1.clone(), 4096)],
    )
    .unwrap();
    db.record_entry(
        &k2,
        "new_crate",
        "entries/2.manifest",
        &[(h2.clone(), 4096)],
    )
    .unwrap();

    let rep = gc_lru(&cas, 4096).expect("gc_lru succeeds");
    assert_eq!(rep.entries_removed, 1);
    assert_eq!(rep.blobs_removed, 1);
    assert_eq!(rep.bytes_freed, 4096);
    assert_eq!(rep.remaining_bytes, 4096);
    assert!(!cas.join("blobs").join(&h1).exists());
    assert!(cas.join("blobs").join(&h2).exists());
}

#[test]
fn fuzz_corpus_seeds_parse_without_panicking() {
    let corpus_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/corpus");

    let mut manifest_count = 0usize;
    for entry in fs::read_dir(corpus_root.join("manifest_parser")).expect("manifest corpus dir") {
        let path = entry.expect("dir entry").path();
        if path.is_file() {
            let data = fs::read(&path).expect("read manifest seed");
            let _ = parse_manifest_bytes(&data);
            manifest_count += 1;
        }
    }
    assert!(
        manifest_count > 0,
        "manifest_parser corpus must not be empty"
    );

    let mut depfile_count = 0usize;
    for entry in fs::read_dir(corpus_root.join("depfile_parser")).expect("depfile corpus dir") {
        let path = entry.expect("dir entry").path();
        if path.is_file() {
            let data = fs::read(&path).expect("read depfile seed");
            let _ = parse_depfile_bytes(&data);
            depfile_count += 1;
        }
    }
    assert!(depfile_count > 0, "depfile_parser corpus must not be empty");

    let mut cli_count = 0usize;
    for entry in fs::read_dir(corpus_root.join("cli_parser")).expect("cli corpus dir") {
        let path = entry.expect("dir entry").path();
        if path.is_file() {
            let data = fs::read(&path).expect("read cli seed");
            let args: Vec<String> = data
                .split(|&b| b == b'\n')
                .take(64)
                .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
                .collect();
            let _ = vargo::cli::parse_args(&args);
            cli_count += 1;
        }
    }
    assert!(cli_count > 0, "cli_parser corpus must not be empty");
}
