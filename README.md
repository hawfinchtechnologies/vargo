# Vargo

**Cut Cargo peak RAM by up to 50–62%, shrink multi-worktree disk usage by 68–85%, and turn clean rebuilds into sub-second hardlink restores.**

[![CI](https://github.com/hawfinchtechnologies/vargo/actions/workflows/ci.yml/badge.svg)](https://github.com/hawfinchtechnologies/vargo/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Version](https://img.shields.io/badge/version-0.1.0-teal.svg)](CHANGELOG.md)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-brightgreen.svg)](docs/getting-started/install.md)
[![Zero Telemetry](https://img.shields.io/badge/telemetry-none%20(100%25%20local)-green.svg)](docs/security.md)

**Vargo** (*Velocity Cargo*) is a single-binary (~1.9 MiB), daemon-free drop-in accelerator for Cargo workspaces. Replace `cargo` with `vargo` to get live out-of-memory protection, a verified zero-copy hardlink artifact cache, automatic cold-build tuning, automatic fast-linker wiring, and diff-aware workspace testing — with zero `Cargo.toml` edits, zero background services, and zero network calls.

> **Scope & Safety:** Vargo is built for developer laptops, low-RAM CI runners, and multi-worktree / AI-agent workflows. For production release builds, use `vargo build --release --strict` or `VARGO_DISABLE=1`. **If anything ever looks unexpected, run `VARGO_DISABLE=1 vargo ...` to bypass immediately.**

```bash
cargo binstall vargo     # instant prebuilt binary (or: cargo install vargo)
vargo doctor
vargo build              # faster cold builds, lower RAM, auto fast linker, hardlink CAS
vargo build --fast-dev   # minimum RAM & disk for rapid local iteration
vargo test --changed     # test only crates affected by uncommitted Git changes
```

![Vargo terminal demo](assets/vargo-demo.gif)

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

### 1. Real-World Open-Source Repositories (4 Workspaces, 3-Run Median)

Measured live with the stripped `vargo` v0.1.0 release binary on Linux (`x86_64`, 32 vCPU, 31,128 MiB RAM, `rustc 1.100.1`, `cargo 1.100.1`, `--offline`, **3-run median**, verified working binary `--version` after every run; full JSON in [`bench/multi_repo_results.json`](bench/multi_repo_results.json)):

| Repository (Commit) | Packages | Vanilla Cold (Time / Peak RAM) | `vargo` Default Cold | `vargo --fast-dev` Cold | `vargo` Default Warm Clean (`rm -rf target`) | Dep Cache Hits |
|---|---:|---:|---:|---:|---:|---:|
| `BurntSushi/ripgrep` (`496a9db8af`) | 62 | 3.80 s / 1,967 MiB | 3.70 s / **1,309 MiB (-33%)** | 3.93 s / **938 MiB (-52%)** | **1.39 s (2.7x)** | 38 / 38 |
| `sharkdp/hyperfine` (`c516152498`) | 135 | 5.81 s / 3,028 MiB | 6.72 s / **1,363 MiB (-55%)** | 7.51 s / **902 MiB (-70%)** | **1.21 s (4.8x)** | 60 / 60 |
| `ajeetdsouza/zoxide` (`155acd3c83`) | 101 | 3.50 s / 1,863 MiB | 3.74 s / **1,409 MiB (-24%)** | 5.00 s / **1,045 MiB (-44%)** | **1.09 s (3.2x)** | 51 / 51 |
| `sharkdp/fd` (`5affead914`) * | 89 | 21.87 s / 2,646 MiB | 23.61 s / **1,574 MiB (-41%)** | 24.53 s / **1,655 MiB (-38%)** | 22.40 s (1.0x) * | 59 / 59 |

> **Default mode (`inc=primary`) vs. full-workspace caching:** In default mode, primary workspace crates (including every member of a virtual workspace when building the full workspace) stay incremental and uncached for ~0.3 s edit loops, while 100% of third-party dependencies hit the Hardlink CAS. For fresh Git worktrees or CI runs where you want 100% of workspace + dependency crates cached (sub-second warm cleans such as `0.23 s` on `ripgrep --release`), use `vargo build --fast-dev`, `vargo build --release`, or `CARGO_INCREMENTAL=0 vargo build`.
>
> *Why `sharkdp/fd` stays at ~22 s warm:* `fd` depends on `tikv-jemalloc-sys`, which compiles C source code inside a `build.rs` script whenever `target/` is wiped. Vargo still hits **59 / 59 (100%)** of cached Rust dependency crates and reduces cold peak RAM by **41%** (2,646 MiB → 1,574 MiB), while C `build.rs` compilation remains uncached.

### 2. Incremental 1-Line Edit Rebuild (`BurntSushi/ripgrep`, 3-Run Median)

Editing one line in `crates/core/main.rs` on an already-warm `target/` directory (**3-run median**):

| Edit-Rebuild Mode | Rebuild Time | Peak RAM | Notes |
|---|---:|---:|---|
| Vanilla `cargo build` (incremental) | **0.30 s** | 399 MiB | Baseline Cargo incremental compile |
| `vargo build` (default, `inc=primary`) | **0.32 s** | **369 MiB** | Primary crates stay incremental; third-party deps hit Hardlink CAS |
| `vargo build --strict` (`inc=on`) | **0.34 s** | 425 MiB | Project flags and `-C incremental` preserved verbatim across all workspace crates |
| `vargo build --fast-dev` (`inc=off`) | 1.03 s | 450 MiB | 100% CAS-cached (workspace + deps) for CI / fresh worktrees |

### 3. Multi-Worktree Disk Dedup & `cargo bench` Highlights

Additional measured highlights on `BurntSushi/ripgrep` (62 packages) and a 16-crate multi-layer benchmark workspace:

| Workload | Baseline (Vanilla Cargo) | With Vargo Approach | Improvement |
|---|---:|---:|---:|
| `ripgrep` 3x simultaneous debug targets (disk) | 1,100 MiB logical | **358 MiB physical** | **67.5% disk saved** |
| `ripgrep` warm clean `--release` (`rm -rf target`) | 5.77 s | **0.23 s** | **25.0x faster** |
| 16-crate `cargo bench` (`opt-level=3`, warm clean) | 885 ms | **44 ms** | **20.1x faster** |
| 16-crate `cargo bench --no-run` (warm clean) | 784 ms | **34 ms** | **23.1x faster** |
| 16-crate 3x simultaneous targets (disk) | 187.4 MB logical | **27.5 MB physical** | **85.4% disk saved** |
| 16-crate RAM Guard (`VARGO_MAX_JOBS=2`) | 967 MB peak | **313 MB peak** | **67.6% less RAM** |

Reproduce the benchmark suites locally (supports `--runs N` for median timing):

```bash
python3 bench/bench_multi_repo.py --runs 3
python3 bench/run_bench.py
python3 bench/bench_real_repo.py
```

---

## Choosing Between Vargo, kache, and sccache

- **Use Vargo** when you want a **single zero-daemon binary** that combines verified hardlink caching with automatic cold-build RAM/debuginfo tuning, auto fast-linker wiring (`wild`/`mold`/`lld`), live RAM Guard, and diff-aware `--changed` testing—100% local with zero background service or network calls.
- **Use kache** when you want local CoW/hardlink caching with optional S3/GCS/OCI remote storage, C/C++/CUDA support, and a background daemon.
- **Use sccache** when your team needs a mature multi-language **shared remote cache** (S3, GCS, Azure Blob, Redis, GitHub Actions) or distributed compilation.

## Comparison with Existing Tools

| Capability | Vargo | kache (`v2.6`) | sccache (`v0.23`) | cargo-sweep (`v0.8`) |
|---|:-:|:-:|:-:|:-:|
| Zero-copy hardlink / CoW cache | **Yes** (hardlink) | Yes (CoW/hardlink) | No (copy) | No |
| Memory-aware pacing / RAM Guard | **Yes** | Yes (pressure scheduler) | No | No |
| Cold-build RAM & debug tuning | **Yes** | No | No | No |
| Auto fast linker (`wild`/`mold`/`lld`) | **Yes** | No | No | No |
| Cargo pipelining streaming | **Yes** | Yes | Yes (`.rmeta`) | N/A |
| Diff-aware testing (`--changed`) | **Yes** | No | No | No |
| Budget-based disk GC | **Yes** (LRU) | Yes (budget GC) | Yes (LRU cap) | Yes (`--maxsize` / `--time`) |
| Shared remote cache (S3 / GCS) | No (local-only) | Yes (optional) | Yes | No |
| Single binary, zero daemon | **Yes** | Optional (v2 daemon default) | No (daemon) | Yes |

---

## Build Modes

Vargo never modifies `Cargo.toml` or `Cargo.lock`. Choose the profile behavior per invocation:

| Mode | Command | Concurrency | Debug Info & Incremental | Linker & Cache |
|---|---|---|---|---|
| **Default** | `vargo build` | Smart cap (`min(6, RAM slots)`) | `line-tables-only`, primary crates incremental (`inc=primary`) | Auto fast linker + Hardlink CAS (third-party deps) |
| **Fast Dev** | `vargo build --fast-dev` | Tight cap (`min(4, RAM slots)`) | `debuginfo=0`, `inc=off` (lowest RAM & disk) | Auto fast linker + 100% Hardlink CAS (workspace + deps) |
| **Strict** | `vargo build --strict` | Live RAM Guard only | Project default & `-C incremental` verbatim across all crates (`inc=on`) | Auto fast linker + Hardlink CAS (when incremental off) |
| **Release / Bench** | `vargo build --release` / `vargo bench` | Live RAM Guard only | Project release profile untouched (`inc=off`; `--strict` preserves explicit release incremental) | Auto fast linker + 100% Hardlink CAS |
| **Bypass** | `VARGO_DISABLE=1 vargo build` | Vanilla Cargo | Vanilla Cargo | Disabled (instant kill switch) |

Pass `--no-fast-linker` to keep your default system linker, `-j N` to override Cargo's concurrency explicitly, or `+toolchain` (for example `vargo +nightly build`) to select a rustup toolchain. Vargo honors the `CARGO` environment variable and automatically preserves project `rustflags` configured in `.cargo/config.toml`.

---

## Installation & Quickstart

### Install

```bash
# Instant prebuilt binary via cargo-binstall
cargo binstall vargo

# Or compile from crates.io
cargo install vargo

# Or build from source
git clone https://github.com/hawfinchtechnologies/vargo.git
cd vargo
cargo install --path .
```

### Platform Support

| Platform | Architectures | Status |
|---|---|---|
| **Linux** | `x86_64`, `aarch64` | **CI Verified** (full test suite, ELF64 hardening & multi-repo benchmarks) |
| **macOS** | `arm64`, `x86_64` | **CI Verified** (full test suite & stripped release build on `macos-15`) |
| **Windows** | `x86_64` | **CI Verified** (full test suite & PE32+ hardening on `windows-2022`) |

Prebuilt release archive targets for Linux, macOS, and Windows are configured in CI.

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
    VARGO_RAM_PER_JOB_MB: "768"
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
| `VARGO_RAM_PER_JOB_MB` | `768` | Estimated memory budget (MiB) per concurrent compiler job |
| `VARGO_MAX_JOBS` | Host CPU count (clamped `1..=32`) | Upper ceiling on concurrent RAM Guard slots |
| `VARGO_VERBOSE` | Unset | Set to `1` for detailed cache store/restore diagnostics and fail-open warnings |
| `VARGO_DISABLE` | Unset | Set to `1` to bypass Vargo and invoke vanilla `cargo` directly |
| `CARGO` | `cargo` on `PATH` | Custom Cargo binary path honored by Vargo |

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
