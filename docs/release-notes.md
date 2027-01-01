# Release Notes

## v0.1.0 (2027-01-01)

Initial public release of Vargo—a standalone, drop-in build accelerator for Cargo workspaces.

### Highlights

- **Drop-in Cargo commands**: Run `vargo build`, `vargo check`, `vargo test`, `vargo run`, and `vargo bench` with zero changes to `Cargo.toml` or `Cargo.lock`.
- **Live RAM Guard**: Dynamically caps concurrent compiler and build-script jobs based on live available system memory across Linux, macOS, and Windows, with deadlock-free slot 0 progress.
- **Zero-copy hardlink artifact cache**: Restores unchanged crates across clean builds, branches, and Git worktrees via hardlinks, reducing 3x worktree physical disk usage by up to 68% and turning clean rebuilds into sub-second restores.
- **Cold-build optimization**: Cuts cold debug peak RAM by ~40% by default and ~62% with `--fast-dev`, while `--strict` keeps project compiler flags untouched.
- **Automatic fast linker**: Auto-detects `wild`, `mold`, `ld.lld`, and `ld.gold` with `--no-fast-linker` opt-out and automatic system fallback.
- **Diff-aware testing**: `vargo test --changed` runs tests only for workspace crates affected by uncommitted Git changes.
- **Disk stats and garbage collection**: `vargo stats` reports exact unique-inode disk savings; `vargo gc --max-gb N` trims oldest entries to budget; `vargo gc --all` wipes the cache cleanly.
- **Diagnostics and instant bypass**: `vargo doctor`, `vargo init`, and `VARGO_DISABLE=1`.

### Security

- Cryptographic content verification on every cache restore with fail-closed recompile fallback.
- Path confinement and symlink rejection (`E3002` / `E5001`).
- Owner-only POSIX permissions (`0700` directories, `0600` metadata).
- Strict non-secret environment variable allowlisting and direct argument-vector process spawning.
- 100% local execution with zero network calls and zero telemetry.
