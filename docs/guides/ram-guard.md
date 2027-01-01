# RAM Guard & Build Modes

Vargo combines live memory throttling (RAM Guard) with build-mode tuning to prevent out-of-memory kills during heavy parallel builds.

## How RAM Guard works

Before each compiler or build-script invocation starts, Vargo checks currently available system memory:

- **Linux**: reads available memory from the kernel memory report.
- **macOS**: queries free and inactive memory pages from the OS.
- **Windows**: queries available physical memory from the OS.

Vargo computes how many concurrent compiler slots fit safely inside available memory:

```text
slots = clamp((available_mb - reserve_mb) / per_job_mb, 1, max_jobs)
```

Each active compiler process holds a non-blocking OS file lock for its slot. If all allowed slots are busy, new jobs wait briefly and re-check free memory.

- **Zero-deadlock guarantee**: Slot `0` is always permitted even when available memory drops below the reserve threshold, so builds always make forward progress.
- **Crash-safe cleanup**: Slot locks are managed by the operating system kernel and are released immediately if a compiler process is interrupted or killed.

## Tuning RAM Guard with environment variables

| Variable | Default | Description |
|---|---:|---|
| `VARGO_RAM_RESERVE_MB` | `2048` | Minimum MiB of free system memory reserved for the OS and other apps. |
| `VARGO_RAM_PER_JOB_MB` | `768` | Estimated memory budget per concurrent compiler job (minimum `64`). |
| `VARGO_MAX_JOBS` | Logical CPU count | Hard upper cap on concurrent RAM Guard slots (clamped to `1..=32`). |

### Recommended presets

**8 GB laptop (prevent browser/IDE freezes):**

```bash
export VARGO_RAM_RESERVE_MB=2560
export VARGO_RAM_PER_JOB_MB=1024
export VARGO_MAX_JOBS=4
vargo build --fast-dev
```

**4 GB CI runner (avoid OOM killer):**

```bash
export VARGO_RAM_RESERVE_MB=1024
export VARGO_RAM_PER_JOB_MB=768
export VARGO_MAX_JOBS=2
vargo build
```

**32+ GB workstation (maximize throughput):**

```bash
export VARGO_RAM_RESERVE_MB=4096
export VARGO_RAM_PER_JOB_MB=768
export VARGO_MAX_JOBS=12
vargo build
```

## Build modes

Vargo offers three modes for debug commands (`build`, `check`, `test`, `run`):

| Mode | Flag | Debug info | Default job cap | Incremental | Use when |
|---|---|---|---|---|---|
| **Default** | *(none)* | `line-tables-only` | `min(6, ram_slots)` | Primary crates only (`inc=primary`) | Daily development: full incremental edit speed on active primary crates, ~40% lower cold RAM, and cached dependencies |
| **Fast-dev** | `--fast-dev` | `0` (disabled) | `min(4, ram_slots)` | Off (`inc=off`) | CI runners, clean worktrees, or lowest RAM & disk with 100% cache coverage (workspace + dependencies) |
| **Strict** | `--strict` | Project default | Project default | Verbatim (`inc=on`, all crates) | Production release qualification or full DWARF debugging where project flags and incremental stay untouched across primary and non-primary workspace crates |

### Release, custom profiles, and `.cargo/config.toml` preservation

- **Release and custom profiles**: When `--release`, `-r`, `vargo bench`, or `--profile <name>` (any non-dev profile) is passed, Vargo preserves your workspace optimization and debug settings while still applying the artifact cache, RAM Guard, allocator tuning (`MALLOC_ARENA_MAX=2`), and fast linker. Combining `--release --strict` also preserves any explicit `[profile.release] incremental = true` override verbatim.
- **Project `rustflags` preservation**: If your workspace or Cargo configuration defines `build.rustflags` or `target.<triple>.rustflags` in `.cargo/config.toml`, Vargo detects those entries and avoids setting `CARGO_ENCODED_RUSTFLAGS` so your project flags (such as `-C target-cpu=native`, custom `--cfg` flags, or linker arguments) are never silently discarded.
- **Primary crates, virtual workspaces, and CI**: In default mode (`inc=primary`), primary workspace crates (including every member of a virtual workspace when building the full workspace) stay incremental and uncached for ~0.3 s edit loops, while third-party dependencies hit the Hardlink CAS. For fresh Git worktrees or CI runs where you want 100% of workspace and dependency crates cached, use `vargo build --fast-dev`, `vargo build --release`, or `CARGO_INCREMENTAL=0 vargo build`. In `--strict` mode, Cargo's `-C incremental` is preserved verbatim across both primary and non-primary workspace crates.
- **Explicit job counts**: If you explicitly pass `-j N` or `--jobs N` to Cargo, Vargo respects your job count instead of overriding `CARGO_BUILD_JOBS`.
