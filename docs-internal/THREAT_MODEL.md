<!-- Confidential - Internal -->
# Vargo — Threat Model & Attack Surface Review (`THREAT_MODEL.md`)

- **Status**: Approved — Stage 3 Design & Security Review Passed (2027-01-01)
- **Scope**: `vargo` v1.0 CLI, `RUSTC_WRAPPER`, Hardlink CAS, RAM Guard, SQLite WAL index
- **Network Surface**: **None** (v1.0 opens zero listening ports and makes zero outbound network connections)

---

## 1. Data-Flow Diagram & Trust Boundaries

```mermaid
flowchart LR
    User["User / CI CLI"] -->|TB1: CLI args & Env| Driver["vargo CLI Driver"]
    Driver -->|TB2: argv + sanitized env| Cargo["cargo process"]
    Cargo -->|TB2: rustc argv| Wrapper["vargo Wrapper"]
    Wrapper -->|TB3: RAM probe & slot lock| OS["OS /proc + locks/"]
    Wrapper -->|TB4: untrusted .rs, .d, OUT_DIR| Key["BLAKE3 Key Engine"]
    Wrapper -->|TB5: manifest & blobs| CAS["CAS FS (0700) + SQLite WAL (0600)"]
    Wrapper -->|TB2: argv only| Rustc["rustc child"]
```

### Trust Boundaries
- **TB1 (User / CI -> CLI Driver)**: Untrusted CLI flags, workspace paths, and host environment variables (may contain CI secrets like `GITHUB_TOKEN`, `AWS_SECRET_ACCESS_KEY`).
- **TB2 (Process Spawn)**: `vargo` <-> `cargo` <-> `rustc` argument vectors and `stderr`/`stdout` streams.
- **TB3 (OS Resource State)**: `/proc/meminfo` / OS memory APIs and lock files under `<cas_dir>/locks/`.
- **TB4 (Workspace & Build Inputs)**: Untrusted `.rs` files, generated `OUT_DIR` files, and `rustc`-emitted `.d` depfiles (potentially from untrusted third-party crates).
- **TB5 (Persistent Cache Store)**: `<cas_dir>/entries/`, `<cas_dir>/blobs/`, and `<cas_dir>/index.db` on shared or multi-user hosts.

---

## 2. Attack Surface Inventory

| Entry Point | Source | Controls |
|---|---|---|
| CLI flags & positional args | User / CI scripts | Strict parser (`cli.rs`), reject NUL/invalid paths, zero shell invocation |
| Environment variables | Host / CI runner | Explicit allowlist (`CARGO_PKG_*`, `CARGO_CRATE_NAME`, `CARGO_BIN_NAME`, `CARGO_PRIMARY_PACKAGE`, `OUT_DIR`); never persist or log values |
| Workspace `.rs`, `OUT_DIR`, `.d` files | Local repo / crates.io deps | Size cap (16 MB on `.d`), no symlink escape outside workspace, streaming/bounded reads |
| CAS manifests & blobs | Local disk (`<cas_dir>`) | `0700`/`0600` permissions, strict component validation, BLAKE3 digest verification before hardlink restore |
| SQLite index (`index.db`) | Local disk (`<cas_dir>`) | `0600` mode, WAL mode, parameterized queries only, schema version check |
| Lock files (`locks/slot_*.lock`) | Local disk (`<cas_dir>`) | Confined to `0700` `locks/` dir, `O_NOFOLLOW` where supported, slot 0 deadlock immunity |
| Linker discovery (`PATH`) | Host `PATH` | Verify regular executable file, passed as `-C link-arg=--ld-path=<path>` via `argv`, never via shell |

Removed attack surface: **no** background daemon, **no** Unix/TCP listener, **no** HTTP client, **no** shell execution, **no** root privilege requirement.

---

## 3. STRIDE Threat Matrix

| ID | Boundary | Category | Threat Scenario | Mitigation | Proving Test |
|---|---|---|---|---|---|
| **T-01** | TB5 | **Tampering** | Malicious local process or disk corruption modifies a cached `.rlib`/binary in `blobs/<hash>`, poisoning downstream builds (`sccache-dist`-class attack). | Verify file size and BLAKE3 digest of every blob against its content hash before restoring (`SEC-001`). Fail closed: discard bad entry and recompile via `rustc`. | `TEST-SEC-001`: corrupt blob byte -> assert restore rejected and fresh compile succeeds. |
| **T-02** | TB5 | **Tampering / EoP** | Crafted manifest contains `../../.bashrc` or symlink in artifact filename to overwrite arbitrary user files during hardlink restore. | Reject any artifact filename containing `/`, `\`, `..`, NUL, or leading `.` traversal; verify destination parent equals canonical `--out-dir` and `lstat` target (`SEC-002`). | `TEST-SEC-002`: craft traversal & symlink manifests -> assert rejected with `E3002` and zero writes outside `--out-dir`. |
| **T-03** | TB5 | **EoP / Tampering** | Other local users on a shared CI runner read or write `<cas_dir>` to inject backdoored artifacts. | Create `<cas_dir>` and subdirectories with `0700` and manifests/DB/locks with `0600`; warn/refuse in `doctor` if CAS dir is group/world-writable (`SEC-003`). | `TEST-SEC-003`: verify `0700`/`0600` modes on init; verify refusal when dir is `0777`. |
| **T-04** | TB1 / TB5 | **Info Disclosure** | Secrets in host env (`AWS_SECRET_ACCESS_KEY`, `NPM_TOKEN`, `GITHUB_TOKEN`) leak into cache manifests, SQLite DB, or diagnostic logs. | Read only explicit allowlisted non-secret `CARGO_*` env vars into key hash; never store raw env values in manifests, DB, or stderr logs (`SEC-004`, `PRV-002`). | `TEST-SEC-004`: inject canary secret env vars -> run build + `doctor` -> assert canary absent from all CAS files, DB, and stderr. |
| **T-05** | TB1 / TB2 | **Tampering / EoP** | Workspace path or Cargo arg containing `$(id)` or `; rm -rf` triggers command injection when invoking `cargo`, `rustc`, or fast linker. | Spawn all child processes exclusively via OS `execve`/`CreateProcess` `argv` arrays (`std::process::Command`), never via `sh -c` or `cmd /c` (`SEC-005`). | `TEST-SEC-005`: pass shell-metacharacter paths/args -> assert literal handling and zero command execution. |
| **T-06** | TB4 / TB5 | **DoS** | Oversized or malformed manifest or `.d` depfile (e.g., 500 MB file or invalid UTF-8 / truncated length header) causes OOM panic or infinite loop. | Enforce strict size caps (manifest <= 8 MB, `.d` <= 16 MB, cached stderr <= 4 MB), checked arithmetic, explicit error returns, and continuous `cargo-fuzz` targets (`SEC-006`). | `TEST-SEC-006` + `fuzz/fuzz_targets/{manifest,depfile}.rs`: fuzz & malformed boundary tests assert zero panics. |
| **T-07** | TB3 | **DoS** | Stale lock file or extreme RAM exhaustion deadlocks all `rustc` jobs permanently. | Use OS kernel `flock`/`LockFileEx` (auto-released immediately on process crash/SIGKILL) and always allow slot `0` regardless of free RAM (`REQ-006`). | `TEST-SEC-007`: kill lock holder with `SIGKILL` and simulate 0 MB free RAM -> assert slot 0 completes without deadlock. |
| **T-08** | TB4 | **Spoofing / Integrity** | Crate using `include_bytes!("../data.bin")` or `build.rs` gets stale cache hit when external file changes, shipping wrong code. | Parse `rustc`'s `.d` depfile on store, record `(path, blake3)` of every dependency outside `src/`, and re-verify before cache hit (`REQ-004`). | `TEST-SEC-008`: edit `include_bytes!` target file -> assert cache miss and new binary output. |
| **T-09** | TB5 | **Tampering (SQLi)** | Malicious crate name or path containing SQL quotes breaks `index.db` queries. | Strictly parameterized SQLite prepared statements only; zero string-interpolated SQL (`SEC-008`). | `TEST-SEC-009`: crate/path with `'); DROP TABLE cas_entries;--` -> assert tables intact. |
| **T-10** | TB1 | **Repudiation / Privacy** | User wants to wipe all cached build traces or audit what data leaves the machine. | Zero network code in v1.0 (`PRV-001`); `vargo gc --all` removes entire CAS and `index.db` cleanly (`PRV-003`). | `TEST-SEC-010`: run `vargo gc --all` -> assert zero leftover files/DB rows. |

---

## 4. Residual Risk & Pentest Plan (Stage 5)

- **Residual Risk**: Same-UID malware on the developer's machine can modify both source code and CAS directly; `vargo` defends against accidental corruption, cross-user tampering (`0700`), and untrusted crate/manifest payloads, not same-UID compromise.
- **Automated CI Pentest Gates**:
  1. Full-history secret scan (`gitleaks`, `GIT_DEPTH: 0`).
  2. Supply-chain & SAST (`cargo-audit`, `cargo-deny`, `clippy -D warnings`, `semgrep`).
  3. Binary hardening check on release ELF/PE binaries (PIE, NX, Full RELRO, no unsafe RPATH, ASLR/DEP).
  4. Parser fuzzing smoke run on `main` and deep fuzzing on tags (`manifest`, `depfile`, `cli` parsers).
  5. Closed-source public disclosure lint (`tools/docs_disclosure_lint.py`) + strict `mkdocs build --strict`.
