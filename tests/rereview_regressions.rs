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

fn assert_flagdemo_active(ws: &Path, out: &std::process::Output) {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let run = Command::new(ws.join("target/debug/flagdemo"))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "CUSTOM_FLAG_ACTIVE"
    );
}

fn run_vargo_clean_rf(
    ws: &Path,
    args: &[&str],
    env_kv: Option<(&str, &str)>,
) -> std::process::Output {
    let mut cmd = Command::new(vargo_bin());
    cmd.args(args)
        .current_dir(ws)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_BUILD_RUSTFLAGS");
    if let Some((k, v)) = env_kv {
        cmd.env(k, v);
    }
    cmd.output().expect("vargo invocation")
}

#[test]
fn n1_e2e_preserves_env_cli_dotted_and_inline_rustflags() {
    let tmp = EphemeralDir::new("n1_e2e");

    let (ws1, cas1) = (tmp.path().join("ws_env"), tmp.path().join("cas1"));
    create_cfg_flag_crate(&ws1);
    let out1 = run_vargo_clean_rf(
        &ws1,
        &["build", "--cas", cas1.to_str().unwrap()],
        Some(("CARGO_BUILD_RUSTFLAGS", "--cfg custom_flag")),
    );
    assert_flagdemo_active(&ws1, &out1);

    let (ws2, cas2) = (tmp.path().join("ws_cli"), tmp.path().join("cas2"));
    create_cfg_flag_crate(&ws2);
    let out2 = run_vargo_clean_rf(
        &ws2,
        &[
            "build",
            "--cas",
            cas2.to_str().unwrap(),
            "--config",
            "build.rustflags=[\"--cfg\", \"custom_flag\"]",
        ],
        None,
    );
    assert_flagdemo_active(&ws2, &out2);

    let (ws3, cas3) = (tmp.path().join("ws_inline"), tmp.path().join("cas3"));
    create_cfg_flag_crate(&ws3);
    fs::create_dir_all(ws3.join(".cargo")).unwrap();
    fs::write(
        ws3.join(".cargo/config.toml"),
        "build = { rustflags = [\"--cfg\", \"custom_flag\"] }\n",
    )
    .unwrap();
    let out3 = run_vargo_clean_rf(&ws3, &["build", "--cas", cas3.to_str().unwrap()], None);
    assert_flagdemo_active(&ws3, &out3);
}

fn build_toggle(ws: &Path, cas: &Path, stamp: &str, wipe_target: bool) -> String {
    fs::write(ws.join("stamp.txt"), stamp).unwrap();
    if wipe_target {
        fs::remove_dir_all(ws.join("target")).unwrap();
    }
    let out = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(ws)
        .output()
        .expect("vargo toggle build");
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{stderr}");
    let run = Command::new(ws.join("target/debug/toggledemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), stamp);
    stderr
}

#[test]
fn n3_toggling_rustc_env_keeps_both_variants_without_churn() {
    let tmp = EphemeralDir::new("n3_toggle");
    let (ws, cas) = (tmp.path().join("ws"), tmp.path().join("cas"));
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
        "fn main() { println!(\"{}\", env!(\"VARGO_TOGGLE_STAMP\")); }\n",
    )
    .unwrap();

    build_toggle(&ws, &cas, "v1", false);
    let err2 = build_toggle(&ws, &cas, "v2", true);
    assert!(
        err2.contains("hits=0 misses=1"),
        "expected miss for v2: {err2}"
    );
    let err3 = build_toggle(&ws, &cas, "v1", true);
    assert!(err3.contains("hits=1 misses=0"), "v1 MUST hit (N3): {err3}");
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

    let out = run_vargo_clean_rf(
        &unrelated_cwd,
        &[
            "build",
            "--cas",
            cas.to_str().unwrap(),
            "--manifest-path",
            repo.join("Cargo.toml").to_str().unwrap(),
        ],
        None,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("preserving project rustflags"), "{stderr}");
    assert!(
        stderr.contains("other_repo/.cargo/config.toml")
            || stderr.contains("other_repo\\.cargo\\config.toml"),
        "{stderr}"
    );
    assert!(
        stderr.contains("debug=config") && stderr.contains("linker=config"),
        "{stderr}"
    );
    assert!(repo
        .join(format!(
            "target/debug/flagdemo{}",
            std::env::consts::EXE_SUFFIX
        ))
        .is_file());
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
    let entries = cas.join("entries");
    assert!(!entries.join(format!("{base_evicted}.envkeys")).exists());
    assert!(!entries.join(format!("{base_orphan}.envkeys")).exists());
}

#[test]
fn p1_strict_mode_preserves_incremental_for_non_primary_workspace_crates() {
    let tmp = EphemeralDir::new("p1_strict_inc");
    let (ws, cas) = (tmp.path().join("ws"), tmp.path().join("cas"));
    fs::create_dir_all(ws.join("dep_lib/src")).unwrap();
    fs::create_dir_all(ws.join("app/src")).unwrap();
    for (rel, body) in [
        ("Cargo.toml", "[workspace]\nmembers = [\"app\", \"dep_lib\"]\nresolver = \"2\"\n"),
        ("dep_lib/Cargo.toml", "[package]\nname = \"dep_lib\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
        ("dep_lib/src/lib.rs", "pub fn answer() -> u32 { 42 }\n"),
        ("app/Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\ndep_lib = { path = \"../dep_lib\" }\n"),
        ("app/src/main.rs", "fn main() { println!(\"{}\", dep_lib::answer()); }\n"),
    ] {
        fs::write(ws.join(rel), body).unwrap();
    }

    let out = Command::new(vargo_bin())
        .args([
            "build",
            "--strict",
            "-p",
            "app",
            "--cas",
            cas.to_str().unwrap(),
        ])
        .current_dir(&ws)
        .env_remove("CI")
        .env("CARGO_INCREMENTAL", "1")
        .output()
        .expect("vargo build --strict -p app");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let names: Vec<String> = fs::read_dir(ws.join("target/debug/incremental"))
        .expect("target/debug/incremental must exist")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        names.iter().any(|n| n.starts_with("app-")),
        "missing app inc: {names:?}"
    );
    assert!(
        names.iter().any(|n| n.starts_with("dep_lib-")),
        "missing dep_lib inc: {names:?}"
    );
}
