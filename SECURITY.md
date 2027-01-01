# Security Policy

## Supported Versions

| Version | Supported |
|---|---|
| `0.1.x` | Yes |

## Reporting a Vulnerability

Please report security vulnerabilities privately to **oss@hawfinch.in**.

Do **not** open a public GitHub issue, pull request, or discussion for an undisclosed security vulnerability.

Include in your report:
- Affected Vargo version (`vargo --version`) and operating system.
- Steps to reproduce or a minimal proof of concept.
- Potential impact (for example, cache tampering, path traversal, privilege boundary bypass, or secret disclosure).

## Response and Remediation SLAs

Hawfinch Technologies triages and resolves confirmed security issues under the following target SLAs:

| Severity | Examples | Target SLA |
|---|---|---|
| **Critical** | Arbitrary code execution, cache poisoning accepting tampered artifacts, path traversal outside `--out-dir`, secret exfiltration | **24 hours** |
| **High** | Local privilege boundary bypass, cross-user cache tampering, command injection, parser crash on untrusted input | **7 days** |
| **Medium** | Stale cache hit shipping outdated build output, cache budget bypass, non-secret path disclosure | **30 days** |
| **Low** | Minor diagnostic formatting or non-security edge case | **90 days** |

We acknowledge reports promptly, coordinate a fix and regression test before public disclosure, and credit reporters who wish to be acknowledged in release notes.

## Security Design Summary

- **Local-only execution**: Vargo makes zero outbound network connections and requires no background daemon or elevated privileges.
- **Fail-closed integrity**: Every cached artifact is cryptographically verified before restore; corrupted entries are discarded and recompiled cleanly.
- **Private cache storage**: Cache directories are created owner-only (`0700`) and metadata files `0600` on POSIX systems; group- or world-writable cache directories are refused.
- **Secret isolation**: Only an explicit allowlist of non-secret Cargo build variables enters cache keys. Host credentials and tokens are never stored or logged.
