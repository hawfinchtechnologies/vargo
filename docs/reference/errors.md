# Error Reference

Vargo reports user-facing failures with stable error codes in the `E1001`–`E5999` range. Error messages never print host environment secrets or internal stack traces.

## Error code ranges

| Range | Category |
|---|---|
| `E1000`–`E1999` | CLI argument validation |
| `E2000`–`E2999` | External tool execution (`cargo`, `rustc`, `git`) |
| `E3000`–`E3999` | Cache integrity and path safety |
| `E4000`–`E4999` | Cache storage, manifest, and metadata I/O |
| `E5000`–`E5999` | Filesystem permissions and cache directory policy |

## Detailed error codes

### `E1001` — Invalid CLI arguments

- **When it happens**: An unknown command or flag was supplied, a required value after `--cas` or `--max-gb` is missing, `--max-gb` is negative or not a finite number, or an argument contains an invalid NUL byte.
- **Exit code**: `2`
- **How to fix**: Run `vargo --help` to check supported commands and flags, and verify numeric values passed to `--max-gb`.

### `E2001` — Failed to invoke Cargo, compiler, or Git

- **When it happens**: `cargo`, `rustc`, or `git` (for `vargo test --changed`) could not be spawned or returned an unexpected failure.
- **Exit code**: `1`
- **How to fix**: Run `vargo doctor` to verify `cargo` and `rustc` are on `PATH`. For `vargo test --changed`, confirm you are inside a valid Git repository with `git` installed.

### `E3001` — Cache integrity or dependency verification mismatch

- **When it happens**: A cached artifact blob is missing, has an unexpected size, fails cryptographic digest verification, or a tracked extra dependency changed on disk.
- **Behavior**: Vargo fails closed automatically—it discards the invalid cache entry and recompiles the crate cleanly with `rustc`.
- **How to fix**: No manual action is normally required. If `E3001` repeats frequently, check disk health or run `vargo gc --all` to reset the cache.

### `E3002` — Unsafe cache path or symlink rejected

- **When it happens**: A cache manifest, depfile, or restore target is a symbolic link, uses an invalid content digest format, contains path traversal components (`..`, path separators), or resolves outside the compiler's `--out-dir`.
- **Behavior**: Restore is blocked immediately and no file is written outside `--out-dir`.
- **How to fix**: Treat repeated `E3002` errors as a sign of a corrupted or tampered cache directory. Clear the cache with `vargo gc --all` and inspect ownership of your cache directory.

### `E4001` — Cache storage or metadata I/O error

- **When it happens**: Vargo could not read, write, or parse a cache manifest, depfile, or local metadata index (for example, disk full, read-only filesystem, or a manifest exceeding the 8 MB limit / depfile exceeding the 16 MB limit).
- **How to fix**: Check free disk space, verify write permissions on your cache directory (`vargo doctor`), or clear stale data with `vargo gc --max-gb 5`.

### `E5001` — Unsafe cache directory permissions or symlink path

- **When it happens**: The cache directory path is a symbolic link, is not a directory, cannot be created, or has group/world permissions (`mode & 0o077 != 0`) on POSIX systems.
- **Exit code**: `1`
- **How to fix**: Ensure your cache directory is a real directory owned by your user with `0700` permissions:

```bash
chmod 700 ~/.cache/vargo
```

Or choose a fresh private directory via `VARGO_CAS_DIR` / `--cas`.
