# Security & Privacy

Vargo is built for local-first developer and CI workstations where build integrity and credential isolation matter.

## Cryptographic content integrity

Every artifact stored in the local cache is keyed and verified by cryptographic digest:

- Before restoring any cached file into `target/`, Vargo verifies both file size and content digest against the expected hash.
- If a cached file is missing, truncated, or modified on disk, Vargo fails closed: it rejects the entry, removes the corrupted file, and compiles the crate cleanly with `rustc`.

## Strict path confinement

Vargo validates every artifact name and destination path before writing to disk:

- Artifact names must be single path components with no directory separators, `..` traversal segments, or NUL bytes.
- Restore targets must resolve inside the compiler's `--out-dir`.
- Symbolic links are rejected for cache directories, manifests, depfiles, and restore targets (`E3002` / `E5001`).

## Private cache permissions and multi-user threat boundary

On POSIX systems (Linux and macOS):

- Cache directories and subdirectories are created with owner-only `0700` permissions.
- Cache metadata, manifests, and slot lock files are created with owner-only `0600` permissions.
- Cached artifact blobs are stored read-only (`0444`) and restored via atomic hardlink-and-rename so concurrent readers never observe partial files. Because hardlinks share inodes, the linked files in `target/` also inherit `0444` permissions (harmless for Cargo, which unlinks before rewriting). This protects against accidental in-place edits, though not against tools that explicitly `chmod` a file before modifying it; digest verification on restore catches any tampering and fails closed.
- If an existing cache directory is group- or world-readable/writable (`mode & 0o077 != 0`), Vargo refuses to use it (`E5001`) to protect against cross-user cache poisoning on shared build hosts.

**Threat boundary**: The `0700` cache directory isolates your artifacts from other local users on multi-user machines. Processes running under your own OS user account share access to your home directory and workspace `target/`; Vargo verifies content digests before every restore and fails closed on any tamper or path-confinement violation, while failing open (falling back to vanilla compilation with a warning) on non-security I/O errors such as a read-only disk.

## Environment secret isolation

Developer shells and CI runners frequently hold sensitive credentials (`AWS_SECRET_ACCESS_KEY`, `GITHUB_TOKEN`, API keys, and tokens).

- Vargo reads only an explicit allowlist of non-secret Cargo package metadata variables when computing cache keys.
- Host environment variables and secret values are never written to cache manifests, metadata files, or terminal diagnostics.
- Child processes (`cargo`, `rustc`, `git`) are spawned exclusively via direct argument vectors with zero shell interpolation.

## Zero telemetry and local-only execution

- Vargo runs 100% locally on your machine.
- It opens no listening ports, spawns no background daemon, and makes zero outbound network requests.
- No usage metrics, source code, or file paths are ever transmitted anywhere.

## Complete user-controlled deletion

You can permanently erase all cached build artifacts, manifests, lock files, and metadata at any time:

```bash
vargo gc --all
```

To report a security vulnerability privately, email **oss@hawfinch.in**. See [SECURITY.md](https://github.com/hawfinch-tech/vargo/blob/main/SECURITY.md) for response SLAs.
