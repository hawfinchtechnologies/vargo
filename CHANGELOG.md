# Changelog

All notable user-facing changes to Vargo are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Vargo adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2027-01-01

### Added
- Drop-in Cargo CLI commands: `vargo build`, `vargo check`, `vargo test`, `vargo run`, and `vargo bench`.
- Local content-addressed artifact cache with zero-copy hardlink restore across branches and Git worktrees, with automatic copy fallback across filesystems.
- Live compiler diagnostic streaming during cold builds to preserve Cargo pipelined compilation.
- Sound cache keying that tracks compiler version, flags, external dependencies, workspace sources, `OUT_DIR` outputs, and compiler depfiles (`include_bytes!`, `include_str!`).
- Live RAM Guard concurrency throttling across Linux, macOS, and Windows with deadlock-free slot 0 progress and tunable `VARGO_RAM_RESERVE_MB`, `VARGO_RAM_PER_JOB_MB`, and `VARGO_MAX_JOBS` controls.
- Cold-build optimization defaults with `--fast-dev` (minimal debug symbols, tighter job cap) and `--strict` (preserves project profile flags unchanged).
- Automatic fast-linker detection (`wild`, `mold`, `ld.lld`, `ld.gold`) with `--no-fast-linker` opt-out and automatic fallback to the system linker.
- Diff-aware workspace testing via `vargo test --changed`.
- Inode-aware disk usage reporting (`vargo stats`), LRU budget garbage collection (`vargo gc --max-gb N`), and complete cache deletion (`vargo gc --all`).
- Environment diagnostics (`vargo doctor`), configuration snippet generator (`vargo init`), and instant bypass kill switch (`VARGO_DISABLE=1`).
- Complete user documentation covering installation, quickstart, RAM Guard tuning, worktree sharing, CLI reference, error codes (`E1001`–`E5999`), troubleshooting, and security.

### Security
- Cryptographic content integrity verification on every cache restore, failing closed and recompiling cleanly if any cached file is missing or modified.
- Strict output path confinement and symlink rejection to prevent cache manifests from writing outside the target output directory.
- Owner-only cache directory permissions (`0700` directories, `0600` metadata) on POSIX systems with automatic rejection of group- or world-writable cache directories.
- Strict environment variable allowlisting so host credentials and tokens never enter cache keys, metadata, or diagnostic output.
- Direct argument-vector process spawning with zero shell interpolation.
- 100% local on-device execution with zero network calls and zero telemetry.
