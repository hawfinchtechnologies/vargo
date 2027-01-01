# CLI Reference

## Synopsis

```text
vargo [+toolchain] <command> [options] [args...]
```

Vargo forwards optional `+toolchain` selectors (for example, `vargo +nightly build`) directly to Cargo and honors the `CARGO` environment variable when a custom Cargo binary path is set.

## Global options

| Option | Description |
|---|---|
| `-h`, `--help`, `help` | Print usage summary and exit `0`. |
| `-V`, `--version`, `version` | Print installed Vargo version and exit `0`. |

## Commands

### `vargo build | check | test | run | bench`

Runs the corresponding Cargo subcommand with Vargo's artifact cache, RAM Guard, cold-build tuning, and automatic fast linker enabled. Exits with Cargo's exact exit code.

```bash
vargo [+toolchain] build [--cas DIR] [--fast-dev] [--strict] [--no-fast-linker] [cargo args...]
vargo [+toolchain] test  [--cas DIR] [--fast-dev] [--strict] [--no-fast-linker] [--changed] [cargo args...]
```

| Flag | Applies to | Description |
|---|---|---|
| `+toolchain` | All Cargo commands | Optional rustup toolchain override (e.g., `+nightly`, `+1.88.0`) forwarded to Cargo. |
| `--cas DIR` | All Cargo commands | Override the local cache directory for this run. |
| `--fast-dev` | Debug builds | Use minimal debug symbols (`debuginfo=0`) and a tighter default job cap (`min(4, ram_slots)`). |
| `--strict` | All Cargo commands | Disable debuginfo, job-cap, and `CARGO_INCREMENTAL=0` overrides while keeping cache, RAM Guard, and linker wiring. Recommended for tight single-crate incremental edit loops. |
| `--no-fast-linker` | All Cargo commands | Disable automatic fast-linker detection and use the system default linker. |
| `--changed` | `test` | Inspect uncommitted Git changes and test only affected workspace packages and their reverse dependents (inserted before any `--` test-harness separator). |
| `--` | All Cargo commands | Forward all remaining arguments verbatim to Cargo. |

All unrecognized flags and arguments (including `--profile <name>`) are passed directly to Cargo. If an existing `RUSTC_WRAPPER` or `RUSTC_WORKSPACE_WRAPPER` is already configured in your environment or `.cargo/config.toml`, Vargo detects it and avoids silently overwriting your wrapper setup.

### `vargo stats`

Reports logical size, deduplicated physical size (counting unique file inodes), disk savings percentage, file count, and unique inode count.

```bash
vargo stats [--cas DIR] [dirs...]
```

- When `[dirs...]` is omitted, `vargo stats` inspects the cache directory (`--cas DIR` or default).
- When one or more directories are supplied, `vargo stats` measures deduplication across all listed paths combined.

### `vargo gc`

Reclaims disk space in the local artifact cache.

```bash
vargo gc [--cas DIR] [--max-gb N]
vargo gc [--cas DIR] --all
```

| Flag | Default | Description |
|---|---|---|
| `--cas DIR` | Default cache dir | Target cache directory to clean. |
| `--max-gb N` | `10` | Target maximum cache size in gigabytes (non-negative finite number). Evicts least-recently-used entries and orphan blobs until under budget. |
| `--all` | Off | Permanently delete all cached blobs, manifests, lock files, and cache metadata. |

### `vargo doctor`

Checks cache directory permissions, filesystem hardlink support, available memory, RAM Guard slot budget, detected fast linker, and installed `cargo` / `rustc` toolchains.

```bash
vargo doctor [--cas DIR]
```

### `vargo init`

Prints copy-pasteable configuration snippets for `.cargo/config.toml`, shell profiles (`RUSTC_WRAPPER`), and the `VARGO_DISABLE=1` bypass.

```bash
vargo init
```

## Environment variables

| Variable | Default | Description |
|---|---|---|
| `VARGO_DISABLE` | Unset | Set to `1` to bypass Vargo completely and execute vanilla `cargo` directly. |
| `VARGO_CAS_DIR` | `~/.cache/vargo` (POSIX) or `%LOCALAPPDATA%\vargo\cache` (Windows) | Override the default cache directory path. |
| `XDG_CACHE_HOME` | `~/.cache` | Used on POSIX when `VARGO_CAS_DIR` is unset (`$XDG_CACHE_HOME/vargo`). |
| `VARGO_RAM_RESERVE_MB` | `2048` | Minimum MiB of free memory reserved for the OS before adding compiler slots. |
| `VARGO_RAM_PER_JOB_MB` | `768` | Memory budget in MiB per concurrent compiler job (minimum `64`). |
| `VARGO_MAX_JOBS` | Logical CPU count | Maximum concurrent RAM Guard slots (clamped to `1..=32`). |
| `VARGO_VERBOSE` | Unset | Set to `1` to emit detailed cache store/restore diagnostics and fail-open warnings to `stderr`. |
| `CARGO` | `cargo` on `PATH` | Custom Cargo executable path honored by Vargo instead of always invoking `cargo` from `PATH`. |
