# Vargo

**Cut Cargo peak RAM by up to 50–62%, shrink multi-worktree disk usage by 68–85%, and turn clean rebuilds into sub-second hardlink restores.**

[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Version](https://img.shields.io/badge/version-0.1.0-teal.svg)](CHANGELOG.md)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-indigo.svg)](docs/getting-started/install.md)
[![Zero Telemetry](https://img.shields.io/badge/telemetry-none%20(100%25%20local)-green.svg)](docs/security.md)

Vargo is a single-binary (~1.8 MiB), daemon-free drop-in accelerator for Cargo workspaces. Replace `cargo` with `vargo` to get live out-of-memory protection, a verified zero-copy hardlink artifact cache, automatic cold-build tuning, automatic fast-linker wiring, and diff-aware workspace testing — with zero `Cargo.toml` edits, zero background services, and zero network calls.

```bash
cargo install vargo
vargo doctor
vargo build              # faster cold builds, lower RAM, auto fast linker, hardlink CAS
vargo build --fast-dev   # minimum RAM & disk for rapid local iteration
vargo test --changed     # test only crates affected by uncommitted Git changes
```

---

## Why Vargo?

Most build tools fix only one symptom. Vargo solves the three compounding bottlenecks of Cargo development in one command:

1. **Out-of-memory crashes on laptops and CI runners**: Cargo spawns up to one compiler process per CPU core regardless of free memory. Vargo's **Live RAM Guard** checks free system memory before every job (including `build.rs` scripts) and dynamically paces concurrency so builds finish smoothly instead of getting OOM-killed.
2. **Tens of gigabytes wasted in `target/` across branches and Git worktrees**: Every branch switch, clean build, or parallel Git worktree duplicates identical compiled dependencies. Vargo stores each unique artifact once in a shared content-addressed cache and restores it into `target/` with zero-copy hardlinks.
3. **Slow cold builds with heavy defaults**: Default debug builds emit full symbol tables and use the system linker. Vargo automatically enables the fastest installed linker (`wild`, `mold`, `ld.lld`, or `ld.gold`), trims heavy debug overhead (`line-tables-only` by default, `debuginfo=0` with `--fast-dev`), and streams compiler output live to preserve Cargo pipelined compilation.

---

## How It Works

```mermaid
flowchart LR
    CLI["vargo build / test / bench"] --> Tune["Cold-Build Tuning & Auto Linker"]
    Tune --> Cargo["Cargo Build Graph"]
    Cargo --> Wrap["Vargo Compiler Wrapper"]
    Wrap --> Key["Content Key (Flags + Sources + Deps + OUT_DIR)"]
    Key -->|Cache Hit| Verify["Verify Digest & Hardlink Restore"]
    Key -->|Cache Miss| Ram["Live RAM Guard Slot"]
    Ram --> Stream["Live Streaming Compile (Pipelining Preserved)"]
    Stream --> Store["Atomic Hardlink Store + LRU Index"]
    Verify --> Target["workspace/target/"]
    Store --> Target
```

---

## Benchmarks

### 1. Real-World Repository: `BurntSushi/ripgrep` 16.0.0 (62 Packages)

Measured live with the stripped `vargo` v0.1.0 release binary on Linux (`x86_64`, `wild` 0.11 linker, `--offline`, verified working `rg` binary output after every run):

| Build Scenario | Wall Time | Aggregate Peak RAM | `target/` Disk | Cache Hits |
|---|---:|---:|---:|---:|
| Vanilla `cargo build` (cold) | 3.93 s | 1,602 MiB | 436.9 MiB | — |
| `vargo build` (cold, default) | **3.37 s (-14%)** | **1,215 MiB (-24%)** | **215.0 MiB (-51%)** | 0 / 39 |
| `vargo build --fast-dev` (cold) | **3.38 s (-14%)** | **808 MiB (-50%)** | **188.0 MiB (-57%)** | 0 / 39 |
| `vargo build` (warm clean, `rm -rf target`) | **0.32 s (12.3x faster)** | Verified `rg` | 215.0 MiB | **39 / 39 (100%)** |

Additional measured highlights on `BurntSushi/ripgrep` (62 packages) and a 16-crate multi-layer benchmark workspace:

| Workload | Baseline (Vanilla Cargo) | With Vargo Approach | Improvement |
|---|---:|---:|---:|
| `ripgrep` 3x simultaneous debug targets (disk) | 1,100 MiB logical | **358 MiB physical** | **67.5% disk saved** |
| `ripgrep` warm clean `--release` (`rm -rf target`) | 5.77 s | **0.23 s** | **25.0x faster** |
| 16-crate `cargo bench` (`opt-level=3`, warm clean) | 885 ms | **44 ms** | **20.1x faster** |
| 16-crate `cargo bench --no-run` (warm clean) | 784 ms | **34 ms** | **23.1x faster** |
| 16-crate 3x simultaneous targets (disk) | 187.4 MB logical | **27.5 MB physical** | **85.4% disk saved** |
| 16-crate RAM Guard (`VARGO_MAX_JOBS=2`) | 967 MB peak | **313 MB peak** | **67.6% less RAM** |

Reproduce the full benchmark suites locally:

```bash
python3 bench/run_bench.py
python3 bench/bench_real_repo.py
```

---

## Comparison with Existing Tools

| Capability | Vargo | kache | sccache | Hurry | cargo-sweep |
|---|:-:|:-:|:-:|:-:|:-:|
| Zero-copy hardlink artifact cache | **Yes** | Yes | Copy only | Remote | No |
| Live RAM Guard (OOM prevention) | **Yes** | No | No | No | No |
| Cold-build RAM & time tuning | **Yes** | No | No | No | No |
| Auto fast linker (`wild`/`mold`/`lld`) | **Yes** | No | No | No | No |
| Live compiler streaming (pipelining) | **Yes** | Yes | Partial | Yes | N/A |
| Diff-aware testing (`--changed`) | **Yes** | No | No | No | No |
| Budget-based LRU disk GC | **Yes** | Manual | Size cap | Remote | Age-based |
| Zero daemon / zero server required | **Yes** | Yes | No (daemon) | No (server) | Yes |

---

## Build Modes

Vargo never modifies `Cargo.toml` or `Cargo.lock`. Choose the profile behavior per invocation:

| Mode | Command | Concurrency | Debug Info | Linker & Cache |
|---|---|---|---|---|
| **Default** | `vargo build` | Smart cap (`min(6, RAM slots)`) | `line-tables-only` (keeps stack file:line) | Auto fast linker + Hardlink CAS |
| **Fast Dev** | `vargo build --fast-dev` | Tight cap (`min(4, RAM slots)`) | `debuginfo=0` (lowest RAM & disk) | Auto fast linker + Hardlink CAS |
| **Strict** | `vargo build --strict` | Live RAM Guard only | Project default untouched | Auto fast linker + Hardlink CAS |
| **Release / Bench** | `vargo build --release` / `vargo bench` | Live RAM Guard only | Project release profile untouched | Auto fast linker + Hardlink CAS |
| **Bypass** | `VARGO_DISABLE=1 vargo build` | Vanilla Cargo | Vanilla Cargo | Disabled (instant kill switch) |

Pass `--no-fast-linker` to keep your default system linker, or `-j N` to override Cargo's concurrency explicitly.

---

## Installation & Quickstart

### Install

```bash
# From crates.io
cargo install vargo

# Or build from source
git clone https://github.com/hawfinch-oss/vargo.git
cd vargo
cargo install --path .
```

Prebuilt release archives for Linux (`x86_64`, `aarch64`), macOS (`arm64`, `x86_64`), and Windows (`x86_64`) are also published on GitHub Releases.

### Verify Your Machine

```bash
vargo doctor
```

Example output:

```text
vargo doctor (v0.1.0)
  cache_dir:    /home/user/.cache/vargo
  cache_perms:  ok (owner-only)
  hardlinks:    supported
  ram_mb:       9786 available / 31127 total
  ram_guard:    10 concurrent slots (reserve=2048 MB, per_job=768 MB, max=32)
  linker:       wild
  cargo:        cargo 1.100.1
  rustc:        rustc 1.100.1
```

### Daily Commands

```bash
# Build, check, run, test, or benchmark any Cargo workspace
vargo build
vargo check --all-targets
vargo run -- --help
vargo test
vargo test --changed        # run tests only for crates affected by Git changes
vargo bench

# Inspect deduplicated disk usage across cache and multiple target folders
vargo stats
vargo stats ./target ../worktree-b/target

# Evict oldest unused cache entries down to a disk budget (or wipe completely)
vargo gc --max-gb 10
vargo gc --all

# Print .cargo/config.toml or shell integration snippet
vargo init
```

---

## CI / Low-RAM Runner Recipes

### GitHub Actions

```yaml
- name: Build with Vargo (RAM-guarded + Hardlink CAS)
  env:
    VARGO_RAM_RESERVE_MB: "1536"
    VARGO_PER_JOB_MB: "768"
    VARGO_CAS_DIR: "${{ github.workspace }}/.vargo-cache"
  run: |
    vargo build --fast-dev
    vargo test
    vargo gc --max-gb 5
```

### GitLab CI

```yaml
build:
  variables:
    VARGO_RAM_RESERVE_MB: "2048"
    VARGO_MAX_JOBS: "4"
  script:
    - vargo doctor
    - vargo build --release
    - vargo stats
```

---

## Configuration Reference

| Environment Variable | Default | Purpose |
|---|---|---|
| `VARGO_CAS_DIR` | `~/.cache/vargo` (`%LOCALAPPDATA%\vargo\cache` on Windows) | Shared hardlink artifact cache directory |
| `VARGO_RAM_RESERVE_MB` | `2048` | Minimum free system RAM (MiB) kept reserved for the OS |
| `VARGO_PER_JOB_MB` | `768` | Estimated memory budget (MiB) per concurrent compiler job |
| `VARGO_MAX_JOBS` | Host CPU count (clamped `1..=32`) | Upper ceiling on concurrent RAM Guard slots |
| `VARGO_DISABLE` | Unset | Set to `1` to bypass Vargo and invoke vanilla `cargo` directly |

---

## Security & Privacy

Vargo is designed to fail closed and stay strictly local:

- **Tamper-proof restores**: Every cached blob is verified against its cryptographic digest and size before hardlinking into `target/`. Any corrupted entry is discarded and cleanly recompiled.
- **Strict path confinement**: Manifest artifact names are validated as single safe filenames; traversal paths and symlink escapes are rejected (`E3002`).
- **Owner-only permissions**: Cache directories enforce `0700` permissions and metadata/locks use `0600`. Vargo refuses group- or world-accessible cache directories (`E5001`).
- **Environment secret isolation**: Only an explicit allowlist of non-secret Cargo package metadata variables enters the cache key. Host secrets (`GITHUB_TOKEN`, `AWS_SECRET_ACCESS_KEY`, etc.) are never read into cache keys, manifests, or logs.
- **Zero telemetry**: Vargo makes zero outbound network connections and writes zero tracking data. Run `vargo gc --all` at any time to wipe all local cache files.

---

## Documentation

Full documentation is maintained in parallel under `docs/` and builds with `mkdocs build --strict`:

- [Overview](docs/index.md) · [Installation](docs/getting-started/install.md) · [Quickstart](docs/getting-started/quickstart.md)
- [RAM Guard & Build Modes](docs/guides/ram-guard.md) · [Worktrees & Cache Management](docs/guides/worktrees-and-cache.md)
- [How Caching Works](docs/concepts/how-caching-works.md) · [CLI Reference](docs/reference/cli.md) · [Error Reference](docs/reference/errors.md)
- [Troubleshooting](docs/troubleshooting.md) · [Security & Privacy](docs/security.md) · [Release Notes](docs/release-notes.md) · [Glossary](docs/glossary.md)

## Security Reporting & License

- To report a security vulnerability, see [SECURITY.md](SECURITY.md) or email `oss@hawfinch.in`.
- Licensed under the [Apache License, Version 2.0](LICENSE). Copyright 2027 Hawfinch Technologies.
