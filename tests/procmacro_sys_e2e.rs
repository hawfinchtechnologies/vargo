//! End-to-end tests for real proc-macro crates and native C `-sys` static libraries.

mod common;

use common::{vargo_bin, EphemeralDir};
use std::fs;
use std::process::Command;

#[test]
fn e2e_procmacro_cached_and_edit_invalidates_consumer() {
    let tmp = EphemeralDir::new("e2e_procmacro");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(ws.join("my_macro/src")).unwrap();
    fs::create_dir_all(ws.join("consumer/src")).unwrap();

    fs::write(
        ws.join("Cargo.toml"),
        "[workspace]\nmembers = [\"my_macro\", \"consumer\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    fs::write(
        ws.join("my_macro/Cargo.toml"),
        "[package]\nname = \"my_macro\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\nproc-macro = true\n",
    )
    .unwrap();
    fs::write(
        ws.join("my_macro/src/lib.rs"),
        "extern crate proc_macro;\nuse proc_macro::TokenStream;\n\n#[proc_macro]\npub fn stamp(_: TokenStream) -> TokenStream {\n    \"\\\"macro_v1\\\"\".parse().unwrap()\n}\n",
    )
    .unwrap();
    fs::write(
        ws.join("consumer/Cargo.toml"),
        "[package]\nname = \"consumer\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nmy_macro = { path = \"../my_macro\" }\n",
    )
    .unwrap();
    fs::write(
        ws.join("consumer/src/main.rs"),
        "fn main() {\n    println!(\"{}\", my_macro::stamp!());\n}\n",
    )
    .unwrap();

    // 1. Cold build populates CAS for both proc-macro and consumer.
    let b1 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("cold proc-macro build");
    assert!(
        b1.status.success(),
        "b1 stderr={}",
        String::from_utf8_lossy(&b1.stderr)
    );
    let r1 = Command::new(ws.join("target/debug/consumer"))
        .output()
        .expect("run consumer v1");
    assert_eq!(String::from_utf8_lossy(&r1.stdout).trim(), "macro_v1");

    // 2. Wipe target/ and run warm rebuild -> 100% CAS hits + identical output.
    fs::remove_dir_all(ws.join("target")).unwrap();
    let b2 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("warm proc-macro build");
    assert!(
        b2.status.success(),
        "b2 stderr={}",
        String::from_utf8_lossy(&b2.stderr)
    );
    let err2 = String::from_utf8_lossy(&b2.stderr);
    assert!(
        err2.contains("hits=2 misses=0"),
        "expected proc-macro + consumer CAS hits: {err2}"
    );
    let r2 = Command::new(ws.join("target/debug/consumer"))
        .output()
        .expect("run consumer v1 warm");
    assert_eq!(String::from_utf8_lossy(&r2.stdout).trim(), "macro_v1");

    // 3. Edit proc-macro to emit "macro_v2", rebuild, and assert consumer reflects new expansion.
    fs::write(
        ws.join("my_macro/src/lib.rs"),
        "extern crate proc_macro;\nuse proc_macro::TokenStream;\n\n#[proc_macro]\npub fn stamp(_: TokenStream) -> TokenStream {\n    \"\\\"macro_v2\\\"\".parse().unwrap()\n}\n",
    )
    .unwrap();
    let b3 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("edited proc-macro build");
    assert!(
        b3.status.success(),
        "b3 stderr={}",
        String::from_utf8_lossy(&b3.stderr)
    );
    let r3 = Command::new(ws.join("target/debug/consumer"))
        .output()
        .expect("run consumer v2");
    assert_eq!(String::from_utf8_lossy(&r3.stdout).trim(), "macro_v2");
}

#[cfg(unix)]
#[test]
fn e2e_sys_native_static_lib_bypasses_unsafe_cache_and_updates() {
    let tmp = EphemeralDir::new("e2e_sys_native");
    let ws = tmp.path().join("ws");
    let cas = tmp.path().join("cas");
    fs::create_dir_all(ws.join("tiny_sys/src")).unwrap();
    fs::create_dir_all(ws.join("app/src")).unwrap();

    fs::write(
        ws.join("Cargo.toml"),
        "[workspace]\nmembers = [\"tiny_sys\", \"app\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    fs::write(
        ws.join("tiny_sys/Cargo.toml"),
        "[package]\nname = \"tiny_sys\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    fs::write(
        ws.join("tiny_sys/native.c"),
        "int tiny_val(void) { return 41; }\n",
    )
    .unwrap();
    fs::write(
        ws.join("tiny_sys/build.rs"),
        r#"use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=native.c");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let obj = out_dir.join("native.o");
    let lib = out_dir.join("libtiny.a");
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let st = Command::new(&cc)
        .args(["-c", "native.c", "-o"])
        .arg(&obj)
        .status()
        .expect("run cc");
    assert!(st.success(), "cc failed");
    let st_ar = Command::new("ar")
        .args(["crus"])
        .arg(&lib)
        .arg(&obj)
        .status()
        .expect("run ar");
    assert!(st_ar.success(), "ar failed");
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=tiny");
}
"#,
    )
    .unwrap();
    fs::write(
        ws.join("tiny_sys/src/lib.rs"),
        "extern \"C\" {\n    pub fn tiny_val() -> i32;\n}\n\npub fn get_val() -> i32 {\n    unsafe { tiny_val() }\n}\n",
    )
    .unwrap();
    fs::write(
        ws.join("app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ntiny_sys = { path = \"../tiny_sys\" }\n",
    )
    .unwrap();
    fs::write(
        ws.join("app/src/main.rs"),
        "fn main() {\n    println!(\"{}\", tiny_sys::get_val());\n}\n",
    )
    .unwrap();

    // 1. Build with native.c returning 41.
    let b1 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("sys build 1");
    assert!(
        b1.status.success(),
        "b1 stderr={}",
        String::from_utf8_lossy(&b1.stderr)
    );
    let r1 = Command::new(ws.join("target/debug/app"))
        .output()
        .expect("run app 41");
    assert_eq!(String::from_utf8_lossy(&r1.stdout).trim(), "41");

    // 2. Edit native.c to return 99 and rebuild (including clean target/) -> must output 99.
    fs::write(
        ws.join("tiny_sys/native.c"),
        "int tiny_val(void) { return 99; }\n",
    )
    .unwrap();
    fs::remove_dir_all(ws.join("target")).unwrap();
    let b2 = Command::new(vargo_bin())
        .args(["build", "--fast-dev", "--cas", cas.to_str().unwrap()])
        .current_dir(&ws)
        .output()
        .expect("sys build 2");
    assert!(
        b2.status.success(),
        "b2 stderr={}",
        String::from_utf8_lossy(&b2.stderr)
    );
    let r2 = Command::new(ws.join("target/debug/app"))
        .output()
        .expect("run app 99");
    assert_eq!(String::from_utf8_lossy(&r2.stdout).trim(), "99");
}
