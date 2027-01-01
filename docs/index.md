# Vargo

Vargo is a drop-in build accelerator for Cargo workspaces that cuts cold-build memory spikes, eliminates duplicate `target/` directories across branches and worktrees, and speeds up clean rebuilds.

It ships as a single standalone binary with no background daemon, no account, and zero telemetry.

## Key capabilities

- **Live RAM Guard**: Probes available system memory before starting compiler jobs and paces concurrency dynamically to prevent out-of-memory kills on laptops and CI runners.
- **Zero-copy hardlink cache**: Stores compiled crate artifacts once in a shared local cache and restores them into `target/` via hardlinks, avoiding duplicate disk blocks.
- **Cold-build tuning**: Applies smart job caps and lean debug defaults out of the box, with `--fast-dev` for minimal memory and `--strict` to keep project flags unchanged.
- **Automatic fast linker**: Detects and enables `wild`, `mold`, `ld.lld`, or `ld.gold` automatically when available on `PATH`, falling back cleanly to the system linker.
- **Diff-aware testing**: Runs `vargo test --changed` to test only workspace crates affected by uncommitted Git changes.
- **Local and private**: Runs 100% on your machine with owner-only cache permissions, cryptographic integrity checks, and instant bypass via `VARGO_DISABLE=1`.

## Benchmark highlights

Measured on `BurntSushi/ripgrep` (62 crates) compared against vanilla Cargo:

| Workload | Vanilla Cargo | Vargo (Default) | Vargo (`--fast-dev`) |
|---|---:|---:|---:|
| Cold debug peak RAM | 2,083 MiB | 1,252 MiB (-40%) | 800 MiB (-62%) |
| Cold debug `target/` size | 383 MiB | 191 MiB (-50%) | 171 MiB (-55%) |
| Cold debug build time | 3.80 s | 3.22 s (-15%) | 3.12 s (-18%) |
| Warm clean rebuild (`rm -rf target`) | 4.26 s | 0.25 s (17x faster) | — |
| 3x worktree physical disk usage | 1,100 MiB | 358 MiB (-68%) | — |

## Quick example

```bash
vargo doctor
vargo build
vargo build --fast-dev
vargo test --changed
vargo stats
vargo gc --max-gb 10
```

## Supported platforms

- Linux (`x86_64`, `aarch64`)
- macOS (`arm64`, `x86_64`)
- Windows (`x86_64`)

## Where to go next

- [Installation](getting-started/install.md) — install Vargo on Linux, macOS, or Windows.
- [Quickstart](getting-started/quickstart.md) — run your first accelerated build and verify cache hits.
- [RAM Guard & Build Modes](guides/ram-guard.md) — tune memory limits for laptops and CI runners.
- [CLI Reference](reference/cli.md) — complete list of commands, flags, and environment variables.
