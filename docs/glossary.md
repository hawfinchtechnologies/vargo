# Glossary

## Artifact cache

A local content-addressed directory that stores compiled crate outputs once and links them into any workspace needing the same build unit.

## Cold build

A build executed when no matching artifacts exist in the local cache yet.

## Fast-dev mode

An optional build mode (`--fast-dev`) that omits heavy debug symbols and tightens concurrency for lower memory usage and faster cold development builds.

## Hardlink restore

Restoring a cached build file into a project's `target/` folder by creating a filesystem link to the existing data blocks rather than copying the file.

## RAM Guard

Vargo's live memory controller that checks available system memory before starting each compiler job and throttles concurrency to prevent out-of-memory failures.

## Warm clean rebuild

Building a workspace after deleting its `target/` directory while the shared artifact cache is already populated.
