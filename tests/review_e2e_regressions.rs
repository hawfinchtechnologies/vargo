//! End-to-end regression tests for CODE_REVIEW.md findings:
//! H1 (`.cargo/config.toml` rustflags), H2 (`--changed` before `--`), H3 (`rustc-env` invalidation),
//! M2 (truncated diagnostics not cached), M6 (read-only CAS fallback), and concurrent builds.

mod common;

use common::{create_sample_workspace, vargo_bin, EphemeralDir};
use std::fs;
use std::process::Command;

#[test]
fn h1_preserves_project_cargo_config_rustflags() {
    let tmp = EphemeralDir::new("h1_cfg");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(ws.join("src")).unwrap();
    fs::create_dir_all(ws.join(".cargo")).unwrap();

    fs::write(
        ws.join("Cargo.toml"),
        "[package]\nname = \"cfgdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        ws.join(".cargo/config.toml"),
        "[build]\nrustflags = [\"--cfg\", \"custom_flag\"]\n",
    )
    .unwrap();
    fs::write(
        ws.join("src/main.rs"),
        "fn main() {\n    #[cfg(custom_flag)]\n    println!(\"CUSTOM_FLAG_ACTIVE\");\n    #[cfg(not(custom_flag))]\n    println!(\"CUSTOM_FLAG_MISSING\");\n}\n",
    )
    .unwrap();

    let out = Command::new(vargo_bin())
        .args(["build", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .expect("vargo build with .cargo/config.toml");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("preserving project rustflags"),
        "expected preservation notice: {stderr}"
    );

    let run = Command::new(ws.join("target/debug/cfgdemo"))
        .output()
        .expect("run cfgdemo");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "CUSTOM_FLAG_ACTIVE"
    );
}

#[test]
fn h2_e2e_test_changed_inserts_pkg_before_double_dash() {
    let tmp = EphemeralDir::new("h2_changed");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    create_sample_workspace(&ws);

    // Initialize git repo and commit baseline, then modify `crates/util/src/lib.rs`.
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.email", "test@example.com"],
        vec!["config", "user.name", "Test"],
        vec!["add", "."],
        vec!["commit", "-q", "-m", "init"],
    ] {
        let st = Command::new("git")
            .args(args)
            .current_dir(&ws)
            .status()
            .expect("git init");
        assert!(st.success());
    }

    fs::write(
        ws.join("crates/util/src/lib.rs"),
        "pub fn greet(who: &str) -> String {\n    format!(\"hi {who}\")\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn it_greets() {\n        assert_eq!(greet(\"vargo\"), \"hi vargo\");\n    }\n}\n",
    )
    .unwrap();

    let out = Command::new(vargo_bin())
        .args([
            "test",
            "--cas",
            cas.to_str().unwrap(),
            "--changed",
            "--",
            "--nocapture",
        ])
        .current_dir(&ws)
        .output()
        .expect("vargo test --changed -- --nocapture");
    assert!(
        out.status.success(),
        "vargo test --changed -- --nocapture failed!\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn h3_e2e_build_rs_rustc_env_change_invalidates_cache() {
    let tmp = EphemeralDir::new("h3_envdep");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(ws.join("src")).unwrap();

    fs::write(
        ws.join("Cargo.toml"),
        "[package]\nname = \"stampdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(ws.join("stamp.txt"), "STAMP_ALPHA").unwrap();
    fs::write(
        ws.join("build.rs"),
        "fn main() {\n    println!(\"cargo:rerun-if-changed=stamp.txt\");\n    let s = std::fs::read_to_string(\"stamp.txt\").unwrap();\n    println!(\"cargo:rustc-env=VARGO_TEST_STAMP={}\", s.trim());\n}\n",
    )
    .unwrap();
    fs::write(
        ws.join("src/main.rs"),
        "fn main() {\n    println!(\"{}\", env!(\"VARGO_TEST_STAMP\"));\n}\n",
    )
    .unwrap();

    // First build caches STAMP_ALPHA.
    let b1 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build 1");
    assert!(
        b1.status.success(),
        "b1 stderr={}",
        String::from_utf8_lossy(&b1.stderr)
    );
    let r1 = Command::new(ws.join("target/debug/stampdemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r1.stdout).trim(), "STAMP_ALPHA");

    // Verify SEC-004: raw env value MUST NOT appear in any manifest file.
    for entry in fs::read_dir(cas.join("entries")).unwrap().flatten() {
        let raw = fs::read(entry.path()).unwrap();
        assert!(
            !raw.windows(b"STAMP_ALPHA".len())
                .any(|w| w == b"STAMP_ALPHA"),
            "raw rustc-env value must not be persisted in manifest"
        );
    }

    // Change stamp.txt and clean target/: must MISS and compile STAMP_BETA.
    fs::write(ws.join("stamp.txt"), "STAMP_BETA").unwrap();
    fs::remove_dir_all(ws.join("target")).unwrap();

    let b2 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build 2");
    assert!(
        b2.status.success(),
        "b2 stderr={}",
        String::from_utf8_lossy(&b2.stderr)
    );
    let err2 = String::from_utf8_lossy(&b2.stderr);
    assert!(
        err2.contains("hits=0 misses=1"),
        "changing cargo:rustc-env MUST miss cache: {err2}"
    );
    let r2 = Command::new(ws.join("target/debug/stampdemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r2.stdout).trim(), "STAMP_BETA");
}

#[cfg(unix)]
#[test]
fn m2_oversized_stderr_is_not_stored_in_cas() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = EphemeralDir::new("m2_trunc");
    let cas = tmp.path().join("cas");
    let out_dir = tmp.path().join("out");
    let src_dir = tmp.path().join("src");
    fs::create_dir_all(&out_dir).unwrap();
    fs::create_dir_all(&src_dir).unwrap();
    let lib_rs = src_dir.join("lib.rs");
    fs::write(&lib_rs, "pub fn x() {}\n").unwrap();

    // Fake rustc that emits > 4 MiB on stderr and creates a dummy rlib artifact.
    let fake_rustc = tmp.path().join("fake_rustc");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"-vV\" ]; then echo 'rustc 1.85.0 (fake)'; exit 0; fi\npython3 -c 'import sys; sys.stderr.write(\"W\" * (4 * 1024 * 1024 + 4096))'\ntouch '{}/libtrunc.rlib'\nexit 0\n",
        out_dir.display()
    );
    fs::write(&fake_rustc, script.as_bytes()).unwrap();
    fs::set_permissions(&fake_rustc, fs::Permissions::from_mode(0o755)).unwrap();

    let out = Command::new(vargo_bin())
        .args([
            fake_rustc.to_str().unwrap(),
            "--crate-name",
            "trunc",
            "--crate-type",
            "rlib",
            "--out-dir",
            out_dir.to_str().unwrap(),
            lib_rs.to_str().unwrap(),
        ])
        .env("VARGO_WRAPPER_MODE", "1")
        .env("VARGO_CAS_DIR", &cas)
        .env("VARGO_VERBOSE", "1")
        .output()
        .expect("run wrapper with oversized stderr");
    assert!(out.status.success());

    let entries_count = fs::read_dir(cas.join("entries"))
        .map(|rd| rd.count())
        .unwrap_or(0);
    assert_eq!(
        entries_count, 0,
        "truncated diagnostics MUST NOT be stored in CAS (M2)"
    );
}

#[cfg(unix)]
#[test]
fn m6_readonly_cas_falls_back_cleanly_to_vanilla_cargo() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = EphemeralDir::new("m6_ro");
    let ws = tmp.path().join("ws");
    let ro_parent = tmp.path().join("ro_parent");
    let cas = ro_parent.join("cas");
    create_sample_workspace(&ws);
    fs::create_dir_all(&ro_parent).unwrap();
    fs::set_permissions(&ro_parent, fs::Permissions::from_mode(0o500)).unwrap();

    let out = Command::new(vargo_bin())
        .args(["build", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build with read-only CAS parent");

    // Restore permissions so EphemeralDir cleanup succeeds.
    let _ = fs::set_permissions(&ro_parent, fs::Permissions::from_mode(0o700));

    assert!(
        out.status.success(),
        "read-only CAS MUST fall back cleanly to vanilla cargo: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("falling back to vanilla cargo"),
        "expected fallback warning: {stderr}"
    );
    assert!(ws.join("target/debug/app").is_file());
}

#[test]
fn concurrent_vargo_builds_sharing_one_cas_succeed_without_corruption() {
    let tmp = EphemeralDir::new("concurrent");
    let ws1 = tmp.path().join("ws1");
    let ws2 = tmp.path().join("ws2");
    let cas = tmp.path().join("cas");
    create_sample_workspace(&ws1);
    create_sample_workspace(&ws2);

    let c1 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws1)
        .output();
    let ws2_clone = ws2.clone();
    let cas_clone = cas.clone();
    let t2 = std::thread::spawn(move || {
        Command::new(vargo_bin())
            .args(["build", "--fast-dev", "--cas", cas_clone.to_str().unwrap()])
            .current_dir(&ws2_clone)
            .output()
            .expect("parallel build 2")
    });
    // Also spawn two truly simultaneous clean builds after seeding or directly from scratch:
    let out1 = c1.expect("build 1");
    let out2 = t2.join().expect("join 2");
    assert!(
        out1.status.success(),
        "b1={}",
        String::from_utf8_lossy(&out1.stderr)
    );
    assert!(
        out2.status.success(),
        "b2={}",
        String::from_utf8_lossy(&out2.stderr)
    );

    // Now clean both target/ dirs and run two simultaneous builds racing on the same CAS!
    fs::remove_dir_all(ws1.join("target")).unwrap();
    fs::remove_dir_all(ws2.join("target")).unwrap();

    let w1 = ws1.clone();
    let c_a = cas.clone();
    let h1 = std::thread::spawn(move || {
        Command::new(vargo_bin())
            .args(["build", "--fast-dev", "--cas", c_a.to_str().unwrap()])
            .current_dir(&w1)
            .output()
            .expect("race build 1")
    });
    let w2 = ws2.clone();
    let c_b = cas.clone();
    let h2 = std::thread::spawn(move || {
        Command::new(vargo_bin())
            .args(["build", "--fast-dev", "--cas", c_b.to_str().unwrap()])
            .current_dir(&w2)
            .output()
            .expect("race build 2")
    });

    let r1 = h1.join().expect("join race 1");
    let r2 = h2.join().expect("join race 2");
    assert!(
        r1.status.success(),
        "r1={}",
        String::from_utf8_lossy(&r1.stderr)
    );
    assert!(
        r2.status.success(),
        "r2={}",
        String::from_utf8_lossy(&r2.stderr)
    );

    for ws in [&ws1, &ws2] {
        let run = Command::new(ws.join("target/debug/app"))
            .output()
            .expect("run concurrent binary");
        assert!(run.status.success());
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "hello world");
    }
}
