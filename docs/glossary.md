# Glossary

## Artifact cache

A local content-addressed directory that stores compiled crate outputs once and links them into any workspace needing the same build unit.

## Cold build

A build executed when no matching artifacts exist in the local cache yet.

## Content key

A cryptographic digest computed from the compiler version, normalized flags, linked dependencies, source files, generated `OUT_DIR` files, and allowlisted Cargo variables to uniquely identify a build unit.

## Depfile (`.d`)

A dependency list emitted by the compiler recording extra files referenced during compilation, such as files loaded via `include_bytes!` or `include_str!`.

## Fast-dev mode

An optional build mode (`--fast-dev`) that omits heavy debug symbols and tightens concurrency for lower memory usage and faster cold development builds.

## Hardlink restore

Restoring a cached build file into a project's `target/` folder by creating a filesystem link to the existing data blocks rather than copying the file.

## Kill switch (`VARGO_DISABLE=1`)

An environment variable that bypasses Vargo completely and forwards commands directly to vanilla Cargo.

## RAM Guard

Vargo's live memory controller that checks available system memory before starting each compiler job and throttles concurrency to prevent out-of-memory failures.

## Strict mode

An optional build mode (`--strict`) that preserves your workspace's default debuginfo, concurrency, and incremental settings while keeping artifact caching, RAM Guard, and fast-linker detection active.

## Warm clean rebuild

Building a workspace after deleting its `target/` directory while the shared artifact cache is already populated.
