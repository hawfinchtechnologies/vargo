//! End-to-end Cargo integration tests: cold/warm CAS hits, shared hardlink inodes,
//! `TEST-SEC-001` E2E recovery, `TEST-SEC-008` (`include_bytes!` `.d` invalidation),
//! `vargo test`, `vargo bench`, `vargo stats`, `vargo init`, and `VARGO_DISABLE=1`.

mod common;

use common::{create_sample_workspace, vargo_bin, EphemeralDir};
use std::fs;
use std::process::Command;

#[test]
fn e2e_cold_warm_hardlink_cas_and_cli_commands() {
    let tmp = EphemeralDir::new("e2e_main");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    create_sample_workspace(&ws);

    // 1. Cold build populates CAS (--fast-dev caches 100% of crates including primary).
    let cold = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("cold build");
    assert!(
        cold.status.success(),
        "cold stderr={}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cold_err = String::from_utf8_lossy(&cold.stderr);
    assert!(
        cold_err.contains("misses=2") && cold_err.contains("inc=off"),
        "expected 2 misses and inc=off: {cold_err}"
    );

    // Verify compiled binary runs.
    let app_bin = ws.join("target/debug/app");
    let run1 = Command::new(&app_bin).output().expect("run app");
    assert_eq!(String::from_utf8_lossy(&run1.stdout).trim(), "hello world");

    // 2. Clean target/ and run warm rebuild -> 100% CAS hits.
    fs::remove_dir_all(ws.join("target")).unwrap();
    let warm = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("warm build");
    assert!(
        warm.status.success(),
        "warm stderr={}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let warm_err = String::from_utf8_lossy(&warm.stderr);
    assert!(
        warm_err.contains("hits=2 misses=0"),
        "expected 100% warm hits: {warm_err}"
    );

    // 3. Verify hardlink inode sharing between target/ and CAS blobs on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let blob_inodes: std::collections::HashSet<(u64, u64)> = fs::read_dir(cas.join("blobs"))
            .unwrap()
            .flatten()
            .filter_map(|e| fs::symlink_metadata(e.path()).ok())
            .map(|m| (m.dev(), m.ino()))
            .collect();
        let shared_found = has_shared_inode(&ws.join("target/debug"), &blob_inodes);
        assert!(
            shared_found,
            "expected shared hardlink inodes with CAS blobs"
        );
    }

    // 4. Verify `vargo stats`, `vargo test`, `vargo bench --no-run`, `vargo init`.
    let stats = Command::new(vargo_bin())
        .args([
            "stats",
            cas.to_str().unwrap(),
            ws.join("target").to_str().unwrap(),
        ])
        .output()
        .expect("vargo stats");
    assert!(stats.status.success());
    let stats_out = String::from_utf8_lossy(&stats.stdout);
    assert!(stats_out.contains("saved_pct="), "stats={stats_out}");

    let test_run = Command::new(vargo_bin())
        .args(["test", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("vargo test");
    assert!(
        test_run.status.success(),
        "test stderr={}",
        String::from_utf8_lossy(&test_run.stderr)
    );

    let bench_run = Command::new(vargo_bin())
        .args(["bench", "--cas", cas.to_str().unwrap(), "--no-run"])
        .current_dir(&ws)
        .output()
        .expect("vargo bench --no-run");
    assert!(
        bench_run.status.success(),
        "bench stderr={}",
        String::from_utf8_lossy(&bench_run.stderr)
    );

    let init = Command::new(vargo_bin())
        .arg("init")
        .output()
        .expect("vargo init");
    assert!(init.status.success());
    assert!(String::from_utf8_lossy(&init.stdout).contains("rustc-wrapper"));

    // 5. Verify `VARGO_DISABLE=1` kill switch bypasses vargo cleanly.
    let disabled = Command::new(vargo_bin())
        .args(["check", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .env("VARGO_DISABLE", "1")
        .output()
        .expect("VARGO_DISABLE=1");
    assert!(disabled.status.success());
    assert!(
        !String::from_utf8_lossy(&disabled.stderr).contains("[vargo]"),
        "VARGO_DISABLE=1 must bypass vargo driver"
    );
}

#[test]
fn test_sec_001_e2e_corrupted_blob_auto_recovers_via_fresh_compile() {
    let tmp = EphemeralDir::new("e2e_sec001");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    create_sample_workspace(&ws);

    let cold = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("cold build");
    assert!(cold.status.success());

    // Corrupt every blob in CAS (make writable first since M3 stores blobs read-only).
    for entry in fs::read_dir(cas.join("blobs")).unwrap().flatten() {
        let p = entry.path();
        if p.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::symlink_metadata(&p).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode & 0o222, 0, "stored CAS blob must be read-only (M3)");
                fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
            }
            let mut data = fs::read(&p).unwrap();
            if let Some(first) = data.first_mut() {
                *first ^= 0xAA;
            }
            fs::write(&p, &data).unwrap();
        }
    }

    fs::remove_dir_all(ws.join("target")).unwrap();
    let recover = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("recovery build");
    assert!(
        recover.status.success(),
        "recovery stderr={}",
        String::from_utf8_lossy(&recover.stderr)
    );
    let err = String::from_utf8_lossy(&recover.stderr);
    assert!(
        err.contains("hits=0"),
        "corrupted blobs must not hit: {err}"
    );

    let run = Command::new(ws.join("target/debug/app"))
        .output()
        .expect("run recovered binary");
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "hello world");
}

#[test]
fn test_sec_008_include_bytes_depfile_invalidation() {
    let tmp = EphemeralDir::new("e2e_sec008");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(ws.join("src")).unwrap();

    fs::write(
        ws.join("Cargo.toml"),
        "[package]\nname = \"incdemo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(ws.join("data.txt"), b"version-one").unwrap();
    fs::write(
        ws.join("src/main.rs"),
        "fn main() {\n    let s = include_str!(\"../data.txt\");\n    println!(\"{s}\");\n}\n",
    )
    .unwrap();

    // First build caches version-one.
    let b1 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build 1");
    assert!(b1.status.success());
    let r1 = Command::new(ws.join("target/debug/incdemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r1.stdout).trim(), "version-one");

    // Mutate external `data.txt` (outside src/) and clean target.
    fs::write(ws.join("data.txt"), b"version-two").unwrap();
    fs::remove_dir_all(ws.join("target")).unwrap();

    // Must be a cache MISS and produce version-two!
    let b2 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("build 2");
    assert!(b2.status.success());
    let err2 = String::from_utf8_lossy(&b2.stderr);
    assert!(
        err2.contains("hits=0 misses=1"),
        "include_str! edit MUST invalidate cache: {err2}"
    );

    let r2 = Command::new(ws.join("target/debug/incdemo"))
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r2.stdout).trim(), "version-two");
}

#[test]
fn e2e_default_mode_caches_deps_and_preserves_primary_incremental() {
    let tmp = EphemeralDir::new("e2e_inc_primary");
    let dep = tmp.path().join("dep_lib");
    let app = tmp.path().join("app");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(dep.join("src")).unwrap();
    fs::create_dir_all(app.join("src")).unwrap();

    fs::write(
        dep.join("Cargo.toml"),
        "[package]\nname = \"dep_lib\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(dep.join("src/lib.rs"), "pub fn val() -> u32 { 7 }\n").unwrap();
    fs::write(
        app.join("Cargo.toml"),
        format!(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ndep_lib = {{ path = \"{}\" }}\n",
            dep.to_string_lossy().replace('\\', "/")
        ),
    )
    .unwrap();
    fs::write(
        app.join("src/main.rs"),
        "fn main() { println!(\"{}\", dep_lib::val()); }\n",
    )
    .unwrap();

    let cold = Command::new(vargo_bin())
        .args(["build", "--cas", cas.to_str().unwrap()])
        .current_dir(&app)
        .env_remove("CI")
        .env("CARGO_INCREMENTAL", "1")
        .output()
        .expect("default cold");
    assert!(
        cold.status.success(),
        "{}",
        String::from_utf8_lossy(&cold.stderr)
    );
    let cold_err = String::from_utf8_lossy(&cold.stderr);
    assert!(
        cold_err.contains("mode=default")
            && cold_err.contains("inc=primary")
            && cold_err.contains("misses=1"),
        "expected default inc=primary with 1 dep miss: {cold_err}"
    );
    let inc_dir = app.join("target/debug/incremental");
    assert!(
        inc_dir.is_dir() && fs::read_dir(&inc_dir).unwrap().next().is_some(),
        "primary crate must retain incremental dir in default mode"
    );

    fs::remove_dir_all(app.join("target")).unwrap();
    let warm = Command::new(vargo_bin())
        .args(["build", "--cas", cas.to_str().unwrap()])
        .current_dir(&app)
        .env_remove("CI")
        .env("CARGO_INCREMENTAL", "1")
        .output()
        .expect("default warm");
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let warm_err = String::from_utf8_lossy(&warm.stderr);
    assert!(
        warm_err.contains("hits=1 misses=0") && warm_err.contains("inc=primary"),
        "dep_lib must hit CAS on default clean rebuild: {warm_err}"
    );
    let run = Command::new(app.join("target/debug/app")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "7");
}

#[cfg(unix)]
fn has_shared_inode(
    dir: &std::path::Path,
    blob_inodes: &std::collections::HashSet<(u64, u64)>,
) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if has_shared_inode(&p, blob_inodes) {
                return true;
            }
        } else if let Ok(m) = fs::symlink_metadata(&p) {
            if blob_inodes.contains(&(m.dev(), m.ino())) {
                return true;
            }
        }
    }
    false
}
