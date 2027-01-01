//! Shared ephemeral test workspace helpers (never touches user `~/.cache/vargo`).
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

/// Ephemeral isolated directory that removes itself automatically on drop.
pub struct EphemeralDir {
    path: PathBuf,
}

impl EphemeralDir {
    pub fn new(prefix: &str) -> Self {
        let pid = std::process::id();
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("vargo_test_{prefix}_{pid}_{seq}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create ephemeral test dir");
        Self { path: dir }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for EphemeralDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn vargo_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_vargo"))
}

/// Creates a minimal two-crate Cargo workspace (`util` lib + `app` bin) in `root`.
pub fn create_sample_workspace(root: &Path) {
    let util_src = root.join("crates/util/src");
    let app_src = root.join("crates/app/src");
    fs::create_dir_all(&util_src).expect("mkdir util");
    fs::create_dir_all(&app_src).expect("mkdir app");

    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/util\", \"crates/app\"]\nresolver = \"2\"\n",
    )
    .expect("write workspace Cargo.toml");

    fs::write(
        root.join("crates/util/Cargo.toml"),
        "[package]\nname = \"util\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("write util Cargo.toml");

    fs::write(
        util_src.join("lib.rs"),
        "pub fn greet(who: &str) -> String {\n    format!(\"hello {who}\")\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn it_greets() {\n        assert_eq!(greet(\"vargo\"), \"hello vargo\");\n    }\n}\n",
    )
    .expect("write util lib.rs");

    fs::write(
        root.join("crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nutil = { path = \"../util\" }\n",
    )
    .expect("write app Cargo.toml");

    fs::write(
        app_src.join("main.rs"),
        "fn main() {\n    println!(\"{}\", util::greet(\"world\"));\n}\n",
    )
    .expect("write app main.rs");
}
