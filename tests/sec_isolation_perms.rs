//! Security tests: `TEST-SEC-003` (0700/0600 perms + 0777 refusal), `TEST-SEC-004` (secret env
//! isolation), `TEST-SEC-005` (argv shell metacharacter safety), `TEST-SEC-010` (`gc --all`).

mod common;

use common::{create_sample_workspace, vargo_bin, EphemeralDir};
use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(unix)]
#[test]
fn test_sec_003_private_permissions_and_world_writable_refusal() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = EphemeralDir::new("sec_003");
    let cas = tmp.path().join("cas");

    // Doctor initializes CAS with 0700 dirs.
    let out = Command::new(vargo_bin())
        .args(["doctor", "--cas", cas.to_str().unwrap()])
        .output()
        .expect("run vargo doctor");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );

    let cas_mode = fs::symlink_metadata(&cas).unwrap().permissions().mode() & 0o777;
    assert_eq!(cas_mode, 0o700, "CAS root must be 0700");

    for sub in ["blobs", "entries", "locks", "tmp"] {
        let m = fs::symlink_metadata(cas.join(sub))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(m, 0o700, "subdir {sub} must be 0700");
    }

    // Open DB via gc --max-gb 10 and verify index.db is 0600.
    let gc_out = Command::new(vargo_bin())
        .args(["gc", "--cas", cas.to_str().unwrap(), "--max-gb", "10"])
        .output()
        .expect("run vargo gc");
    assert!(gc_out.status.success());
    let db_mode = fs::symlink_metadata(cas.join("index.db"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(db_mode, 0o600, "index.db must be 0600");

    // Weaken CAS dir to 0755 (group/world readable): vargo doctor MUST refuse with E5001.
    fs::set_permissions(&cas, fs::Permissions::from_mode(0o755)).unwrap();
    let bad_755 = Command::new(vargo_bin())
        .args(["doctor", "--cas", cas.to_str().unwrap()])
        .output()
        .expect("run vargo doctor on 0755 dir");
    assert!(!bad_755.status.success(), "0755 CAS dir must be refused");
    let stderr_755 = String::from_utf8_lossy(&bad_755.stderr);
    assert!(
        stderr_755.contains("E5001"),
        "expected E5001 for 0755, got: {stderr_755}"
    );

    // Weaken CAS dir to 0777: vargo doctor MUST refuse with E5001.
    fs::set_permissions(&cas, fs::Permissions::from_mode(0o777)).unwrap();
    let bad = Command::new(vargo_bin())
        .args(["doctor", "--cas", cas.to_str().unwrap()])
        .output()
        .expect("run vargo doctor on 0777 dir");
    assert!(!bad.status.success(), "0777 CAS dir must be refused");
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("E5001"), "expected E5001, got: {stderr}");

    // Restore 0700 perms and confirm vargo doctor succeeds again.
    fs::set_permissions(&cas, fs::Permissions::from_mode(0o700)).unwrap();
    let ok_again = Command::new(vargo_bin())
        .args(["doctor", "--cas", cas.to_str().unwrap()])
        .output()
        .expect("run vargo doctor after restoring 0700");
    assert!(
        ok_again.status.success(),
        "0700 CAS dir must succeed, stderr={}",
        String::from_utf8_lossy(&ok_again.stderr)
    );
}

#[test]
fn test_sec_004_canary_secrets_never_leak_to_cas_db_or_logs() {
    let tmp = EphemeralDir::new("sec_004");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    create_sample_workspace(&ws);

    let canary_aws = "CANARY_AWS_SECRET_99118822";
    let canary_gh = "CANARY_GH_TOKEN_77665544";
    let canary_npm = "CANARY_NPM_TOKEN_33221100";

    let doc = Command::new(vargo_bin())
        .args(["doctor", "--cas", cas.to_str().unwrap()])
        .env("AWS_SECRET_ACCESS_KEY", canary_aws)
        .env("GITHUB_TOKEN", canary_gh)
        .env("NPM_TOKEN", canary_npm)
        .output()
        .expect("run doctor");
    assert!(doc.status.success());

    let build = Command::new(vargo_bin())
        .args(["build", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .env("AWS_SECRET_ACCESS_KEY", canary_aws)
        .env("GITHUB_TOKEN", canary_gh)
        .env("NPM_TOKEN", canary_npm)
        .output()
        .expect("run build");
    assert!(
        build.status.success(),
        "build stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    // Check stdout/stderr of both commands.
    for stream in [&doc.stdout, &doc.stderr, &build.stdout, &build.stderr] {
        let text = String::from_utf8_lossy(stream);
        for canary in [canary_aws, canary_gh, canary_npm] {
            assert!(!text.contains(canary), "canary leaked in output!");
        }
    }

    // Recursively scan every file in CAS (including manifests and index.db).
    assert_no_canary_in_tree(&cas, &[canary_aws, canary_gh, canary_npm]);
}

#[test]
fn test_sec_005_shell_metacharacters_not_executed() {
    let tmp = EphemeralDir::new("sec_005");
    let marker = tmp.path().join("pwned_marker");
    #[cfg(unix)]
    let evil_dir = tmp.path().join(format!("ws_$(touch {})", marker.display()));
    #[cfg(windows)]
    let evil_dir = tmp.path().join("ws_&mkdir pwned_marker&$(id)");
    let cas = tmp.path().join("cas");
    create_sample_workspace(&evil_dir);

    let out = Command::new(vargo_bin())
        .args(["check", "--cas", cas.to_str().unwrap(), "--no-fast-linker"])
        .current_dir(&evil_dir)
        .output()
        .expect("run vargo check in metacharacter path");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !marker.exists() && !evil_dir.join("pwned_marker").exists(),
        "shell metacharacter in path MUST NEVER be executed"
    );
}

#[test]
fn test_sec_010_gc_all_wipes_all_traces() {
    let tmp = EphemeralDir::new("sec_010");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    create_sample_workspace(&ws);

    let build = Command::new(vargo_bin())
        .args(["build", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("run build");
    assert!(build.status.success());
    assert!(cas.join("index.db").exists());

    let gc = Command::new(vargo_bin())
        .args(["gc", "--cas", cas.to_str().unwrap(), "--all"])
        .output()
        .expect("run gc --all");
    assert!(gc.status.success());

    for sub in ["blobs", "entries", "locks", "tmp", "index.db"] {
        assert!(!cas.join(sub).exists(), "{sub} must be removed by gc --all");
    }
}

fn assert_no_canary_in_tree(dir: &Path, canaries: &[&str]) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            assert_no_canary_in_tree(&p, canaries);
        } else if p.is_file() {
            let bytes = fs::read(&p).unwrap_or_default();
            for canary in canaries {
                let needle = canary.as_bytes();
                assert!(
                    !bytes.windows(needle.len()).any(|w| w == needle),
                    "canary {canary} found in {}",
                    p.display()
                );
            }
        }
    }
}
