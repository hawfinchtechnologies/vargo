#!/usr/bin/env python3
"""Enforces the <= 350-line file length invariant across source, test, tool, doc, and fuzz files."""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

MAX_LINES = 350
DEFAULT_ROOTS = (
    "src",
    "tests",
    "tools",
    "docs",
    "docs-internal",
    "fuzz/fuzz_targets",
)
EXEMPT_NAMES = {"Cargo.lock", "license_audit_template.html"}
EXEMPT_SUFFIXES = {".pyc", ".png", ".jpg", ".ico", ".bmp", ".db"}


def is_exempt(path: Path, repo_root: Path) -> bool:
    if path.name in EXEMPT_NAMES or path.suffix.lower() in EXEMPT_SUFFIXES:
        return True
    try:
        rel = path.relative_to(repo_root)
    except ValueError:
        rel = path
    if rel.parts and rel.parts[0] == "bench" and path.suffix == ".json":
        return True
    if "__pycache__" in rel.parts:
        return True
    return False


def check_paths(repo_root: Path, roots: tuple[str, ...] = DEFAULT_ROOTS, max_lines: int = MAX_LINES) -> list[tuple[Path, int]]:
    violations: list[tuple[Path, int]] = []
    for rel_root in roots:
        target = repo_root / rel_root
        if not target.exists():
            continue
        files = [target] if target.is_file() else sorted(p for p in target.rglob("*") if p.is_file())
        for path in files:
            if is_exempt(path, repo_root):
                continue
            try:
                with path.open("rb") as fh:
                    line_count = sum(1 for _ in fh)
            except OSError:
                continue
            if line_count > max_lines:
                violations.append((path, line_count))
    return violations


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Check that repository files do not exceed 350 lines.")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument("--max-lines", type=int, default=MAX_LINES)
    args = parser.parse_args(argv)

    violations = check_paths(args.root, DEFAULT_ROOTS, args.max_lines)
    if violations:
        for path, count in violations:
            rel = path.relative_to(args.root)
            print(f"FAIL: {rel} has {count} lines (limit: {args.max_lines})", file=sys.stderr)
        return 1

    print(f"OK: all checked files are <= {args.max_lines} lines")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
