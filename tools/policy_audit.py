#!/usr/bin/env python3
"""Static security policy auditor, CI gate verifier, and ELF64 release hardening checker."""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

BANNED_SRC_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("shell invocation", re.compile(r'Command::new\(\s*"(?:sh|bash|cmd|/bin/sh|/bin/bash|cmd\.exe)"\s*\)')),
    ("unwrap() in production src", re.compile(r"\.unwrap\(\)")),
    ("expect() in production src", re.compile(r"\.expect\(")),
    ("weak hash (md5/sha1)", re.compile(r"\b(?:md5|sha1)\b", re.IGNORECASE)),
    (
        "string-formatted SQL",
        re.compile(
            r'format!\s*\(\s*"\s*(?:SELECT\b.+\bFROM\b|INSERT\s+INTO\b|UPDATE\s+\w+\s+SET\b|DELETE\s+FROM\b|DROP\s+TABLE\b)',
            re.IGNORECASE,
        ),
    ),
)


def strip_line_comment(line: str) -> str:
    idx = line.find("//")
    return line if idx == -1 else line[:idx]


def audit_rust_sources(repo_root: Path) -> list[str]:
    src_dir = repo_root / "src"
    if not src_dir.is_dir():
        return []
    findings: list[str] = []
    for path in sorted(src_dir.rglob("*.rs")):
        text = path.read_text(encoding="utf-8", errors="replace")
        rel = path.relative_to(repo_root)
        in_test_mod = False
        for lineno, raw_line in enumerate(text.splitlines(), start=1):
            if "#[cfg(test)]" in raw_line:
                in_test_mod = True
            if in_test_mod:
                continue
            code = strip_line_comment(raw_line)
            for label, pattern in BANNED_SRC_PATTERNS:
                if pattern.search(code):
                    findings.append(f"{rel}:{lineno}: {label}")
    return findings


def audit_ci_configs(repo_root: Path) -> list[str]:
    findings: list[str] = []
    ci_files = [
        repo_root / ".gitlab-ci.yml",
        repo_root / ".github" / "workflows" / "ci.yml",
    ]
    for path in ci_files:
        if not path.is_file():
            continue
        rel = path.relative_to(repo_root)
        text = path.read_text(encoding="utf-8", errors="replace")
        for lineno, line in enumerate(text.splitlines(), start=1):
            stripped = line.strip()
            if stripped.startswith("#"):
                continue
            if re.search(r"\ballow_failure\s*:\s*true\b", stripped, re.IGNORECASE):
                findings.append(f"{rel}:{lineno}: allow_failure: true violates fail-closed policy")
            if re.search(r"\bcontinue-on-error\s*:\s*true\b", stripped, re.IGNORECASE):
                findings.append(f"{rel}:{lineno}: continue-on-error: true violates fail-closed policy")
            if re.search(r"^\s*image\s*:\s*.*:latest\b", line, re.IGNORECASE):
                findings.append(f"{rel}:{lineno}: unpinned ':latest' container image")
    return findings


def parse_readelf_hardening(readelf_output: str) -> list[str]:
    findings: list[str] = []
    if not re.search(r"Type:\s+DYN\b", readelf_output):
        findings.append("ELF binary is not PIE (expected Type: DYN)")

    stack_match = re.search(r"GNU_STACK[^\n]*\n[^\n]*\b([RWE]{1,3})\b", readelf_output)
    if not stack_match:
        stack_inline = re.search(r"GNU_STACK\s+.*\s([RWE]{1,3})\s+0x", readelf_output)
        stack_flags = stack_inline.group(1) if stack_inline else ""
    else:
        stack_flags = stack_match.group(1)
    if not stack_flags or "E" in stack_flags:
        findings.append(f"ELF binary missing NX stack protection (GNU_STACK flags='{stack_flags}')")

    has_relro = "GNU_RELRO" in readelf_output
    has_bind_now = bool(re.search(r"\bBIND_NOW\b|Flags:.*\bNOW\b", readelf_output))
    if not (has_relro and has_bind_now):
        findings.append("ELF binary missing Full RELRO (requires GNU_RELRO + BIND_NOW)")

    for rpath_match in re.finditer(r"\((?:RPATH|RUNPATH)\)\s+Library r(?:un)?path:\s+\[([^\]]+)\]", readelf_output):
        rpath_val = rpath_match.group(1)
        for entry in rpath_val.split(":"):
            if entry in ("", ".") or entry.startswith("./") or entry.startswith("/tmp") or not entry.startswith("/"):
                findings.append(f"ELF binary has unsafe RPATH/RUNPATH entry: '{entry}'")
    return findings


HOST_PATH_PATTERN = re.compile(rb"(?:/home/|/Users/|[A-Za-z]:\\Users\\)[A-Za-z0-9._/@\\-]+")


def scan_binary_host_paths(binary_bytes: bytes) -> list[str]:
    matches = sorted({m.decode("ascii", errors="replace") for m in HOST_PATH_PATTERN.findall(binary_bytes)})
    if not matches:
        return []
    preview = ", ".join(matches[:5])
    return [f"release binary leaks {len(matches)} host home path(s): {preview}"]


def parse_pe_hardening(raw: bytes) -> list[str]:
    if len(raw) < 0x40 or raw[:2] != b"MZ":
        return ["not a valid PE binary (missing MZ header)"]
    pe_off = int.from_bytes(raw[0x3C:0x40], "little")
    if pe_off + 24 > len(raw) or raw[pe_off : pe_off + 4] != b"PE\x00\x00":
        return ["not a valid PE binary (missing PE signature)"]
    opt_off = pe_off + 24
    if opt_off + 72 > len(raw):
        return ["PE optional header truncated"]
    magic = int.from_bytes(raw[opt_off : opt_off + 2], "little")
    if magic not in (0x10B, 0x20B):
        return [f"unsupported PE optional header magic: 0x{magic:x}"]
    dll_chars = int.from_bytes(raw[opt_off + 70 : opt_off + 72], "little")
    findings: list[str] = []
    if (dll_chars & 0x0040) == 0:
        findings.append("PE binary missing ASLR (IMAGE_DLLCHARACTERISTICS_DYNAMIC_BASE)")
    if (dll_chars & 0x0100) == 0:
        findings.append("PE binary missing DEP/NX (IMAGE_DLLCHARACTERISTICS_NX_COMPAT)")
    if magic == 0x20B and (dll_chars & 0x0020) == 0:
        findings.append("PE32+ binary missing HIGH_ENTROPY_VA")
    return findings


def audit_binary_hardening(binary_path: Path) -> list[str]:
    if not binary_path.is_file():
        return [f"binary not found: {binary_path}"]
    raw = binary_path.read_bytes()
    if raw[:2] == b"MZ":
        findings = parse_pe_hardening(raw)
        findings.extend(scan_binary_host_paths(raw))
        return findings
    if raw[:4] != b"\x7fELF":
        return [f"not an ELF or PE binary: {binary_path}"]
    proc = subprocess.run(
        ["readelf", "-h", "-l", "-d", str(binary_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        return [f"readelf failed on {binary_path}: {proc.stderr.strip()}"]
    findings = parse_readelf_hardening(proc.stdout)
    findings.extend(scan_binary_host_paths(raw))
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Run Vargo static security policy and binary hardening checks.")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument("--check-binary", type=Path, default=None)
    args = parser.parse_args(argv)

    findings: list[str] = []
    findings.extend(audit_rust_sources(args.root))
    findings.extend(audit_ci_configs(args.root))
    if args.check_binary is not None:
        bin_path = args.check_binary if args.check_binary.is_absolute() else args.root / args.check_binary
        findings.extend(audit_binary_hardening(bin_path))

    if findings:
        for item in findings:
            print(f"FAIL: {item}", file=sys.stderr)
        return 1

    print("OK: static policy audit passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
