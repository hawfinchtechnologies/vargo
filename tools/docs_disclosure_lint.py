#!/usr/bin/env python3
"""Fail-closed disclosure linter for public README.md and docs/**/*.md."""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

BANNED_PATTERNS: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("rusqlite", re.compile(r"\brusqlite\b", re.IGNORECASE)),
    ("cas_entries", re.compile(r"\bcas_entries\b")),
    ("schema_migrations", re.compile(r"\bschema_migrations\b")),
    ("src/cas", re.compile(r"src/cas\b")),
    ("src/db", re.compile(r"src/db\b")),
    ("src/ram_guard", re.compile(r"src/ram_guard\b")),
    ("REQ-0", re.compile(r"\bREQ-0\d+\b")),
    ("SEC-0", re.compile(r"\bSEC-0\d+\b")),
    ("NFR-0", re.compile(r"\bNFR-0\d+\b")),
    ("PRV-0", re.compile(r"\bPRV-0\d+\b")),
    ("clippy", re.compile(r"\bclippy\b", re.IGNORECASE)),
    ("350 LOC", re.compile(r"350\s*LOC", re.IGNORECASE)),
    ("production ready", re.compile(r"\bproduction[\s-]+ready\b", re.IGNORECASE)),
    ("windows-sys", re.compile(r"\bwindows-sys\b", re.IGNORECASE)),
)


def scan_public_docs(repo_root: Path) -> list[str]:
    targets: list[Path] = []
    readme = repo_root / "README.md"
    if readme.is_file():
        targets.append(readme)
    docs_dir = repo_root / "docs"
    if docs_dir.is_dir():
        targets.extend(sorted(p for p in docs_dir.rglob("*.md") if p.is_file()))

    findings: list[str] = []
    for path in targets:
        text = path.read_text(encoding="utf-8", errors="replace")
        rel = path.relative_to(repo_root)
        for lineno, line in enumerate(text.splitlines(), start=1):
            for label, pattern in BANNED_PATTERNS:
                if pattern.search(line):
                    findings.append(f"{rel}:{lineno}: banned internal term '{label}'")
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Lint public documentation for internal disclosures.")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    args = parser.parse_args(argv)

    findings = scan_public_docs(args.root)
    if findings:
        for item in findings:
            print(f"FAIL: {item}", file=sys.stderr)
        return 1

    print("OK: public documentation passed disclosure lint")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
