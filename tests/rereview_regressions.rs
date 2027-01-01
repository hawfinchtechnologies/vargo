//! End-to-end regression tests for Re-review findings N1, N3, and N5.

mod common;

use common::{vargo_bin, EphemeralDir};
use std::fs;
use std::path::Path;
use std::process::Command;

fn create_cfg_flag_crate(ws: &Path) {
    fs::create_dir_all(ws.join("src")).unwrap();
    fs::write(
        ws.join("Cargo.toml"),
        "[package]\nname = \"flagdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        ws.join("src/main.rs"),
        "fn main() {\n    #[cfg(custom_flag)]\n    println!(\"CUSTOM_FLAG_ACTIVE\");\n    #[cfg(not(custom_flag))]\n    println!(\"CUSTOM_FLAG_MISSING\");\n}\n",
    )
    .unwrap();
}

#[test]
fn n1_e2e_preserves_env_cli_dotted_and_inline_rustflags() {
    let tmp = EphemeralDir::new("n1_e2e");

    // 1. CARGO_BUILD_RUSTFLAGS
    let ws1 = tmp.path().join("ws_env");
    let cas1 = tmp.path().join("cas1");
    create_cfg_flag_crate(&ws1);
    let out1 = Command::new(vargo_bin())
        .args(["build", "--cas", cas1.to_str().unwrap()])
        .current_dir(&ws1)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env("CARGO_BUILD_RUSTFLAGS", "--cfg custom_flag")
        .output()
        .expect("vargo build with CARGO_BUILD_RUSTFLAGS");
    assert!(
        out1.status.success(),
        "{}",
        String::from_utf8_lossy(&out1.stderr)
    );
    let r1 = Command::new(ws1.join("target/debug/flagdemo"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&r1.stdout).trim(),
        "CUSTOM_FLAG_ACTIVE"
    );

    // 2. --config build.rustflags=[...]
    let ws2 = tmp.path().join("ws_cli");
    let cas2 = tmp.path().join("cas2");
    create_cfg_flag_crate(&ws2);
    let out2 = Command::new(vargo_bin())
        .args([
            "build",
            "--cas",
            cas2.to_str().unwrap(),
            "--config",
            "build.rustflags=[\"--cfg\", \"custom_flag\"]",
        ])
        .current_dir(&ws2)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS")
        .output()
        .expect("vargo build with --config build.rustflags");
    assert!(
        out2.status.success(),
        "{}",
        String::from_utf8_lossy(&out2.stderr)
    );
    let r2 = Command::new(ws2.join("target/debug/flagdemo"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&r2.stdout).trim(),
        "CUSTOM_FLAG_ACTIVE"
    );

    // 3. Inline TOML `build = { rustflags = [...] }`
    let ws3 = tmp.path().join("ws_inline");
    let cas3 = tmp.path().join("cas3");
    create_cfg_flag_crate(&ws3);
    fs::create_dir_all(ws3.join(".cargo")).unwrap();
    fs::write(
        ws3.join(".cargo/config.toml"),
        "build = { rustflags = [\"--cfg\", \"custom_flag\"] }\n",
    )
    .unwrap();
    let out3 = Command::new(vargo_bin())
        .args(["build", "--cas", cas3.to_str().unwrap()])
        .current_dir(&ws3)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS")
        .output()
        .expect("vargo build with inline build.rustflags");
    assert!(
        out3.status.success(),
        "{}",
        String::from_utf8_lossy(&out3.stderr)
    );
    let r3 = Command::new(ws3.join("target/debug/flagdemo"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&r3.stdout).trim(),
        "CUSTOM_FLAG_ACTIVE"
    );
}

#[test]
fn n3_toggling_rustc_env_keeps_both_variants_without_churn() {
    let tmp = EphemeralDir::new("n3_toggle");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(ws.join("src")).unwrap();

    fs::write(
        ws.join("Cargo.toml"),
        "[package]\nname = \"toggledemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        ws.join("build.rs"),
        "fn main() {\n    println!(\"cargo:rerun-if-changed=stamp.txt\");\n    let s = std::fs::read_to_string(\"stamp.txt\").unwrap();\n    println!(\"cargo:rustc-env=VARGO_TOGGLE_STAMP={}\", s.trim());\n}\n",
    )
    .unwrap();
    fs::write(
        ws.join("src/main.rs"),
        "fn main() {\n    println!(\"{}\", env!(\"VARGO_TOGGLE_STAMP\"));\n}\n",
    )
    .unwrap();

    // Build 1: v1 -> miss, stores variant v1.
    fs::write(ws.join("stamp.txt"), "v1").unwrap();
    let b1 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build 1 (v1)");
    assert!(
        b1.status.success(),
        "{}",
        String::from_utf8_lossy(&b1.stderr)
    );
    let r1 = Command::new(ws.join("target/debug/toggledemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r1.stdout).trim(), "v1");

    // Build 2: v2 -> clean miss (does NOT purge v1), stores variant v2.
    fs::write(ws.join("stamp.txt"), "v2").unwrap();
    fs::remove_dir_all(ws.join("target")).unwrap();
    let b2 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build 2 (v2)");
    assert!(
        b2.status.success(),
        "{}",
        String::from_utf8_lossy(&b2.stderr)
    );
    let err2 = String::from_utf8_lossy(&b2.stderr);
    assert!(
        err2.contains("hits=0 misses=1"),
        "expected miss for v2: {err2}"
    );
    let r2 = Command::new(ws.join("target/debug/toggledemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r2.stdout).trim(), "v2");

    // Build 3: back to v1 -> MUST HIT cache with zero churn!
    fs::write(ws.join("stamp.txt"), "v1").unwrap();
    fs::remove_dir_all(ws.join("target")).unwrap();
    let b3 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build 3 (v1 hit)");
    assert!(
        b3.status.success(),
        "{}",
        String::from_utf8_lossy(&b3.stderr)
    );
    let err3 = String::from_utf8_lossy(&b3.stderr);
    assert!(err3.contains("hits=1 misses=0"), "v1 MUST hit (N3): {err3}");
    let r3 = Command::new(ws.join("target/debug/toggledemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r3.stdout).trim(), "v1");
}

#[test]
fn n5_e2e_manifest_path_respects_target_repo_cargo_config() {
    let tmp = EphemeralDir::new("n5_manifest");
    let unrelated_cwd = tmp.path().join("elsewhere");
    let repo = tmp.path().join("other_repo");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(&unrelated_cwd).unwrap();
    create_cfg_flag_crate(&repo);
    fs::create_dir_all(repo.join(".cargo")).unwrap();
    fs::write(
        repo.join(".cargo/config.toml"),
        "build.rustflags = [\"--cfg\", \"custom_flag\"]\n",
    )
    .unwrap();

    let out = Command::new(vargo_bin())
        .args([
            "build",
            "--cas",
            cas.to_str().unwrap(),
            "--manifest-path",
            repo.join("Cargo.toml").to_str().unwrap(),
        ])
        .current_dir(&unrelated_cwd)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS")
        .output()
        .expect("vargo build --manifest-path from unrelated cwd");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("preserving project rustflags"),
        "expected .cargo/config.toml in --manifest-path dir to be detected: {stderr}"
    );
    assert!(
        stderr.contains("other_repo/.cargo/config.toml")
            || stderr.contains("other_repo\\.cargo\\config.toml"),
        "expected notice to reference target repo config path: {stderr}"
    );
    assert!(
        stderr.contains("debug=config") && stderr.contains("linker=config"),
        "expected vargo to skip rustflags tuning when target repo defines rustflags: {stderr}"
    );
    assert!(repo.join("target/debug/flagdemo").is_file());
}

#[test]
fn r1_env_variant_cap_evicts_oldest_variants() {
    use vargo::cas::link::ensure_cas_layout;
    use vargo::cas::{
        read_envkeys_index, register_env_variant, write_envkeys_index, EnvKeysIndex,
        MAX_ENV_VARIANTS,
    };

    let tmp = EphemeralDir::new("r1_cap");
    let cas = tmp.path().join("cas");
    ensure_cas_layout(&cas).unwrap();
    let base_key = "a".repeat(64);
    let env_name = "VARGO_R1_CAP_TEST_VAR";
    let initial: Vec<String> = (0..MAX_ENV_VARIANTS)
        .map(|i| {
            let vk = format!("{:064x}", i + 1);
            fs::write(cas.join("entries").join(format!("{vk}.manifest")), b"m").unwrap();
            vk
        })
        .collect();
    write_envkeys_index(
        &cas,
        &base_key,
        &EnvKeysIndex {
            names: vec![env_name.into()],
            variants: initial.clone(),
        },
    )
    .unwrap();

    let (new_key, evicted) =
        register_env_variant(&cas, &base_key, &[env_name.into()]).expect("register variant");
    assert_eq!(evicted, vec![initial[0].clone()]);
    let idx = read_envkeys_index(&cas.join("entries").join(format!("{base_key}.envkeys"))).unwrap();
    assert_eq!(idx.variants.len(), MAX_ENV_VARIANTS);
    assert_eq!(idx.variants.last().unwrap(), &new_key);
    assert!(!idx.variants.contains(&initial[0]));
}

#[test]
fn r2_gc_lru_sweeps_orphan_envkeys_files() {
    use vargo::cas::key::hash_bytes;
    use vargo::cas::link::ensure_cas_layout;
    use vargo::cas::stats_gc::gc_lru;
    use vargo::cas::{write_envkeys_index, EnvKeysIndex};
    use vargo::db::CasDb;

    let tmp = EphemeralDir::new("r2_gc_envkeys");
    let cas = tmp.path().join("cas");
    ensure_cas_layout(&cas).unwrap();
    let db = CasDb::open(&cas).unwrap();
    let (base_evicted, var_evicted, base_orphan) = ("b".repeat(64), "c".repeat(64), "d".repeat(64));

    let blob = vec![9u8; 4096];
    let blob_hash = hash_bytes(&blob);
    fs::write(cas.join("blobs").join(&blob_hash), &blob).unwrap();
    fs::write(
        cas.join("entries").join(format!("{var_evicted}.manifest")),
        b"m",
    )
    .unwrap();
    db.record_entry(
        &var_evicted,
        "envcrate",
        &format!("entries/{var_evicted}.manifest"),
        &[(blob_hash, 4096)],
    )
    .unwrap();
    write_envkeys_index(
        &cas,
        &base_evicted,
        &EnvKeysIndex {
            names: vec!["STAMP".into()],
            variants: vec![var_evicted],
        },
    )
    .unwrap();
    write_envkeys_index(
        &cas,
        &base_orphan,
        &EnvKeysIndex {
            names: vec!["STALE".into()],
            variants: vec!["e".repeat(64)],
        },
    )
    .unwrap();

    let rep = gc_lru(&cas, 0).expect("gc_lru to 0 bytes");
    assert_eq!(rep.entries_removed, 1);
    assert!(!cas
        .join("entries")
        .join(format!("{base_evicted}.envkeys"))
        .exists());
    assert!(!cas
        .join("entries")
        .join(format!("{base_orphan}.envkeys"))
        .exists());
}
