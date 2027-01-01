# How Caching Works

Vargo intercepts individual compiler invocations via Cargo's `RUSTC_WRAPPER` interface, computes a cryptographic content key for each build unit, and restores matching outputs via hardlinks.

## Build-unit lifecycle

```mermaid
flowchart LR
    A["Cargo invokes compiler"] --> B["Compute content key"]
    B --> C{"Cache hit?"}
    C -- Yes --> D["Verify extra deps & blob integrity"]
    D -- Valid --> E["Hardlink outputs into target/"]
    D -- Invalid --> F["Acquire RAM Guard slot"]
    C -- No --> F
    F --> G["Run compiler with live stderr streaming"]
    G --> H["Store blobs, depfile list & metadata"]
```

## What enters the cache key

To guarantee build soundness, Vargo hashes every input that affects the compiled output:

1. **Compiler identity**: Exact output of `rustc -vV` (compiler version, commit hash, host target).
2. **Normalized compiler flags**: Optimization level, target triple, crate type, `cfg` flags, and edition, with workspace-specific output paths normalized so different worktrees produce matching keys.
3. **External dependencies**: Content digests of linked `--extern` libraries.
4. **Source files**: Content digests of the crate's source tree.
5. **Generated `OUT_DIR` files**: Content digests of files produced by `build.rs` scripts before compilation.
6. **Allowlisted Cargo build variables**: Only explicit non-secret Cargo metadata variables (`CARGO_PKG_*`, `CARGO_CRATE_NAME`, `CARGO_BIN_NAME`, `CARGO_PRIMARY_PACKAGE`). Host credentials and tokens never enter the key.

## Extra dependencies (`include_bytes!`, `include_str!`, and `cargo:rustc-env=`)

Crates often embed files outside `src/` using macros like `include_bytes!` or `include_str!`, or inject build-time values such as Git SHAs using `cargo:rustc-env=` from `build.rs`. When a crate compiles on a cache miss, Vargo parses the compiler's emitted `.d` dependency file and records:

- Every additional tracked file path and its content digest.
- Every `# env-dep:` variable name and a cryptographic digest of its value (raw values are never stored in cache manifests).

On a subsequent cache hit, Vargo re-hashes every recorded extra file and re-verifies every tracked environment dependency against the current process environment before restoring artifacts. If any embedded file or `rustc-env` value changed or was removed, the entry is treated as a cache miss and the crate is freshly compiled. To prevent volatile build values (such as per-second timestamps) from growing the cache without bound, Vargo caps tracked environment variants per base key at 8 (evicting the oldest variant automatically) and sweeps orphaned variant index files during `vargo gc`.

## Primary-crate incremental preservation

In default dev mode (`inc=primary`), primary workspace crates (including every member of a virtual workspace when building the full workspace) stay incremental and uncached under RAM Guard for ~0.3 s edit loops, while non-primary third-party dependencies have `-C incremental` stripped so they hit the shared Hardlink CAS cleanly. For fresh Git worktrees or CI runs that want 100% of workspace and dependency crates cached, use `vargo build --fast-dev`, `vargo build --release`, or `CARGO_INCREMENTAL=0 vargo build`. In `--strict` mode (`inc=on`), Cargo's `-C incremental` flag is preserved verbatim across both primary and non-primary workspace crates.

## Native system library passthrough

When a final `bin`, `cdylib`, or `test` target links external native libraries via `-l` (for example, a system `libssl`), changes to the installed system library outside the workspace could otherwise make a cached binary stale. Vargo automatically passes those `-l` link targets through to `rustc` without caching the final linked output, while still caching all upstream `rlib`, `rmeta`, and `proc-macro` crates.

## Live diagnostic streaming (pipelined builds)

Cargo starts compiling downstream crates as soon as an upstream crate emits its `.rmeta` metadata notice on `stderr`. During a cold compile, Vargo forwards compiler `stderr` immediately in small chunks rather than buffering until the compiler exits, preserving Cargo's pipelined build parallelism. If compiler diagnostics exceed the bounded replay buffer, Vargo skips storing that entry so cached warnings or JSON messages are never truncated.

## Zero-copy hardlink restore, read-only blobs, and integrity checks

When a cache entry matches:

1. Vargo verifies every tracked extra file and `# env-dep:` value.
2. Vargo validates that every artifact filename is a safe single-component filename confined to the compiler's `--out-dir`.
3. Vargo verifies the file size and cryptographic digest of every cached binary blob before linking it into `target/`.
4. Vargo creates an atomic hardlink via a temporary file and rename into `--out-dir` (or falls back to an atomic copy if the cache and workspace are on different filesystems).

Cached blobs are stored with read-only (`0444`) permissions on POSIX systems. Because hardlinks share the underlying inode between the cache and `target/`, marking a cached blob read-only also makes the linked artifact in `target/` read-only. This is harmless for Cargo (which unlinks files before rewriting them) and guards against accidental in-place edits by post-processing tools (`strip`, `patchelf`, `objcopy`). It is an accidental-edit safeguard rather than a hard security boundary—a tool that explicitly `chmod`s the file first can still overwrite the shared inode, and Vargo detects that on the next restore via digest verification, purges the modified blob, and recompiles cleanly. If you need to modify a restored binary in place, copy or unlink it first.

## Fail-closed security vs. fail-open I/O

- **Security and integrity checks fail closed**: If a cached blob fails digest verification, a manifest contains an unsafe path, or cache directory permissions are insecure (`E5001`), Vargo rejects the entry and refuses to use untrusted data.
- **Non-security cache I/O fails open**: If the cache directory is on a read-only filesystem, out of disk space, or temporarily locked, Vargo emits a one-line warning and falls back to vanilla compilation so a cache issue never breaks your build. Set `VARGO_VERBOSE=1` for detailed cache diagnostics.
