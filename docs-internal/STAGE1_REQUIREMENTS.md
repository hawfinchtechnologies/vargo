<!-- Confidential - Internal -->
# Stage 1: Requirements & Competitor Analysis

- **Status**: Approved — Stage 1a Human Review Passed (v1.0, 2027-01-01)
- **Date**: 2027-01-01
- **Main Implementation Track**: Rust (single flagship OSS repo; Blood POC retained in `bench/` for reproducible benchmarks)
- **Project Name**: `vargo` (verified available on `crates.io`, Apache-2.0, `oss@hawfinch.in`)
- **Data Classification**: Local developer build metadata & compiled artifacts (Internal / Sensitive — env vars may hold credentials)
- **Privilege Level**: Unprivileged local user / CI runner (never requires root)

---

## 1. Goal, Persona & Scope

### Problem
Rust builds suffer three compounding pains: (1) high peak RAM causing OOM kills on laptops and CI runners, (2) 10–100 GB duplicate `target/` directories across branches and worktrees, and (3) slow clean rebuilds and unoptimized cold dev defaults.

### Target Users & Primary Persona
- **Primary Persona**: Software developers and CI/DevOps engineers compiling Rust workspaces on Linux, macOS, and Windows (technical CLI users comfortable with `cargo`).
- **Secondary Persona**: Teams running multiple concurrent Git worktrees or AI coding agents on one host.

### In Scope
- Single drop-in CLI wrapping Cargo (`build`, `check`, `test`, `run`, `bench`, `stats`, `gc`, `doctor`, `init`).
- Zero-copy Hardlink / CoW Content-Addressable Store (CAS) with sound cache keying.
- Live RAM Guard preventing OOM spikes across all `rustc` and `build.rs` invocations.
- Automatic cold-build optimization (smart concurrency cap, `line-tables-only` / `--fast-dev`, `MALLOC_ARENA_MAX=2`, fast-linker auto-wiring).
- Parallel MkDocs Material user documentation and full SDL CI security/pentest pipeline.

### Explicit Non-Goals
- Replacing `rustc` or Cargo's dependency resolver (`Cargo.lock` / `Cargo.toml` remain authoritative).
- Requiring a background root daemon or proprietary cloud lock-in.
- Supporting C/C++/CUDA compilation in v1.0 (Rust-first focus).
- Compiling `unsafe` custom kernel drivers or requiring `sudo` / swap mutations.

---

## 2. Top-3 Competitor Analysis (Verified 2027-01-01)

| Competitor | URL & License | Current Features | Pain Points | Security / Privacy Posture |
|---|---|---|---|---|
| **Kache** (`kunobi-ninja/kache`) | https://github.com/kunobi-ninja/kache · Apache-2.0 (Free OSS) | `RUSTC_WRAPPER`, BLAKE3 CAS, hardlink/APFS CoW restore, multi-worktree sharing, C/C++ shims, S3/GCS/OCI remote sync, `init`/`doctor`/`gc` | No live RAM Guard or OOM protection; no cold-build RAM/time optimizer; no automatic fast-linker wiring; historical `build.rs`/env edge cases | Local-first; remote object store requires user credentials; strict input tracking |
| **Mozilla sccache** (`mozilla/sccache`) | https://github.com/mozilla/sccache · Apache-2.0 (Free OSS) | Mature `RUSTC_WRAPPER`, local + remote S3/GCS/Redis/GHA cache, distributed compile (`sccache-dist`), multi-language | Copies artifacts (no hardlinks -> high disk waste); path-mismatch cache misses across worktrees; high API chattiness (HTTP 429 on GHA); no RAM Guard or cold-build optimization | Historical `sccache-dist` cache poisoning (unverified archive upload) & root daemon privilege escalation (`GHSA-x7fr-pg8f-93f5`); no dedicated root-free guarantee in dist mode |
| **Hurry** (`attunehq/hurry`) | https://github.com/attunehq/hurry · Apache-2.0 (Free OSS, self-hosted) | Drop-in `hurry cargo build`, granular package-level distributed cache (2–5x CI speedup), self-hostable cache server | Focused on remote/CI caching; requires running/hosting a cache service for core value; no local hardlink disk dedup, no RAM Guard, no cold-build optimizer | Self-hosted cache service expands network attack surface; requires securing cache server auth/TLS |

### Market Gaps Summary

| Capability | Kache | sccache | Hurry | Our Product |
|---|---|---|---|---|
| Hardlink / CoW CAS disk dedup | Yes | No | No | **Yes (MUST)** |
| Live RAM Guard (OOM prevention) | No | No | No | **Yes (MUST)** |
| Cold-build optimization (RAM + time + disk) | No | No | No | **Yes (MUST)** |
| Zero-config fast linker (`wild`/`mold`/`lld`) | No | No | No | **Yes (MUST)** |
| Live `stderr` pipelining (zero cold penalty) | Yes | Partial | Yes | **Yes (MUST)** |
| Sound `build.rs` + `.d` depfile caching | Partial | Partial | Yes | **Yes (MUST)** |
| Zero-daemon, single binary (`< 2 MB`) | Yes | No (daemon) | No (server) | **Yes (MUST)** |

---

## 3. Functional Requirements (`REQ-XXX`)

| ID | Priority | Requirement | Acceptance Criteria (Given / When / Then) | Deps |
|---|---|---|---|---|
| **REQ-001** | MUST | Drop-in Cargo CLI (`build`, `check`, `test`, `run`, `bench`) | Given any valid Cargo workspace, when running `<cli> <cmd> [args...]`, then Cargo executes with `RUSTC_WRAPPER` wired and exits with Cargo's exact exit code. | None |
| **REQ-002** | MUST | Hardlink / CoW Content-Addressable Store (CAS) | Given a populated CAS, when running a clean build (`rm -rf target`), then cached crates restore via hardlink (or APFS/Btrfs CoW) sharing inodes with zero extra blob disk blocks. | REQ-001 |
| **REQ-003** | MUST | Live `stderr` streaming for Cargo pipelining | Given a cold multi-crate build, when `rustc` emits `.rmeta` JSON on `stderr`, then the wrapper forwards bytes immediately without waiting for `rustc` exit. | REQ-001 |
| **REQ-004** | MUST | Sound cache key (`.d` depfiles, `OUT_DIR`, `build.rs`, `--extern`) | Given a crate using `mod`, `include_bytes!`, `OUT_DIR`, or `build.rs`, when any tracked input file changes, then the cache key changes and triggers a fresh compile. | REQ-002 |
| **REQ-005** | MUST | Cross-worktree cache sharing via path normalization | Given two Git worktrees of the same commit, when Worktree B builds after Worktree A, then shared dependencies and normalized workspace crates hit CAS cleanly. | REQ-002, REQ-004 |
| **REQ-006** | MUST | Live RAM Guard concurrency throttling | Given a host with constrained free RAM (or `MAX_RAM_MB`/`MAX_JOBS`), when parallel `rustc` or `build.rs` jobs launch, then active slots stay within RAM budget and slot 0 never deadlocks. | REQ-001 |
| **REQ-007** | MUST | Cold-build optimization (default + `--fast-dev` + `--strict`) | Given a cold debug build, when default mode runs, then it applies smart job cap, `line-tables-only`, `MALLOC_ARENA_MAX=2`, and `CARGO_INCREMENTAL=0`; `--fast-dev` uses `debuginfo=0`; `--strict` disables debug flag changes. | REQ-001, REQ-006 |
| **REQ-008** | MUST | Automatic fast-linker detection & wiring | Given `wild`, `mold`, `ld.lld`, or `ld.gold` on `PATH`, when building without `--no-fast-linker`, then the fastest available linker is auto-wired; missing linkers fall back cleanly to system default. | REQ-001 |
| **REQ-009** | MUST | Inode-aware disk `stats` and budget-based `gc` | Given CAS + target dirs, when running `<cli> stats` or `<cli> gc --max-gb N`, then exact logical vs unique-inode physical bytes are reported and oldest unreferenced blobs are evicted atomically. | REQ-002 |
| **REQ-010** | MUST | `doctor` diagnostics and `init` shell/config helper | Given a developer workstation, when running `<cli> doctor`, then it reports detected linker, RAM budget, CAS filesystem hardlink support, and actionable fixes. | REQ-006, REQ-008 |
| **REQ-011** | SHOULD | Diff-aware test filtering (`test --changed`) | Given uncommitted Git changes in a workspace, when running `<cli> test --changed`, then only crates transitively affected by changed files are tested. | REQ-001 |
| **REQ-012** | COULD | Reproducible Rust-vs-Blood benchmark harness in `bench/` | Given the repository, when running `bench/run_bench.py`, then repeatable metrics compare vanilla Cargo, main Rust tool, and the Blood reference POC. | REQ-001..009 |

---

## 4. Non-Functional Requirements (`NFR-XXX`)

| ID | Priority | Target Metric | Verification |
|---|---|---|---|
| **NFR-001** | MUST | Cold debug peak RAM reduced >= 40% (default) and >= 55% (`--fast-dev`) on `ripgrep` vs vanilla Cargo | `bench/bench_real_repo.py` |
| **NFR-002** | MUST | Warm clean rebuild (`rm -rf target`) >= 10x faster on `ripgrep` debug & release | `bench/bench_real_repo.py` |
| **NFR-003** | MUST | Wrapper single-crate cache hit median latency <= 1.0 ms | `bench/run_bench.py` micro-bench |
| **NFR-004** | MUST | Multi-worktree (3x target) physical disk savings >= 65% via hardlinks | Inode-deduped `stats` check |
| **NFR-005** | MUST | Cross-platform support: Linux (x86_64/arm64), macOS (arm64/x86_64), Windows (x86_64) | Cross-OS CI matrix |
| **NFR-006** | MUST | Release binary <= 2 MB stripped; zero mandatory background daemon; every source/test file <= 350 lines | CI file-length & size check |

---

## 5. Security & Privacy Requirements (`SEC-XXX`, `PRV-XXX`)

| ID | Priority | Requirement | Acceptance Criteria |
|---|---|---|---|
| **SEC-001** | MUST | Cryptographic content integrity (BLAKE3) on CAS store & restore | Given a corrupted or tampered blob in CAS, when restore runs, then digest verification fails closed, deletes/ignores the bad entry, and falls back to fresh `rustc` compile. |
| **SEC-002** | MUST | Strict path confinement & symlink-escape rejection | Given a manifest containing `../`, absolute paths, or symlinks escaping `--out-dir` or CAS root, when loading/restoring, then the entry is rejected and never writes outside `--out-dir`. |
| **SEC-003** | MUST | Least-privilege CAS permissions (`0700` dir, `0600` metadata) | Given a fresh CAS initialization on POSIX, when directories/manifests/locks are created, then group/world permissions are stripped (`0700`/`0600`) to prevent multi-user cache poisoning. |
| **SEC-004** | MUST | Environment secret isolation | Given sensitive env vars (`AWS_SECRET_ACCESS_KEY`, `GITHUB_TOKEN`, `*_TOKEN`, `*_KEY`, `*_SECRET`), when computing keys or writing manifests/logs, then only an explicit allowlist of non-secret `CARGO_*` vars is read and zero env values are persisted in manifests or logs. |
| **SEC-005** | MUST | Argument-vector execution only (zero shell interpolation) | Given paths or flags containing shell metacharacters (`;`, `$(...)`, quotes), when spawning `cargo` or `rustc`, then `Command` passes raw `argv` directly with zero shell invocation. |
| **SEC-006** | MUST | Bounded resource parsing & fuzzing | Given malformed/oversized manifests or `.d` files (> 16 MB or truncated), when parsed, then parsers fail gracefully without panic or OOM; fuzz targets run in CI. |
| **SEC-007** | MUST | Hardened release binaries & supply-chain audits | Given release builds, then ELF/PE hardening checks (PIE, NX, Full RELRO, ASLR, DEP), `cargo-audit`, `cargo-deny`, `gitleaks`, and SAST pass fail-closed in CI. |
| **SEC-008** | MUST | SQLite WAL metadata index (no ad-hoc JSON state) | Given CAS metadata tracking (access timestamps, eviction LRU, hit/miss telemetry, `.d` dependency graph), then state is stored in an indexed SQLite WAL DB with versioned reversible migrations and parameterized queries. |
| **PRV-001** | MUST | 100% local on-device execution; zero telemetry | Given normal usage, when running any command, then zero outbound network connections are made and zero usage telemetry is collected. |
| **PRV-002** | MUST | No source code or secrets in diagnostics/logs | Given an error or `doctor` output, when printed to terminal, then stable error codes (`E1001`–`E5999`) appear with zero secret values or internal stack traces. |
| **PRV-003** | MUST | Complete user-controlled data deletion | Given `<cli> gc --all`, when run, then all cached blobs, manifests, locks, and metadata DB are permanently deleted. |

---

## 6. Security Bug Bar

- **Critical (24h SLA, blocks ship)**: Arbitrary code execution, cache poisoning accepting tampered artifacts, symlink/path traversal outside `--out-dir`, secret exfiltration.
- **High (7d SLA, blocks ship)**: Local privilege escalation, multi-user CAS tampering via loose permissions, command injection, panic/crash on untrusted manifest.
- **Medium (30d SLA)**: False cache hit causing stale binary, unbounded disk growth ignoring `gc` cap, non-secret path leak in error output.
- **Low (90d SLA)**: Minor diagnostic formatting or non-security UX glitch.
- **Release Gate**: Zero open Critical or High findings at ship.

---

## 7. Glossary Draft & Parallel Public Documentation Plan (MkDocs Material)

### Glossary (Public Terms)
- **Artifact Cache (CAS)**: Local deduplicated store holding compiled build units keyed by cryptographic digest.
- **Hardlink Restore**: Linking a cached artifact directly into `target/` without copying bytes on disk.
- **RAM Guard**: Live memory controller that caps concurrent compiler jobs to stop out-of-memory crashes.
- **Fast-Dev Mode**: Profile tuning that strips heavy debug symbols for faster cold builds and lower RAM.

### Parallel Public Docs Plan (`docs/`, closed-source safe — zero internal stack/module disclosure)
- `docs/getting-started/install.md` (`REQ-001`, `NFR-005`) — Linux, macOS, Windows install & first run.
- `docs/getting-started/quickstart.md` (`REQ-001`, `REQ-007`, `REQ-010`) — First build, `doctor`, and warm rebuild.
- `docs/guides/ram-guard.md` (`REQ-006`, `REQ-007`) — Tuning memory limits for laptops and CI runners.
- `docs/guides/worktrees-and-cache.md` (`REQ-002`, `REQ-005`, `REQ-009`) — Sharing cache across branches/worktrees & `gc`.
- `docs/concepts/how-caching-works.md` (`REQ-002`, `REQ-004`, `SEC-001`) — Content keys, integrity checks, and hardlinks.
- `docs/reference/cli.md` (`REQ-001`..`REQ-011`) — Every command, flag, environment variable, and default.
- `docs/reference/errors.md` (`PRV-002`) — Stable error codes (`E1001`–`E5999`) with cause and fix.
- `docs/troubleshooting.md` (`REQ-008`, `REQ-010`) — Linker fallback, cross-filesystem copy fallback, cache misses.
- `docs/security.md` (`SEC-001`..`SEC-004`, `PRV-001`..`PRV-003`) — Integrity guarantees, permissions, and privacy.
- `docs/release-notes.md` — Customer-facing changelog per release.

---

## 8. Risks & Open Questions (Stage 1a Gate)

1. **Project Name Selection (Open Decision)**: Pick one verified-available `crates.io` name (`vargo`, `slake`, `finchbuild`, `crateguard`, `targo`, or `siskin`).
2. **Cross-worktree `-C metadata` variance**: Cargo hashes absolute path into `-C metadata` for local workspace members; Stage 2 design must verify `--remap-path-prefix` / metadata handling so crates.io deps (100% hit) and workspace crates maximize hit rate safely.
3. **Closed-source doc discipline vs OSS repo**: For an OSS tool distributed on GitHub/crates.io, clarify whether public `README.md` / `docs/` should stay strictly product-capability-focused (per `sdlc-workflow` closed-source discipline) or explicitly name Rust/Cargo (since it is a Rust build accelerator). *Default assumption*: mention **Cargo / Rust builds** as the target domain the user runs, while keeping internal architecture, database engine, and internal module/crypto details out of public user docs and error messages.
4. **License**: Apache-2.0 / MIT dual license (standard Rust ecosystem) vs Apache-2.0 (matching `kache`/`sccache`/`Hurry`)? *Default*: Apache-2.0 (Hawfinch Technologies, `oss@hawfinch.in`).
