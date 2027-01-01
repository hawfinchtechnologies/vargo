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
