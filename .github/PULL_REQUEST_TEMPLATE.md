## Summary

Describe what this pull request changes and why.

## Related Issue

Closes #

## Verification Checklist

- [ ] `cargo fmt --check` passes
- [ ] `cargo clippy --locked --all-targets -- -D warnings` passes
- [ ] `cargo test --locked --all-targets` passes
- [ ] `python3 tools/check_file_length.py`, `python3 tools/docs_disclosure_lint.py`, and `python3 tools/policy_audit.py` pass
- [ ] Added or updated regression tests for bug fixes or cache-key changes
- [ ] Updated `README.md`, `docs/`, and `CHANGELOG.md` if user-facing behavior changed
