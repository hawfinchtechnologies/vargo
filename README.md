# Vargo

Vargo is a drop-in build accelerator for Cargo workspaces that cuts cold-build memory spikes, eliminates duplicate `target/` directories across branches and worktrees, and turns clean rebuilds into near-instant hardlink restores.

Vargo ships as a single standalone binary with no background daemon, no account, and zero telemetry.

## Key Features

- **Live RAM Guard**: Probes available system memory before launching compiler jobs and paces concurrency dynamically to prevent out-of-memory kills on laptops and CI runners.
- **Zero-Copy Hardlink Artifact Cache**: Stores compiled crates once in a shared local cache and restores them into `target/` via hardlinks, saving disk space across branches and Git worktrees.
- **Cold-Build Tuning**: Applies smart concurrency caps and lean debug defaults out of the box, with `--fast-dev` for minimal memory and `--strict` to leave project flags untouched.
- **Automatic Fast Linker**: Detects and wires `wild`, `mold`, `ld.lld`, or `ld.gold` automatically when installed, falling back cleanly to the system linker.
- **Diff-Aware Testing**: Run `vargo test --changed` to test only workspace crates affected by your uncommitted Git changes.
- **Fail-Closed Integrity & Privacy**: Verifies every cached artifact before restore, enforces owner-only cache permissions, isolates host environment secrets, and runs 100% locally.

## Benchmark Highlights

Measured on `BurntSushi/ripgrep` (62 crates) against vanilla Cargo:

| Metric | Vanilla Cargo | Vargo (Default) | Vargo (`--fast-dev`) |
|---|---:|---:|---:|
| Cold debug peak RAM | 2,083 MiB | 1,252 MiB (-40%) | 800 MiB (-62%) |
| Cold debug `target/` size | 383 MiB | 191 MiB (-50%) | 171 MiB (-55%) |
| Cold debug build time | 3.80 s | 3.22 s (-15%) | 3.12 s (-18%) |
| Warm clean rebuild (`rm -rf target`) | 4.26 s | 0.25 s (17x faster) | — |
| 3x worktree physical disk usage | 1,100 MiB | 358 MiB (-68%) | — |

## Quickstart

Install Vargo:

```bash
cargo install vargo
```

Verify your environment:

```bash
vargo doctor
```

Run Cargo commands through Vargo:

```bash
vargo build
vargo build --fast-dev
vargo test --changed
vargo bench
```

Inspect disk savings or trim the cache:

```bash
vargo stats
vargo gc --max-gb 10
```

Bypass Vargo at any time without changing your project:

```bash
VARGO_DISABLE=1 vargo build
```

## Supported Platforms

- **Linux**: `x86_64`, `aarch64`
- **macOS**: `arm64`, `x86_64`
- **Windows**: `x86_64`

## Documentation

- [Overview](docs/index.md)
- [Installation](docs/getting-started/install.md)
- [Quickstart](docs/getting-started/quickstart.md)
- [RAM Guard & Build Modes](docs/guides/ram-guard.md)
- [Worktrees & Cache Management](docs/guides/worktrees-and-cache.md)
- [How Caching Works](docs/concepts/how-caching-works.md)
- [CLI Reference](docs/reference/cli.md)
- [Error Reference](docs/reference/errors.md)
- [Troubleshooting](docs/troubleshooting.md)
- [Security & Privacy](docs/security.md)
- [Release Notes](docs/release-notes.md)

## Security & License

- Security reports: see [SECURITY.md](SECURITY.md) (`oss@hawfinch.in`).
- Licensed under the [Apache License, Version 2.0](LICENSE). Copyright 2027 Hawfinch Technologies.
