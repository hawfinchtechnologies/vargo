# Vargo

Vargo is a drop-in build accelerator for Cargo workspaces that cuts memory spikes, eliminates duplicate build directories, and speeds up both cold and clean rebuilds.

## Key capabilities

- **Lower cold-build memory**: Caps concurrent compiler jobs dynamically based on available system memory to prevent out-of-memory crashes on laptops and CI runners.
- **Instant clean rebuilds**: Restores previously compiled crates from a shared local artifact cache using zero-copy hardlinks.
- **Smaller disk footprint**: Shares identical build outputs across branches and Git worktrees without copying bytes on disk.
- **Faster linking automatically**: Detects and enables the fastest installed system linker (`wild`, `mold`, `lld`, or `gold`) with safe automatic fallback.
- **Local and private by default**: Runs 100% on your machine with no background daemon, no account, and no telemetry.

## Quick example

```bash
vargo build
vargo build --fast-dev
vargo test
vargo bench
vargo stats
vargo gc --max-gb 10
```

## Supported platforms

- Linux (`x86_64`, `aarch64`)
- macOS (`arm64`, `x86_64`)
- Windows (`x86_64`)

Next: [Install Vargo](getting-started/install.md)
