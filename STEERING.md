<!-- Confidential - Internal -->
# Vargo — Engineering Steering & Guardrails (`STEERING.md`)

- **Project**: `vargo` (Fast Cargo build accelerator: Hardlink CAS + Live RAM Guard + Cold-Build Tuning + Auto Linker)
- **Publisher**: Hawfinch Technologies (`oss@hawfinch.in`), License: Apache-2.0
- **Stage 1 Baseline**: `docs-internal/STAGE1_REQUIREMENTS.md` v1.0 (Approved 2027-01-01)

---

## 1. Architectural Invariants

1. **Zero Monoliths / 350-Line Cap**: Every source, test, tool, and doc file MUST be **<= 350 lines** (enforced by `tools/check_file_length.py` in CI). Exempt files: `Cargo.lock`, `tools/license_audit_template.html` (shared compliance workbench HTML template), generated fuzz corpora, benchmark raw JSON outputs (`bench/*.json`).
2. **Module Boundaries**:
   - `src/cli.rs` & `src/cargo_driver.rs` own CLI UX and Cargo invocation; they never touch raw CAS manifests or SQLite tables directly.
   - `src/cas/*` owns key hashing, `.d` parsing, manifest I/O, and hardlinking; it never invokes `cargo`.
   - `src/ram_guard/*` owns OS memory probes and slot locks; all `unsafe` OS FFI is isolated solely inside `src/ram_guard/mem_probe.rs`, `src/ram_guard/lock.rs`, and `src/cas/link.rs` with `// SAFETY:` comments.
   - `src/db/*` owns SQLite WAL access and versioned reversible migrations; parameterized queries only.
3. **Zero Background Daemon**: `vargo` must never spawn persistent daemons or bind network sockets in v1.0.
4. **Zero Placeholders**: Every shipped command, flag, and test must execute real end-to-end logic.

---

## 2. Banned APIs & Coding Standards

- **Banned APIs** (CI lint fails on any match outside tests):
  - Shell invocation: `Command::new("sh")`, `Command::new("bash")`, `Command::new("cmd")`
  - Weak hashes for security/CAS: `md5`, `sha1`, `DefaultHasher`/`SipHash` for persistent keys
  - Unbounded reads on untrusted manifests/depfiles (`fs::read` without size check)
  - String-formatted SQL (`format!("SELECT...")` passed to SQLite)
  - `.unwrap()` / `.expect()` on untrusted input paths, manifests, `.d` files, or env vars in production `src/`
  - Hardcoded credentials or printing raw `std::env::vars()` to stdout/stderr/files
  - Native panic stack dumps in user-facing CLI errors (always map to `E1001`–`E5999`)
- **Formatting & Linting**: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`.
- **Comments**: Explain *why* (invariants, safety proofs), never *what*. No commented-out code; no `TODO` without an issue ID.

---

## 3. Public Documentation & Disclosure Rules

- **Two-tier split**:
  - Public site (`docs/`, built via `mkdocs build --strict`) is written strictly for developers installing and running `vargo`.
  - Internal engineering docs (`docs-internal/`, `STEERING.md`) are excluded from `mkdocs.yml` (`exclude_docs`).
- **Disclosure Lint Banned Terms in Public Docs & User Errors** (`tools/docs_disclosure_lint.py`):
  - Never expose internal module/file paths (`src/cas/manifest.rs`, `src/db/migrations.rs`, `ram_guard/lock.rs`), internal DB engine/table names (`rusqlite`, `cas_entries`, `schema_migrations`), internal crypto/library crate names (`blake3` crate internals, `libc`, `windows-sys`), internal requirement IDs (`REQ-001`, `SEC-001`, `NFR-001`), or internal engineering metrics (`<= 350 LOC`, `0 warnings`, `clippy`, `production ready`).
  - Public docs MAY name **Cargo** and **Rust** as the user's build target (`vargo build` accelerates Cargo builds) and user-facing linkers (`wild`, `mold`, `lld`).

---

## 4. Mandatory Security & Quality Gates (Every Push, `allow_failure: false`)

1. `python3 tools/check_file_length.py` (0 files > 350 lines)
2. `cargo fmt --check` & `cargo clippy --all-targets -- -D warnings`
3. `cargo test --all-targets` (positive, negative, security/abuse, and real Cargo integration tests)
4. `cargo audit` & `cargo deny check` (vulnerabilities + license compliance)
5. `gitleaks` full-history secret scan (`GIT_DEPTH: 0`)
6. `python3 tools/policy_audit.py` & `python3 tools/docs_disclosure_lint.py`
7. `mkdocs build --strict`
8. Release binary hardening audit (ELF64 PIE/NX/Full RELRO; PE ASLR/DEP) & parser smoke fuzzing
9. Version sync (`tools/bump_version.sh --check`) & `CHANGELOG.md` updated before every push

---

## 5. Definition of Done

A feature or fix is done only when:
- Mapped to approved `REQ`/`NFR`/`SEC`/`PRV` IDs in `docs-internal/DESIGN.md`
- Implemented modularly (<= 350 lines/file) with positive, negative, and security tests
- Public docs updated in the same PR and `mkdocs build --strict` passes
- Baseline `main` diff & regression audit passed with zero P0/P1/P2 findings
- All CI security, lint, fuzz, and binary hardening gates green
