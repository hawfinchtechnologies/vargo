//! Unit regression tests for CODE_REVIEW.md findings: H2, H3, H4, M1, M5, M9, M10, L4.

mod common;

use common::{vargo_bin, EphemeralDir};
use std::fs;
use std::process::Command;
use vargo::cargo_config::{
    detect_cli_config_overrides, detect_env_config_rustflags_in, inspect_config_text,
    is_non_dev_profile, resolve_project_dir, splice_changed_packages,
};
use vargo::cargo_driver::build_tuning_plan;
use vargo::cas::depfile::parse_depfile_full;
use vargo::cas::key::{compute_cache_key, has_native_link_inputs, rustc_version_id};
use vargo::cli::{parse_args, CargoOpts, CommandAction};

#[test]
fn h2_splice_changed_packages_inserts_before_double_dash() {
    let mut args = vec!["--".to_string(), "--nocapture".to_string()];
    splice_changed_packages(&mut args, &["app".to_string(), "util".to_string()]);
    assert_eq!(args, vec!["-p", "app", "-p", "util", "--", "--nocapture"]);

    let mut no_sep = vec!["--lib".to_string()];
    splice_changed_packages(&mut no_sep, &["util".to_string()]);
    assert_eq!(no_sep, vec!["--lib", "-p", "util"]);
}

#[test]
fn h3_depfile_parser_extracts_env_deps_without_values() {
    let sample = b"target/debug/app: src/main.rs\n# env-dep:VARGO_TEST_STAMP=secret_val_123\n# env-dep:OPTIONAL_VAR\n";
    let parsed = parse_depfile_full(sample).expect("parse depfile with env-dep");
    assert_eq!(parsed.files, vec!["src/main.rs".to_string()]);
    assert_eq!(
        parsed.env_deps,
        vec!["OPTIONAL_VAR".to_string(), "VARGO_TEST_STAMP".to_string()]
    );
}

#[test]
fn h4_native_link_inputs_bypass_cas_for_bins_but_not_pure_libs() {
    let tmp = EphemeralDir::new("h4_native");
    let cas = tmp.path().join("cas");
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    let main_rs = src.join("main.rs");
    fs::write(&main_rs, "fn main() {}\n").unwrap();

    // bin with -l ssl -> must bypass CAS.
    let bin_native = vec![
        "--crate-name".into(),
        "app".into(),
        "--crate-type".into(),
        "bin".into(),
        "--out-dir".into(),
        tmp.path().join("out").to_string_lossy().into_owned(),
        "-l".into(),
        "ssl".into(),
        main_rs.to_string_lossy().into_owned(),
    ];
    assert!(has_native_link_inputs(&bin_native));
    assert!(compute_cache_key(&cas, "rustc", &bin_native).is_none());

    // pure-Rust bin without -l -> still cached.
    let bin_pure = vec![
        "--crate-name".into(),
        "app".into(),
        "--crate-type".into(),
        "bin".into(),
        "--out-dir".into(),
        tmp.path().join("out").to_string_lossy().into_owned(),
        main_rs.to_string_lossy().into_owned(),
    ];
    assert!(!has_native_link_inputs(&bin_pure));
    assert!(compute_cache_key(&cas, "rustc", &bin_pure).is_some());

    // rlib crate even with -l metadata -> still cached.
    let rlib_args = vec![
        "--crate-name".into(),
        "mylib".into(),
        "--crate-type".into(),
        "rlib".into(),
        "--out-dir".into(),
        tmp.path().join("out").to_string_lossy().into_owned(),
        "-l".into(),
        "z".into(),
        main_rs.to_string_lossy().into_owned(),
    ];
    assert!(!has_native_link_inputs(&rlib_args));
    assert!(compute_cache_key(&cas, "rustc", &rlib_args).is_some());
}

#[test]
fn m1_rustc_version_id_queries_live_compiler_without_stale_cache() {
    let tmp = EphemeralDir::new("m1_ver");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(cas.join("tmp")).unwrap();

    // Direct query of real rustc returns actual `rustc` version string (never empty).
    let ver = rustc_version_id(&cas, "rustc");
    assert!(ver.contains("rustc "), "unexpected rustc -vV output: {ver}");

    // Using a changing fake rustc script at the same path (simulating rustup proxy switch)
    // must reflect the new output immediately instead of returning a stale cached file.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let fake = tmp.path().join("fake_rustc");
        fs::write(&fake, b"#!/bin/sh\necho 'rustc 1.80.0 (aaaa)'\n").unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let v1 = rustc_version_id(&cas, fake.to_str().unwrap());
        assert!(v1.contains("1.80.0"));

        // Overwrite with identical length so size is unchanged (proxy behavior).
        fs::write(&fake, b"#!/bin/sh\necho 'rustc 1.81.0 (bbbb)'\n").unwrap();
        let v2 = rustc_version_id(&cas, fake.to_str().unwrap());
        assert!(v2.contains("1.81.0"), "expected fresh version, got: {v2}");
        assert_ne!(v1, v2);
    }
}

#[test]
fn m5_root_lib_skips_target_dir_during_source_hashing() {
    let tmp = EphemeralDir::new("m5_skip_target");
    let cas = tmp.path().join("cas");
    let pkg = tmp.path().join("pkg");
    let out = tmp.path().join("out");
    fs::create_dir_all(pkg.join("target/debug")).unwrap();
    let lib_rs = pkg.join("lib.rs");
    fs::write(&lib_rs, "pub fn answer() -> u32 { 42 }\n").unwrap();

    let args = vec![
        "--crate-name".into(),
        "rootpkg".into(),
        "--crate-type".into(),
        "rlib".into(),
        "--out-dir".into(),
        out.to_string_lossy().into_owned(),
        lib_rs.to_string_lossy().into_owned(),
    ];

    let k1 = compute_cache_key(&cas, "rustc", &args).expect("key 1").key;
    fs::write(pkg.join("target/junk.rs"), "pub fn junk() {}\n").unwrap();
    fs::write(pkg.join("target/debug/gen.rs"), "pub fn gen() {}\n").unwrap();
    let k2 = compute_cache_key(&cas, "rustc", &args).expect("key 2").key;
    assert_eq!(k1, k2, "target/*.rs MUST NOT affect cache key (M5)");
}

#[test]
fn m9_and_m10_profile_parsing_toolchain_and_config_scan() {
    assert!(is_non_dev_profile(
        "build",
        &["--profile".into(), "release".into()]
    ));
    assert!(is_non_dev_profile("build", &["--profile=custom".into()]));
    assert!(!is_non_dev_profile(
        "build",
        &["--profile".into(), "dev".into()]
    ));
    assert!(!is_non_dev_profile("test", &["--profile=test".into()]));

    let custom_opts = CargoOpts {
        cargo_args: vec!["--profile=profiling".to_string()],
        ..CargoOpts::default()
    };
    let plan = build_tuning_plan("build", &custom_opts, 8, "mold".into(), vec![]);
    assert_eq!(plan.mode, "release");
    assert_eq!(plan.build_jobs, None);
    assert!(!plan.rustflags.iter().any(|f| f.contains("debuginfo=")));

    // M10: +toolchain parsing.
    let parsed = parse_args(&["+nightly".into(), "build".into(), "--strict".into()])
        .expect("parse +toolchain");
    match parsed {
        CommandAction::Cargo { subcmd, opts } => {
            assert_eq!(subcmd, "build");
            assert_eq!(opts.toolchain.as_deref(), Some("+nightly"));
            assert!(opts.strict);
        }
        other => panic!("unexpected action: {other:?}"),
    }

    // H1 & M10 config scanner.
    let (has_rf, wrapper) = inspect_config_text(
        "[build]\nrustflags = [\"--cfg\", \"custom_flag\"]\nrustc-wrapper = \"sccache\"\n",
    );
    assert!(has_rf);
    assert_eq!(wrapper.as_deref(), Some("sccache"));
}

#[test]
fn l4_missing_home_and_cache_env_returns_e4001() {
    let out = Command::new(vargo_bin())
        .arg("doctor")
        .env_remove("VARGO_CAS_DIR")
        .env_remove("XDG_CACHE_HOME")
        .env_remove("HOME")
        .env_remove("LOCALAPPDATA")
        .output()
        .expect("run vargo doctor without HOME");
    assert!(!out.status.success(), "doctor without HOME must fail");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("E4001"), "expected E4001, got: {stderr}");
}

#[test]
fn n1_unit_detects_env_cli_dotted_and_inline_rustflags() {
    assert_eq!(
        detect_env_config_rustflags_in(vec![("CARGO_BUILD_RUSTFLAGS".into(), "--cfg a".into())]),
        Some("CARGO_BUILD_RUSTFLAGS".into())
    );
    assert_eq!(
        detect_env_config_rustflags_in(vec![(
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS".into(),
            "-C target-cpu=native".into()
        )]),
        Some("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS".into())
    );
    assert_eq!(
        detect_env_config_rustflags_in(vec![
            ("CARGO_BUILD_RUSTFLAGS".into(), "".into()),
            ("CARGO_TARGET__RUSTFLAGS".into(), "x".into()),
            ("OTHER_VAR".into(), "1".into()),
        ]),
        None
    );

    assert_eq!(
        detect_cli_config_overrides(&[
            "--config".into(),
            "build.rustflags=[\"--cfg\",\"a\"]".into()
        ]),
        (true, None)
    );
    assert_eq!(
        detect_cli_config_overrides(&[
            "--config=target.x86_64-unknown-linux-gnu.rustflags=[\"-C\",\"opt-level=2\"]".into()
        ]),
        (true, None)
    );
    assert_eq!(
        detect_cli_config_overrides(&[
            "--config".into(),
            "build={rustflags=[\"--cfg\",\"x\"]}".into()
        ]),
        (true, None)
    );
    assert_eq!(
        detect_cli_config_overrides(&["--config".into(), "build.rustc-wrapper=\"sccache\"".into()]),
        (false, Some("sccache".into()))
    );
    assert_eq!(
        detect_cli_config_overrides(&[
            "--".into(),
            "--config".into(),
            "build.rustflags=[\"--cfg\",\"ignored\"]".into()
        ]),
        (false, None)
    );

    assert_eq!(
        inspect_config_text("build.rustflags = [\"--cfg\", \"d\"]\n"),
        (true, None)
    );
    assert_eq!(
        inspect_config_text(
            "target.x86_64-unknown-linux-gnu.rustflags = [\"-C\", \"opt-level=2\"]\n"
        ),
        (true, None)
    );
    assert_eq!(
        inspect_config_text("target.'cfg(unix)'.rustflags = [\"--cfg\", \"u\"]\n"),
        (true, None)
    );
    assert_eq!(
        inspect_config_text("build = { jobs = 4, rustflags = [\"--cfg\", \"inline\"] }\n"),
        (true, None)
    );
    assert_eq!(
        inspect_config_text("build = { rustc-wrapper = \"sccache\" }\n"),
        (false, Some("sccache".into()))
    );
    assert_eq!(
        inspect_config_text(
            "target.x86_64-unknown-linux-gnu = { rustflags = [\"--cfg\", \"t\"] }\n"
        ),
        (true, None)
    );
    assert_eq!(
        inspect_config_text("build.rustc-wrapper = \"sccache\"\n"),
        (false, Some("sccache".into()))
    );
}

#[test]
fn n5_unit_resolve_project_dir_from_manifest_path() {
    let base = std::env::temp_dir();
    let cwd = base.join("unrelated");
    let proj_manifest = base.join("proj").join("Cargo.toml");
    assert_eq!(
        resolve_project_dir(&cwd, &["--release".into()]),
        cwd.clone()
    );
    assert_eq!(
        resolve_project_dir(
            &cwd,
            &[
                "--manifest-path".into(),
                proj_manifest.to_string_lossy().into_owned()
            ]
        ),
        base.join("proj")
    );
    assert_eq!(
        resolve_project_dir(&cwd, &["--manifest-path=sub/Cargo.toml".into()]),
        cwd.join("sub")
    );
    assert_eq!(
        resolve_project_dir(
            &cwd,
            &[
                "--".into(),
                "--manifest-path".into(),
                base.join("other")
                    .join("Cargo.toml")
                    .to_string_lossy()
                    .into_owned()
            ]
        ),
        cwd
    );
}
