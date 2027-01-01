# Changelog

All notable user-facing changes to Vargo are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Vargo adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2027-01-01

### Added
- Drop-in Cargo CLI commands: `vargo [+toolchain] build`, `check`, `test`, `run`, and `bench`, honoring the `CARGO` environment variable and `--profile` selections.
- Local content-addressed artifact cache with read-only (`0444`) zero-copy hardlink restore (atomic link-and-rename) across branches and Git worktrees, with automatic copy fallback across filesystems.
- Live compiler diagnostic streaming during cold builds to preserve Cargo pipelined compilation, with bounded replay safeguards so oversized diagnostics are never truncated on cache hits.
- Sound cache keying that tracks compiler version, flags, external dependencies, workspace sources, `OUT_DIR` outputs, compiler depfiles (`include_bytes!`, `include_str!`), and bounded `cargo:rustc-env=` (`# env-dep:`) variant keys (up to 8 variants per base key with automatic oldest-variant eviction and orphan index cleanup during `vargo gc`), while passing native `-l` link targets through to `rustc`.
- Automatic project `rustflags` preservation across `.cargo/config[.toml]` (tables, dotted keys, inline tables), `CARGO_BUILD_RUSTFLAGS`, `CARGO_TARGET_*_RUSTFLAGS`, and `--config` CLI arguments, plus existing `RUSTC_WRAPPER` conflict detection and `--manifest-path`-aware config and toolchain resolution.
- Fail-open fallback to vanilla compilation on non-security cache I/O errors, paired with `VARGO_VERBOSE=1` diagnostics.
- Live RAM Guard concurrency throttling across Linux, macOS, and Windows with deadlock-free slot 0 progress and tunable `VARGO_RAM_RESERVE_MB`, `VARGO_RAM_PER_JOB_MB`, and `VARGO_MAX_JOBS` controls.
- Cold-build optimization defaults with primary-crate incremental preservation (`inc=primary`, keeping primary workspace crates incremental for ~0.3 s edit loops while caching third-party dependencies), `--fast-dev` (minimal debug symbols, tighter job cap, `inc=off` for 100% workspace + dependency CAS coverage in CI and fresh worktrees), and `--strict` (preserves project profile flags and Cargo `-C incremental` verbatim across both primary and non-primary workspace crates, including `--release --strict`).
- Automatic fast-linker detection (`wild`, `mold`, `ld.lld`, `ld.gold`) with `--no-fast-linker` opt-out and automatic fallback to the system linker.
- Diff-aware workspace testing via `vargo test --changed` (inserting `-p` arguments cleanly before `--`).
- Inode-aware disk usage reporting (`vargo stats`), LRU budget garbage collection (`vargo gc --max-gb N`), and complete cache deletion (`vargo gc --all`).
- Environment diagnostics (`vargo doctor`), configuration snippet generator (`vargo init`), and instant bypass kill switch (`VARGO_DISABLE=1`).
- Complete user documentation covering installation, quickstart, RAM Guard tuning, worktree sharing, CLI reference, error codes (`E1001`–`E5999`), troubleshooting, and security.

### Known limitations
- Read-only (`0444`) cache blob permissions also apply to the matching hardlinked `target/` artifact because they share an inode (harmless for Cargo, which unlinks before rewriting; copy or unlink before running in-place tools like `strip`).
- Crates whose `cargo:rustc-env=` value is unique on every build (for example, a wall-clock timestamp) will naturally miss the cache on each new value, while recurring values hit their cached variants.

### Security
- Cryptographic content integrity verification on every cache restore, failing closed and recompiling cleanly if any cached file is missing or modified.
- Strict output path confinement and symlink rejection to prevent cache manifests from writing outside the target output directory.
- Owner-only cache directory permissions (`0700` directories, `0600` metadata) on POSIX systems with automatic rejection of group- or world-writable cache directories.
- Strict environment variable allowlisting so host credentials and tokens never enter cache keys, metadata, or diagnostic output.
- Direct argument-vector process spawning with zero shell interpolation.
- 100% local on-device execution with zero network calls and zero telemetry.
