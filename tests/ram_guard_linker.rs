//! RAM Guard (`TEST-SEC-007`), linker detection, cold-build tuning, and `--changed` tests.

mod common;

use common::EphemeralDir;
use std::fs;
use std::path::PathBuf;
use vargo::cargo_driver::build_tuning_plan;
use vargo::changed::{compute_affected_packages, parse_cargo_metadata_packages, WorkspacePackage};
use vargo::cli::CargoOpts;
use vargo::linker::detect_fast_linker_in_dirs;
use vargo::ram_guard::lock::try_lock_slot;
use vargo::ram_guard::mem_probe::{parse_proc_meminfo, MemInfo};
use vargo::ram_guard::{acquire_slot_with_probe, allowed_slots_for, RamConfig};

#[test]
fn proc_meminfo_and_slot_calculation() {
    let sample =
        "MemTotal:       16777216 kB\nMemFree:         2097152 kB\nMemAvailable:    8388608 kB\n";
    let info = parse_proc_meminfo(sample);
    assert_eq!(info.total_mb, 16384);
    assert_eq!(info.avail_mb, 8192);

    let cfg = RamConfig {
        reserve_mb: 2048,
        per_job_mb: 1024,
        max_jobs: 16,
    };
    assert_eq!(allowed_slots_for(8192, cfg), 6);
    // 0 MB free RAM MUST still permit slot 0 (no deadlock).
    assert_eq!(allowed_slots_for(0, cfg), 1);
    assert_eq!(allowed_slots_for(1024, cfg), 1);
}

#[test]
fn test_sec_007_slot_zero_no_deadlock_and_lock_recovery() {
    let tmp = EphemeralDir::new("sec_007");
    let cas = tmp.path().join("cas");
    vargo::cas::link::ensure_cas_layout(&cas).unwrap();
    let locks = cas.join("locks");

    // 1. Simulate 0 MB free RAM: slot 0 must still be acquired immediately without deadlock.
    let cfg = RamConfig {
        reserve_mb: 4096,
        per_job_mb: 1024,
        max_jobs: 8,
    };
    let guard = acquire_slot_with_probe(&cas, cfg, || MemInfo {
        total_mb: 8192,
        avail_mb: 0,
    });
    assert_eq!(guard.slot(), 0);
    // While held, another non-blocking try_lock on slot 0 must report busy (`None`).
    assert!(try_lock_slot(&locks, 0).unwrap().is_none());
    drop(guard);

    // 2. Once dropped (or process killed with SIGKILL), slot 0 is immediately re-acquirable.
    #[cfg(unix)]
    {
        use std::process::Command;
        let lock_file = locks.join("slot_0.lock");
        // Spawn a child holding flock via python3, SIGKILL it, verify immediate kernel release.
        if let Ok(mut child) = Command::new("python3")
            .args([
                "-c",
                "import fcntl, sys, time; f=open(sys.argv[1],'w'); fcntl.flock(f, fcntl.LOCK_EX); print('locked', flush=True); time.sleep(30)",
                lock_file.to_str().unwrap(),
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
        {
            use std::io::Read;
            let mut buf = [0u8; 6];
            if let Some(mut out) = child.stdout.take() {
                let _ = out.read_exact(&mut buf);
            }
            assert!(try_lock_slot(&locks, 0).unwrap().is_none());
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    let recovered = try_lock_slot(&locks, 0).unwrap();
    assert!(recovered.is_some(), "slot 0 must recover after SIGKILL");
}

#[test]
fn linker_priority_detection() {
    let tmp = EphemeralDir::new("linker_det");
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();

    // Empty dir -> default-ld.
    let c0 = detect_fast_linker_in_dirs(std::slice::from_ref(&bin));
    assert_eq!(c0.name, "default-ld");
    assert!(c0.rustflags.is_empty());

    make_exec(&bin.join("ld.gold"));
    assert_eq!(
        detect_fast_linker_in_dirs(std::slice::from_ref(&bin)).name,
        "gold"
    );

    make_exec(&bin.join("mold"));
    assert_eq!(
        detect_fast_linker_in_dirs(std::slice::from_ref(&bin)).name,
        "mold"
    );

    #[cfg(unix)]
    {
        make_exec(&bin.join("wild"));
        // Old clang (< 12) does not support `--ld-path=`: must fall back to mold.
        make_exec_script(
            &bin.join("clang"),
            "#!/bin/sh\necho 'clang version 10.0.1'\n",
        );
        assert_eq!(
            detect_fast_linker_in_dirs(std::slice::from_ref(&bin)).name,
            "mold"
        );

        // Modern clang (>= 12) supports `--ld-path=`: selects wild.
        make_exec_script(
            &bin.join("clang"),
            "#!/bin/sh\necho 'clang version 18.1.3'\n",
        );
        let c_wild = detect_fast_linker_in_dirs(std::slice::from_ref(&bin));
        assert_eq!(c_wild.name, "wild");
        assert!(c_wild.rustflags.iter().any(|f| f.contains("--ld-path=")));
    }
}

#[test]
fn cold_build_tuning_modes() {
    let default_opts = CargoOpts::default();
    let p_def = build_tuning_plan(
        "build",
        &default_opts,
        12,
        "wild".into(),
        vec!["-C".into(), "linker=clang".into()],
    );
    assert_eq!(p_def.build_jobs, Some(6));
    assert!(p_def
        .rustflags
        .contains(&"debuginfo=line-tables-only".to_string()));
    assert!(!p_def.incremental_off);
    assert_eq!(p_def.inc_label, "primary");

    let fast_opts = CargoOpts {
        fast_dev: true,
        ..CargoOpts::default()
    };
    let p_fast = build_tuning_plan("build", &fast_opts, 12, "wild".into(), vec![]);
    assert_eq!(p_fast.build_jobs, Some(4));
    assert!(p_fast.rustflags.contains(&"debuginfo=0".to_string()));
    assert!(p_fast.incremental_off);
    assert_eq!(p_fast.inc_label, "off");

    let strict_opts = CargoOpts {
        strict: true,
        ..CargoOpts::default()
    };
    let p_strict = build_tuning_plan("build", &strict_opts, 12, "wild".into(), vec![]);
    assert_eq!(p_strict.build_jobs, None);
    assert!(!p_strict.incremental_off);
    assert_eq!(p_strict.inc_label, "on");

    let rel_opts = CargoOpts {
        cargo_args: vec!["--release".to_string()],
        ..CargoOpts::default()
    };
    let p_rel = build_tuning_plan("build", &rel_opts, 12, "wild".into(), vec![]);
    assert_eq!(p_rel.build_jobs, None);
    assert!(p_rel.incremental_off);
    assert_eq!(p_rel.inc_label, "off");
    assert!(!p_rel.rustflags.iter().any(|f| f.contains("debuginfo=")));

    let rel_strict_opts = CargoOpts {
        strict: true,
        cargo_args: vec!["--release".to_string()],
        ..CargoOpts::default()
    };
    let p_rel_strict = build_tuning_plan("build", &rel_strict_opts, 12, "wild".into(), vec![]);
    assert!(!p_rel_strict.incremental_off);
    assert_eq!(p_rel_strict.inc_label, "on");

    // Verify incremental arg helpers used by primary-crate preservation.
    let inc_args = vec![
        "--crate-name".into(),
        "dep".into(),
        "-C".into(),
        "incremental=/tmp/inc".into(),
        "-Cincremental=/tmp/inc2".into(),
        "src/lib.rs".into(),
    ];
    assert!(vargo::cas::key::has_incremental_arg(&inc_args));
    let stripped = vargo::cas::key::strip_incremental_args(&inc_args);
    assert!(!vargo::cas::key::has_incremental_arg(&stripped));
    assert_eq!(stripped, vec!["--crate-name", "dep", "src/lib.rs"]);
}

#[test]
fn changed_reverse_dependency_closure_and_metadata_parser() {
    let sample_json = r#"{"packages":[
        {"name":"core","manifest_path":"/ws/core/Cargo.toml","dependencies":[]},
        {"name":"mid","manifest_path":"/ws/mid/Cargo.toml","dependencies":[{"name":"core"}]},
        {"name":"app","manifest_path":"/ws/app/Cargo.toml","dependencies":[{"name":"mid"}]},
        {"name":"unrelated","manifest_path":"/ws/unrelated/Cargo.toml","dependencies":[]}
    ]}"#;
    let pkgs = parse_cargo_metadata_packages(sample_json);
    assert_eq!(pkgs.len(), 4);

    let affected = compute_affected_packages(&pkgs, &[PathBuf::from("/ws/core/src/lib.rs")]);
    assert_eq!(affected, vec!["app", "core", "mid"]);

    let leaf_only = compute_affected_packages(
        &[WorkspacePackage {
            name: "unrelated".into(),
            manifest_dir: PathBuf::from("/ws/unrelated"),
            dep_names: vec![],
        }],
        &[PathBuf::from("/ws/unrelated/src/lib.rs")],
    );
    assert_eq!(leaf_only, vec!["unrelated"]);
}

fn make_exec(path: &std::path::Path) {
    make_exec_script(path, "#!/bin/sh\n");
}

fn make_exec_script(path: &std::path::Path, body: &str) {
    fs::write(path, body.as_bytes()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}
