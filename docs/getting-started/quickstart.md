# Quickstart

This guide walks through checking your workstation, running a cold build, verifying a warm clean rebuild, and managing cache space.

## 1. Check your environment

Run `vargo doctor` from any terminal:

```bash
vargo doctor
```

Example output:

```text
vargo doctor
------------
cache_dir:      /home/user/.cache/vargo
cache_perms:    ok (owner-only)
hardlinks:      supported
ram_mb:         14200 available / 16384 total
ram_guard:      15 concurrent slots (reserve=2048 MiB, per_job=768 MiB, max=16)
linker:         wild
cargo:          cargo 1.100.1
rustc:          rustc 1.100.1
```

If `hardlinks` reports `fallback-copy`, your cache directory and workspace are on different filesystems or the filesystem does not support hardlinks. Set `VARGO_CAS_DIR` to a path on the same filesystem as your workspaces to enable zero-copy hardlinks.

## 2. Run your first cold build

From the root of any Cargo project, replace `cargo` with `vargo`:

```bash
vargo build
```

Vargo prints a summary line when the build completes:

```text
[vargo] build exit=0 time_ms=3220 hits=0 misses=39 linker=wild ram_avail_mb=14200/16384 ram_slots=15
```

All compiled crates are stored in your local artifact cache while Cargo compiles with live diagnostic streaming enabled.

## 3. Verify a warm clean rebuild

Delete `target/` and run `vargo build` again:

```bash
rm -rf target
vargo build
```

Every unchanged crate restores directly from the cache via hardlinks:

```text
[vargo] build exit=0 time_ms=250 hits=39 misses=0 linker=wild ram_avail_mb=14180/16384 ram_slots=15
```

## 4. Run tests and benchmarks

Vargo supports `build`, `check`, `test`, `run`, and `bench`:

```bash
vargo check
vargo test
vargo test --changed
vargo run -- --help
vargo bench
```

Passing `--changed` to `vargo test` inspects uncommitted Git changes and runs tests only for affected workspace crates and their reverse dependents.

## 5. Inspect disk savings and trim the cache

Check logical vs. physical disk usage across your cache and project `target/` directories:

```bash
vargo stats ~/.cache/vargo ./target
```

Keep the cache within a fixed gigabyte budget (default is 10 GB when `--max-gb` is omitted):

```bash
vargo gc --max-gb 10
```

Remove the entire local cache at any time:

```bash
vargo gc --all
```

Next: [RAM Guard & Build Modes](../guides/ram-guard.md)
