# Worktrees & Cache Management

Developing across multiple Git branches or concurrent worktrees normally creates separate multi-gigabyte `target/` directories. Vargo shares compiled outputs automatically through its local artifact cache.

## Sharing cache across Git worktrees

All workspaces on your machine share the same default cache directory:

- **Linux / macOS**: `$VARGO_CAS_DIR`, or `$XDG_CACHE_HOME/vargo`, or `~/.cache/vargo`
- **Windows**: `%VARGO_CAS_DIR%`, or `%LOCALAPPDATA%\vargo\cache`

When you create a second Git worktree and build it with Vargo:

```bash
git worktree add ../my-app-feature feature/login
cd ../my-app-feature
vargo build
```

Shared third-party crates and matching workspace artifacts restore into the new worktree's `target/` directory as read-only (`0444`) hardlinks pointing to the same underlying disk blocks.

### Read-only hardlinks and post-processing tools

Because restored and freshly cached files in `target/` share inodes with cached blobs, marking cached blobs read-only (`0444` on POSIX) also makes the matching hardlinked files in `target/` read-only. Normal Cargo builds are unaffected because Cargo unlinks artifacts before recreating them. Running in-place binary modifiers such as `strip`, `patchelf`, or `objcopy` directly on a hardlinked artifact is blocked by the OS rather than silently mutating the shared cache. Note that `0444` protects against accidental edits, not tools that explicitly `chmod` the file first—if a tool forces an in-place edit, Vargo catches the mismatch on the next restore, purges the blob, and rebuilds. Copy the binary to a staging path (or unlink and rewrite it) before running in-place post-processing.

### Embedded debug paths across worktrees

To maximize cache hits across different Git worktree paths, Vargo normalizes workspace output paths when computing cache keys. As a result, panic locations and DWARF debug info embedded inside a restored artifact may still point to the absolute source path of the worktree that originally compiled it.

If you want consistent relative source paths across all worktrees, add `--remap-path-prefix` in your workspace `.cargo/config.toml` (or `-Ztrim-paths` on nightly toolchains):

```toml
[build]
rustflags = ["--remap-path-prefix", "/path/to/worktrees=/workspace"]
```

### Keep cache and workspaces on the same filesystem

Hardlinks require the cache directory and your workspace `target/` directories to reside on the same filesystem volume. If they are on different mounts, Vargo falls back to copying files automatically.

To point Vargo at a cache directory on the same drive as your repositories:

```bash
export VARGO_CAS_DIR=/mnt/work/.vargo-cache
```

Or pass `--cas` for a single invocation:

```bash
vargo build --cas /mnt/work/.vargo-cache
```

## Measuring disk savings with `vargo stats`

`vargo stats` walks the given directories and counts unique file inodes so you can see how much physical disk space hardlinks are saving.

Inspect the default cache directory alone:

```bash
vargo stats
```

Inspect the cache together with multiple worktree `target/` directories:

```bash
vargo stats ~/.cache/vargo ~/repo-a/target ~/repo-b/target ~/repo-c/target
```

Example output:

```text
logical_bytes=1153892352 physical_bytes=375341056 saved_pct=67.5 files=1428 unique_inodes=489
```

- `logical_bytes`: total apparent file size if every file were stored independently.
- `physical_bytes`: actual disk bytes consumed across unique inodes.
- `saved_pct`: percentage of disk space avoided through hardlink deduplication.
- `files` / `unique_inodes`: total file entries vs. distinct physical files.

## Trimming the cache with `vargo gc`

### Least-recently-used budget cleanup

Evict the least-recently-used cache entries and any unreferenced blobs until the cache fits within your target size in gigabytes:

```bash
vargo gc --max-gb 10
```

If `--max-gb` is omitted, Vargo defaults to a `10` GB budget. Example output:

```text
entries_removed=42 blobs_removed=118 bytes_freed=1482910720 remaining_bytes=9812402176
```

Existing hardlinks already restored into active `target/` directories remain valid after cache eviction because the OS keeps the underlying data blocks alive until the last link is removed.

### Complete cache reset

To permanently delete all cached artifacts, manifests, lock files, and cache metadata:

```bash
vargo gc --all
```

This leaves your project source files and existing `target/` directories untouched.
