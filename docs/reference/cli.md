# CLI Reference

## Synopsis

```text
vargo <command> [options] [args...]
```

## Global options

| Option | Description |
|---|---|
| `-h`, `--help`, `help` | Print usage summary and exit `0`. |
| `-V`, `--version`, `version` | Print installed Vargo version and exit `0`. |

## Commands

### `vargo build | check | test | run | bench`

Runs the corresponding Cargo subcommand with Vargo's artifact cache, RAM Guard, cold-build tuning, and automatic fast linker enabled. Exits with Cargo's exact exit code.

```bash
vargo build [--cas DIR] [--fast-dev] [--strict] [--no-fast-linker] [cargo args...]
vargo test  [--cas DIR] [--fast-dev] [--strict] [--no-fast-linker] [--changed] [cargo args...]
```

| Flag | Applies to | Description |
|---|---|---|
| `--cas DIR` | All Cargo commands | Override the local cache directory for this run. |
| `--fast-dev` | Debug builds | Use minimal debug symbols (`debuginfo=0`) and a tighter default job cap (`min(4, ram_slots)`). |
| `--strict` | All Cargo commands | Disable debuginfo, job-cap, and `CARGO_INCREMENTAL=0` overrides while keeping cache, RAM Guard, and linker wiring. |
| `--no-fast-linker` | All Cargo commands | Disable automatic fast-linker detection and use the system default linker. |
| `--changed` | `test` | Inspect uncommitted Git changes and test only affected workspace packages and their reverse dependents. |
| `--` | All Cargo commands | Forward all remaining arguments verbatim to Cargo. |

All unrecognized flags and arguments are passed directly to Cargo.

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
