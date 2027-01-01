<!-- Confidential - Internal -->
# Vargo — System Design Document (`DESIGN.md`)

- **Status**: Approved — Stage 3 Design & Security Review Passed (2027-01-01)
- **Stage 1 Baseline**: `STAGE1_REQUIREMENTS.md` v1.0 (Approved 2027-01-01)
- **Product Name**: `vargo` (`Apache-2.0`, Hawfinch Technologies, `oss@hawfinch.in`)
- **Language / Track**: Rust (zero-daemon single CLI binary; Blood POC retained in `bench/` for comparison)

---

## 1. Architecture Overview & Modular Layout

`vargo` runs in two modes from one binary: **CLI Driver** (`vargo build|check|test|run|bench|stats|gc|doctor|init`) and **Wrapper Mode** (invoked by Cargo via `RUSTC_WRAPPER`). Every source and test file is capped at **<= 350 lines**.

```
vargo/
├── Cargo.toml
├── src/
│   ├── main.rs               # Entry point: wrapper-mode dispatch vs CLI subcommands
│   ├── cli.rs                # Flag parser, kill-switch (VARGO_DISABLE=1), error codes (E1001-E5999)
│   ├── cargo_driver.rs       # Spawns cargo with RUSTC_WRAPPER, cold-opt flags, and summary metrics
│   ├── linker.rs             # Auto-detects fastest linker (wild -> mold -> ld.lld -> ld.gold)
│   ├── wrapper.rs            # RUSTC_WRAPPER interceptor + live stderr tee streaming
│   ├── doctor.rs             # Environment diagnostics (`doctor`) + config setup (`init`)
│   ├── changed.rs            # Git diff + cargo metadata transitive crate selector (`test --changed`)
│   ├── ram_guard/
│   │   ├── mod.rs            # Dynamic slot calculator + RAII RamSlotGuard
│   │   ├── mem_probe.rs      # Cross-OS free RAM probe (/proc/meminfo, sysctl/vm_stat, GlobalMemoryStatusEx)
│   │   └── lock.rs           # Cross-OS non-blocking slot locks (POSIX flock / Windows LockFileEx)
│   ├── cas/
│   │   ├── mod.rs            # CAS hit/miss orchestration + BLAKE3 restore verification
│   │   ├── key.rs            # Sound BLAKE3 key (rustc -vV, normalized args, .rs, .d, OUT_DIR, allowlisted env)
│   │   ├── depfile.rs        # Bounded Makefile `.d` parser (fuzz target)
│   │   ├── manifest.rs       # Bounded binary/text manifest codec + path confinement (fuzz target)
│   │   ├── link.rs           # Hardlink / APFS CoW clone / EXDEV fallback + 0700/0600 permissions
│   │   └── stats_gc.rs       # Inode-deduped disk stats + SQLite-backed LRU garbage collection
│   └── db/
│       ├── mod.rs            # SQLite WAL index wrapper (parameterized queries, busy_timeout)
│       └── migrations.rs     # Versioned reversible migrations (v1 up/down)
├── fuzz/                     # cargo-fuzz targets (manifest, depfile, args)
├── tests/                    # Positive, negative, security/abuse, integration suites
├── docs/                     # Public MkDocs Material product documentation
├── docs-internal/            # Confidential engineering docs (excluded from public site)
└── tools/                    # check_file_length.py, bump_version.sh, docs_disclosure_lint.py, policy_audit.py
```

---

## 2. Requirement Traceability Matrix

| ID | Design Section | Modules / Files | Verification Tests | Public Doc Page |
|---|---|---|---|---|
| **REQ-001** | §1, §3.1 | `src/main.rs`, `src/cli.rs`, `src/cargo_driver.rs` | `tests/cli_dispatch.rs`, `tests/e2e_cargo.rs` | `docs/getting-started/quickstart.md` |
| **REQ-002** | §3.2 | `src/cas/mod.rs`, `src/cas/link.rs` | `tests/cas_hardlink.rs` | `docs/concepts/how-caching-works.md` |
| **REQ-003** | §3.3 | `src/wrapper.rs` | `tests/wrapper_stream.rs` | `docs/concepts/how-caching-works.md` |
| **REQ-004** | §3.2 | `src/cas/key.rs`, `src/cas/depfile.rs` | `tests/cache_soundness.rs` | `docs/concepts/how-caching-works.md` |
| **REQ-005** | §3.2 | `src/cas/key.rs`, `src/cas/manifest.rs` | `tests/worktree_sharing.rs` | `docs/guides/worktrees-and-cache.md` |
| **REQ-006** | §3.4 | `src/ram_guard/{mod,mem_probe,lock}.rs` | `tests/ram_guard.rs` | `docs/guides/ram-guard.md` |
| **REQ-007** | §3.1 | `src/cargo_driver.rs`, `src/cli.rs` | `tests/cold_opt.rs` | `docs/guides/ram-guard.md` |
| **REQ-008** | §3.1 | `src/linker.rs`, `src/cargo_driver.rs` | `tests/linker_detect.rs` | `docs/troubleshooting.md` |
| **REQ-009** | §3.5, §4 | `src/cas/stats_gc.rs`, `src/db/mod.rs` | `tests/stats_gc.rs` | `docs/guides/worktrees-and-cache.md` |
| **REQ-010** | §3.6 | `src/doctor.rs` | `tests/doctor_init.rs` | `docs/getting-started/quickstart.md` |
| **REQ-011** | §3.6 | `src/changed.rs` | `tests/changed_filter.rs` | `docs/reference/cli.md` |
| **REQ-012** | §7 | `bench/run_bench.py`, `bench/bench_real_repo.py` | `bench/` CI check | `docs/release-notes.md` |
| **NFR-001..004** | §3.1–§3.4 | `src/cargo_driver.rs`, `src/cas/*`, `src/ram_guard/*` | `bench/bench_real_repo.py` | `docs/index.md` |
| **NFR-005..006** | §1, §5 | All `src/`, `tools/check_file_length.py` | Cross-OS CI + length audit | `docs/getting-started/install.md` |
| **SEC-001** | §3.2 | `src/cas/mod.rs`, `src/cas/key.rs` | `tests/sec_integrity.rs` | `docs/security.md` |
| **SEC-002** | §3.2 | `src/cas/manifest.rs`, `src/cas/link.rs` | `tests/sec_traversal.rs` | `docs/security.md` |
| **SEC-003** | §3.2, §4 | `src/cas/link.rs`, `src/db/mod.rs` | `tests/sec_perms.rs` | `docs/security.md` |
| **SEC-004** | §3.2 | `src/cas/key.rs`, `src/cli.rs` | `tests/sec_env_isolation.rs` | `docs/security.md` |
| **SEC-005** | §3.1, §3.3 | `src/cargo_driver.rs`, `src/wrapper.rs` | `tests/sec_argv_injection.rs` | `docs/security.md` |
| **SEC-006** | §3.2 | `src/cas/manifest.rs`, `src/cas/depfile.rs`, `fuzz/` | `tests/sec_bounds.rs` + `fuzz/` | `docs/security.md` |
| **SEC-007** | §5, §8 | `Cargo.toml`, CI pipeline, `tools/policy_audit.py` | CI audit & binary hardening | `docs/security.md` |
| **SEC-008** | §4 | `src/db/mod.rs`, `src/db/migrations.rs` | `tests/db_migrations.rs` | `docs/security.md` |
| **PRV-001..003** | §3.5, §4 | `src/cas/stats_gc.rs`, `src/cli.rs` | `tests/sec_privacy.rs` | `docs/security.md` |

---

## 3. Core Subsystem Designs

### 3.1 CLI Driver & Cold-Build Optimization (`REQ-001`, `REQ-007`, `REQ-008`)
- Kill switch: `VARGO_DISABLE=1` passes directly through to `cargo` without setting `RUSTC_WRAPPER` or flags.
- Default debug mode (`vargo build|check|test|run`): sets `CARGO_INCREMENTAL=0`, `MALLOC_ARENA_MAX=2`, smart job cap `CARGO_BUILD_JOBS=min(6, ram_slots)` (unless user passes `-j`), `-C debuginfo=line-tables-only`, and auto-detected fast linker (`wild` -> `mold` -> `ld.lld` -> `ld.gold`).
- `--fast-dev`: uses `-C debuginfo=0` and `min(4, ram_slots)` (proven -60% cold RAM, -55% disk, 18% faster cold on `ripgrep`).
- `--strict`: disables debuginfo/job overrides while keeping Hardlink CAS, RAM Guard, and linker wiring.
- Release / `bench` mode: preserves full project optimization flags; sets `MALLOC_ARENA_MAX=2`, fast linker, and RAM Guard.

### 3.2 Sound Hardlink CAS & Integrity (`REQ-002`, `REQ-004`, `REQ-005`, `SEC-001..004`, `SEC-006`)
- **Primary Key**: `BLAKE3(v2 || rustc -vV || normalized_flags || extern_hashes || src_hashes || out_dir_hashes || allowlisted_cargo_env)`.
- **Secondary `.d` Depfile Verification**: On store, `depfile.rs` parses `rustc`'s emitted `.d` file (bounded <= 16 MB) to capture every `include_bytes!`/`include_str!`/extra source file outside `src/` and records `(rel_path, blake3)` in the manifest. On hit, every listed extra file is re-hashed and verified before restoring (preventing stale hits on `include_str!`).
- **Build Scripts (`build_script_build`)**: Gated under RAM Guard (`REQ-006`) and cacheable when `--out-dir` and inputs are deterministic (with fallback passthrough if unsupported flags appear).
- **Tamper-Proof Restore (`SEC-001`)**: Every blob read from `blobs/<blake3>` is verified against its filename digest (size + BLAKE3 check) before linking into `--out-dir`; any mismatch fails closed, purges the bad blob, and compiles cleanly via `rustc`.
- **Confinement (`SEC-002`)**: Manifest artifact names must be single path components (rejecting `/`, `\`, `..`, NUL, symlinks). Target restore verifies parent is inside `--out-dir`.
- **Permissions (`SEC-003`)**: CAS directories created with mode `0700`; manifests, locks, and `index.db` created with mode `0600`.
- **Env Allowlist (`SEC-004`)**: Only explicit non-secret `CARGO_PKG_*`, `CARGO_CRATE_NAME`, `CARGO_BIN_NAME`, `CARGO_PRIMARY_PACKAGE`, and `OUT_DIR` file contents enter the hash. Zero env values are written to manifests or logs.

### 3.3 Live `stderr` Streaming Wrapper (`REQ-003`, `SEC-005`)
- Spawns `rustc` via direct `Command::new(rustc).args(args)` (`argv`-only, zero shell).
- Reads `stderr` in 8 KB chunks on the main thread while forwarding immediately to Cargo's `stderr` and teeing into a bounded buffer (<= 4 MB cap for caching). Preserves Cargo pipelined compilation so cold builds beat vanilla Cargo.

### 3.4 Cross-Platform Live RAM Guard (`REQ-006`, `NFR-005`)
- Probes free RAM via OS APIs: Linux `/proc/meminfo` (`MemAvailable`), macOS `vm_stat`/Mach `host_statistics64`, Windows `GlobalMemoryStatusEx`.
- Computes `slots = clamp((avail_mb - reserve_mb) / per_job_mb, 1, max_jobs)`. Slot `0` is always permitted to prevent deadlock.
- Acquires non-blocking exclusive lock on `locks/slot_<i>.lock` (`flock` on POSIX, `LockFileEx` on Windows); sleeps 20 ms and re-probes RAM when saturated.

### 3.5 Disk Stats & Budget-Based GC (`REQ-009`, `PRV-003`)
- `stats`: walks CAS + optional target dirs tracking `(dev, ino)` pairs to report exact logical vs physical bytes and savings %.
- `gc --max-gb N`: queries SQLite `cas_entries` ordered by `last_used_at ASC`, deletes oldest entries + unreferenced blobs atomically until physical CAS size <= budget.
- `gc --all`: deletes all blobs, manifests, locks, and `index.db` (`PRV-003`).

### 3.6 Doctor, Init & Diff-Aware Tests (`REQ-010`, `REQ-011`)
- `doctor`: probes linker availability, RAM capacity, CAS filesystem hardlink support (probe link in temp dir), and permissions.
- `test --changed`: runs `git status --porcelain` / `git diff --name-only` + `cargo metadata --no-deps`, computes reverse dependency closure, and passes `-p <crate>` filters to Cargo.

---

## 4. Database Design (`SEC-008`)

Single local SQLite database at `<cas_dir>/index.db` (mode `0600`, `PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;`). All queries are strictly parameterized.

- **Migration v1 (`up` / `down`)**:
  - `schema_migrations(version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL)`
  - `cas_blobs(hash TEXT PRIMARY KEY, size_bytes INTEGER NOT NULL, created_at INTEGER NOT NULL)`
  - `cas_entries(cache_key TEXT PRIMARY KEY, crate_name TEXT NOT NULL, manifest_path TEXT NOT NULL, last_used_at INTEGER NOT NULL, hit_count INTEGER NOT NULL DEFAULT 0)`
  - `entry_blobs(cache_key TEXT NOT NULL REFERENCES cas_entries(cache_key) ON DELETE CASCADE, blob_hash TEXT NOT NULL REFERENCES cas_blobs(hash), PRIMARY KEY (cache_key, blob_hash))`
  - `build_runs(id INTEGER PRIMARY KEY AUTOINCREMENT, subcmd TEXT NOT NULL, started_at INTEGER NOT NULL, duration_ms INTEGER NOT NULL, hits INTEGER NOT NULL, misses INTEGER NOT NULL, linker TEXT NOT NULL)`
- Indexes: `idx_cas_entries_lru(last_used_at)`, `idx_entry_blobs_hash(blob_hash)`.

---

## 5. Dependency, License & Supply-Chain Inventory

| Crate | Version | License | Purpose & Justification |
|---|---|---|---|
| `blake3` | `1.8` (pinned in `Cargo.lock`) | CC0-1.0 / Apache-2.0 | Vetted SIMD cryptographic hashing for CAS keys & integrity (`SEC-001`) |
| `rusqlite` (`bundled`) | `0.34` (pinned) | MIT | Embedded SQLite WAL index + migrations (`SEC-008`); zero host libsqlite drift |
| `libc` | `0.2` (pinned) | MIT / Apache-2.0 | POSIX `flock`, `chmod`, `stat`, macOS memory stats (`REQ-006`, `SEC-003`) |
| `windows-sys` (`cfg(windows)`) | `0.59` (pinned) | MIT / Apache-2.0 | Windows `GlobalMemoryStatusEx` & `LockFileEx` (`NFR-005`) |

- **Zero** GPL/AGPL dependencies; **zero** network/HTTP crates in v1.0 (`PRV-001`); **zero** CLI/serialization bloat (`clap`/`serde` omitted to keep binary < 1.5 MB). `Cargo.lock` committed; SBOM generated in CI via `cargo-cyclonedx` / `cargo-deny`.

---

## 6. Architecture Decision Records (ADRs)

- **ADR-001 (Vetted `blake3` vs custom BLAKE2b)**: Switch from POC custom BLAKE2b to vetted `blake3` crate for SDL "never roll your own crypto" compliance and 3–5x SIMD hashing speedup.
- **ADR-002 (SQLite WAL index vs append-only logs)**: Use SQLite WAL with versioned migrations for crash-safe LRU GC, atomic hit/miss metrics, and orphan blob cleanup.
- **ADR-003 (Zero-daemon `flock` RAM Guard)**: Avoid background daemons (preventing `sccache`-class privilege escalation and socket lifecycle bugs) by using OS-reclaimed file locks.
- **ADR-004 (Live `stderr` tee streaming)**: Stream `rustc` `stderr` immediately during cold compiles so Cargo pipelining starts downstream crates as soon as `.rmeta` emits.

---

## 7. Operability, Error Codes & Rollout

- **Stable User Error Codes** (no stack traces or internal paths in user stderr):
  - `E1001` Invalid CLI arguments · `E2001` Cargo/rustc spawn failure · `E3001` CAS integrity mismatch (auto-recovered via compile) · `E3002` Unsafe manifest path rejected · `E4001` CAS storage/DB I/O error · `E5001` Unsupported filesystem / permission error.
- **Kill Switch & Rollback**: `VARGO_DISABLE=1` immediately bypasses all caching/tuning and invokes vanilla `cargo`. Uninstalling `vargo` leaves workspaces untouched (`Cargo.toml` / `Cargo.lock` never modified).
- **Test Strategy**: 100% line/branch coverage target on new code across positive, negative, security/abuse, fuzz (`cargo-fuzz`), and live real-repo (`ripgrep`) integration tests.
