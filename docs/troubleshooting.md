# Troubleshooting

## Fast linker not detected (`linker: default-ld`)

`vargo doctor` prints which linker Vargo will use. Detection priority is:

1. `wild`
2. `mold`
3. `ld.lld`
4. `ld.gold`
5. `default-ld` (system fallback)

If Vargo reports `default-ld`:

- Install `wild`, `mold`, or `lld` using your OS package manager and confirm it is executable on `PATH`.
- On macOS or Windows where a specific fast linker is unavailable, Vargo automatically falls back to the platform linker without failing the build.
- To disable fast-linker wiring explicitly for a build, pass `--no-fast-linker`.

## `hardlinks: fallback-copy` in `vargo doctor`

Hardlinks work only when the cache directory and your workspace `target/` directory live on the same filesystem volume.

- **Cause**: `~/.cache/vargo` is on a different mount or partition than your repositories (for example, `/` vs. `/mnt/data` or a container volume mount).
- **Fix**: Point `VARGO_CAS_DIR` to a private directory on the same volume as your workspaces:

```bash
mkdir -p /mnt/data/.vargo-cache && chmod 700 /mnt/data/.vargo-cache
export VARGO_CAS_DIR=/mnt/data/.vargo-cache
vargo doctor
```

## Unexpected cache misses

If warm clean rebuilds show `misses > 0`:

1. **Toolchain changed**: Updating `rustc` changes the compiler identity key and invalidates prior entries safely.
2. **Build mode changed**: Switching between default, `--fast-dev`, `--strict`, or `--release` changes compiler flags and uses separate cache keys.
3. **Tracked extra file modified**: Crates using `include_bytes!`, `include_str!`, or `build.rs` outputs miss whenever an embedded or generated file changes.
4. **Custom `RUSTFLAGS`**: Changing `RUSTFLAGS` or `CARGO_ENCODED_RUSTFLAGS` between invocations produces a new key.

## Permission error `E5001` on shared hosts

Vargo refuses cache directories that are group- or world-accessible (`mode & 0o077 != 0`) to prevent other local users from tampering with cached artifacts.

Fix permissions on the directory:

```bash
chmod 700 "${VARGO_CAS_DIR:-$HOME/.cache/vargo}"
```

Never point `VARGO_CAS_DIR` at a shared world-writable directory such as `/tmp`.

## Permission denied when running `strip`, `patchelf`, or `objcopy`

Cached artifacts restored into `target/` are read-only (`0444`) hardlinks sharing an inode with Vargo's cache. Modifying them in place is intentionally blocked so the shared cache cannot be silently corrupted.

- **Fix**: Copy the binary to a staging path before stripping or patching it (`cp target/release/mybin dist/mybin && strip dist/mybin`), or write to a new file and rename it into place.
- **Note**: Because a restored or freshly built artifact shares an inode with its cache blob, the read-only permissions also apply to that file in `target/`. Cargo replaces these files by unlinking and recreating them, so normal builds are unaffected. The permissions are a safeguard, not a security boundary. A tool that changes permissions first and then edits in place can still modify the blob. Vargo detects this on the next restore, purges the entry and rebuilds.

## Existing `RUSTC_WRAPPER` or `.cargo/config.toml` rustflags

- **Existing wrapper**: If `RUSTC_WRAPPER`, `RUSTC_WORKSPACE_WRAPPER`, or `build.rustc-wrapper` is already configured (for example `sccache` or another compiler wrapper), Vargo detects the existing wrapper instead of silently overwriting it. Unset the conflicting wrapper variable when you want Vargo to manage caching, or set `VARGO_DISABLE=1` to run with your existing wrapper unchanged.
- **Custom project `rustflags`**: If your workspace defines `rustflags` via `.cargo/config[.toml]` (section tables, top-level dotted keys, or inline tables), `CARGO_BUILD_RUSTFLAGS`, `CARGO_TARGET_<TRIPLE>_RUSTFLAGS`, or `--config` CLI arguments, Vargo preserves your project flags instead of overriding them with `CARGO_ENCODED_RUSTFLAGS`. When it does, it skips its own rustflags tuning, including fast-linker selection, and prints a notice.
- **Building another repo with `--manifest-path`**: Vargo resolves `.cargo/config[.toml]`, `rust-toolchain.toml`, and `rustc -vV` from the directory containing the target `--manifest-path` rather than the current working directory.

## Crates that depend on volatile environment variables

Vargo tracks `# env-dep:` variable names per crate key and stores separate variant entries keyed by cryptographic hashes of those values (raw values are never written to disk). Switching between recurring values (for example, toggling `STAMP=v1` and `STAMP=v2`) hits each cached variant cleanly without purging prior entries. Only values that are unique on every single build (such as a wall-clock timestamp or CI run ID) will miss each time; keep such values stable across builds (for example, derive them from the commit SHA) if you want cache hits on that crate.

## Diagnosing cache store errors or fail-open fallbacks (`VARGO_VERBOSE=1`)

Non-security cache I/O errors (such as a read-only home directory or full disk) fail open so your build still succeeds, and store failures are counted without aborting compilation. To inspect why an entry missed or failed to store, run with `VARGO_VERBOSE=1`:

```bash
VARGO_VERBOSE=1 vargo build
```

## Bypassing Vargo immediately (`VARGO_DISABLE=1`)

If you need to compare against vanilla Cargo or rule out Vargo while debugging a build issue, set `VARGO_DISABLE=1`:

```bash
VARGO_DISABLE=1 vargo build
```

This bypasses caching, RAM Guard, linker wiring, and cold-build tuning completely and invokes `cargo` directly.

## Resetting a corrupted cache

If a disk error or interrupted filesystem operation leaves stale entries behind, run:

```bash
vargo gc --all
```

This removes the entire cache directory cleanly without touching your repository or `Cargo.lock`.
