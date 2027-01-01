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

## Extra dependencies (`include_bytes!` and `include_str!`)

Crates often embed files outside `src/` using macros like `include_bytes!` or `include_str!`. When a crate compiles on a cache miss, Vargo parses the compiler's emitted `.d` dependency file and records the path and content digest of every additional tracked file.

On a subsequent cache hit, Vargo re-hashes every recorded extra dependency before restoring artifacts. If any embedded file changed or was removed, the entry is treated as a cache miss and the crate is freshly compiled.

## Live diagnostic streaming (pipelined builds)

Cargo starts compiling downstream crates as soon as an upstream crate emits its `.rmeta` metadata notice on `stderr`. During a cold compile, Vargo forwards compiler `stderr` immediately in small chunks rather than buffering until the compiler exits, preserving Cargo's pipelined build parallelism.

## Zero-copy hardlink restore and integrity checks

When a cache entry matches:

1. Vargo verifies every tracked extra dependency on disk.
2. Vargo validates that every artifact filename is a safe single-component filename confined to the compiler's `--out-dir`.
3. Vargo verifies the file size and cryptographic digest of every cached binary blob before linking it into `target/`.
4. Vargo creates a filesystem hardlink into `--out-dir` (or falls back to an atomic copy if the cache and workspace are on different filesystems).

If any integrity check fails, Vargo fails closed, discards the corrupted entry, and falls back to compiling the crate cleanly.
