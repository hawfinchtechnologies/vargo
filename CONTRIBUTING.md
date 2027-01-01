# Contributing to Vargo

Thank you for your interest in contributing to Vargo!

## Development Setup

Prerequisites:
- Rust `1.78+` (`cargo`, `rustc`, `rustfmt`, `clippy`)
- Python `3.10+` (for repository lint checks and optional MkDocs docs builds)

Run the local verification suite before opening a pull request:

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
python3 tools/check_file_length.py
python3 tools/docs_disclosure_lint.py
python3 tools/policy_audit.py
python3 -m unittest tools/test_tools.py
```

## Code Standards

- **Keep files focused and modular**: source, test, tool, and doc files are capped at 350 lines (`tools/check_file_length.py`).
- **Fail closed on safety, fail open on cache I/O**: never panic in production code (`unwrap()` / `expect()` are rejected by `tools/policy_audit.py`), never bypass path confinement or digest verification, and always fall back cleanly to compiling if a local cache operation fails.
- **No external network calls or telemetry**: Vargo is strictly local-only.
- **Regression tests**: every bug fix or cache-key change must include a regression test covering both positive and negative cases.
- **Update documentation in parallel**: keep `README.md`, `docs/`, and `CHANGELOG.md` in sync with user-visible behavior changes.

## Pull Request Process

1. Fork the repository and create a topic branch from `main`.
2. Keep commits focused with clear messages (e.g., `fix: ...`, `feat: ...`, `docs: ...`).
3. Ensure all CI checks pass across Linux, macOS, and Windows.
4. Fill out the pull request template, noting any behavioral or cache-key implications.

## Reporting Security Issues

Do **not** open a public issue or pull request for an undisclosed security vulnerability. Follow [SECURITY.md](SECURITY.md) and report privately to **oss@hawfinch.in**.

## License

By submitting a contribution, you agree that your work will be licensed under the [Apache License, Version 2.0](LICENSE).
