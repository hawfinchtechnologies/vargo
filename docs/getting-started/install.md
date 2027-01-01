# Installation

Vargo ships as a single standalone command-line binary with no background service or daemon to start.

## Prerequisites

- An installed Cargo and Rust toolchain (`cargo` and `rustc` on `PATH`).
- 64-bit Linux (`x86_64`, `aarch64`), macOS (`arm64`, `x86_64`), or Windows (`x86_64`) — verified across all three operating systems in CI.
- Optional: a fast linker (`wild`, `mold`, `ld.lld`, or `ld.gold`) on `PATH` for faster link steps.

## Install with Cargo

Install a prebuilt release binary in seconds with `cargo-binstall`, or compile from source via `crates.io`:

```bash
cargo binstall vargo
# or
cargo install vargo
```

## Install from prebuilt release archives

1. Download the release archive matching your OS and architecture:
   - Linux: `vargo-x86_64-unknown-linux-gnu.tar.gz` or `vargo-aarch64-unknown-linux-gnu.tar.gz`
   - macOS: `vargo-aarch64-apple-darwin.tar.gz` or `vargo-x86_64-apple-darwin.tar.gz`
   - Windows: `vargo-x86_64-pc-windows-msvc.zip`
2. Extract the `vargo` (or `vargo.exe`) binary.
3. Move it to a directory on your `PATH` (for example `~/.local/bin` on Linux/macOS or `%USERPROFILE%\.cargo\bin` on Windows).

## Verify your installation

Confirm the binary version:

```bash
vargo --version
```

Run the built-in environment check:

```bash
vargo doctor
```

`vargo doctor` prints your cache directory path, owner-only permission check, hardlink support status, detected system memory and RAM Guard slot count, active linker, and installed `cargo` / `rustc` versions.

## Optional: enable Vargo globally for Cargo

To print ready-to-use snippets for `.cargo/config.toml` or your shell profile, run:

```bash
vargo init
```

This displays configuration for setting `rustc-wrapper = "vargo"` as well as the `VARGO_DISABLE=1` bypass command.

Next: [Quickstart](quickstart.md)
