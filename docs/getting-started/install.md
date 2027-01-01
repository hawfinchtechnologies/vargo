# Installation

Vargo ships as a single standalone command-line binary with no background daemon.

## Requirements

- An installed Cargo and Rust toolchain on your `PATH`.
- Linux, macOS, or Windows (64-bit).

## Install from crates.io

```bash
cargo install vargo
```

## Install a prebuilt binary

Download the latest release archive for your platform from GitHub Releases, extract `vargo`, and place it in a directory on your `PATH`.

## Verify your installation

Run the built-in environment check:

```bash
vargo doctor
```

Expected output confirms your detected linker, available system memory budget, and local cache hardlink support.
