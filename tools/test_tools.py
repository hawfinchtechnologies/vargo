#!/usr/bin/env python3
"""Positive and negative unit tests for Vargo security, disclosure, and length tools."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

TOOLS_DIR = Path(__file__).resolve().parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

import check_file_length  # noqa: E402
import docs_disclosure_lint  # noqa: E402
import policy_audit  # noqa: E402


class TestCheckFileLength(unittest.TestCase):
    def test_accepts_files_within_limit(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src" / "ok.rs").write_text("fn a() {}\n" * 50, encoding="utf-8")
            self.assertEqual(check_file_length.check_paths(root), [])

    def test_rejects_file_over_350_lines(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src" / "big.rs").write_text("fn a() {}\n" * 351, encoding="utf-8")
            violations = check_file_length.check_paths(root)
            self.assertEqual(len(violations), 1)
            self.assertEqual(violations[0][1], 351)

    def test_exempts_bench_json_and_pycache(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "bench").mkdir()
            big_json = root / "bench" / "results.json"
            big_json.write_text("{}\n" * 500, encoding="utf-8")
            self.assertTrue(check_file_length.is_exempt(big_json, root))


class TestDocsDisclosureLint(unittest.TestCase):
    def test_passes_clean_public_docs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "README.md").write_text("# Vargo\nAccelerates Cargo builds.\n", encoding="utf-8")
            (root / "docs").mkdir()
            (root / "docs" / "index.md").write_text("Use `vargo build` with `wild` or `mold`.\n", encoding="utf-8")
            self.assertEqual(docs_disclosure_lint.scan_public_docs(root), [])

    def test_catches_banned_internal_terms(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "docs").mkdir()
            (root / "docs" / "leak.md").write_text(
                "Uses rusqlite table cas_entries in src/db and satisfies REQ-001 with clippy.\n",
                encoding="utf-8",
            )
            findings = docs_disclosure_lint.scan_public_docs(root)
            joined = "\n".join(findings)
            self.assertIn("rusqlite", joined)
            self.assertIn("cas_entries", joined)
            self.assertIn("src/db", joined)
            self.assertIn("REQ-0", joined)
            self.assertIn("clippy", joined)


class TestPolicyAudit(unittest.TestCase):
    def test_passes_clean_rust_and_ci(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src" / "clean.rs").write_text(
                'use std::process::Command;\npub fn run() { let _ = Command::new("cargo"); }\n',
                encoding="utf-8",
            )
            (root / ".gitlab-ci.yml").write_text(
                "job:\n  image: rust:1.100.1-bookworm\n  allow_failure: false\n",
                encoding="utf-8",
            )
            self.assertEqual(policy_audit.audit_rust_sources(root), [])
            self.assertEqual(policy_audit.audit_ci_configs(root), [])

    def test_catches_banned_rust_apis(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src").mkdir()
            (root / "src" / "bad.rs").write_text(
                'let _ = Command::new("sh");\n'
                "let x = opt.unwrap();\n"
                "let y = md5::compute(b\"a\");\n"
                'let q = format!("SELECT * FROM t WHERE id={}", x);\n',
                encoding="utf-8",
            )
            findings = policy_audit.audit_rust_sources(root)
            joined = "\n".join(findings)
            self.assertIn("shell invocation", joined)
            self.assertIn("unwrap()", joined)
            self.assertIn("weak hash", joined)
            self.assertIn("string-formatted SQL", joined)

    def test_catches_insecure_ci_configs(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / ".gitlab-ci.yml").write_text(
                "job:\n  image: python:latest\n  allow_failure: true\n",
                encoding="utf-8",
            )
            findings = policy_audit.audit_ci_configs(root)
            joined = "\n".join(findings)
            self.assertIn("allow_failure: true", joined)
            self.assertIn(":latest", joined)

    def test_readelf_hardening_parser_positive_and_negative(self) -> None:
        good = (
            "  Type:                              DYN (Position-Independent Executable file)\n"
            "  GNU_RELRO      0x0 0x0 0x0\n"
            "                 0x0 0x0 R 0x1\n"
            "  GNU_STACK      0x0 0x0 0x0\n"
            "                 0x0 0x0 RW 0x0\n"
            " 0x000000000000001e (FLAGS) BIND_NOW\n"
        )
        self.assertEqual(policy_audit.parse_readelf_hardening(good), [])

        bad = (
            "  Type:                              EXEC (Executable file)\n"
            "  GNU_STACK      0x0 0x0 0x0\n"
            "                 0x0 0x0 RWE 0x0\n"
            " 0x000000000000000f (RPATH) Library rpath: [/tmp/evil:.]\n"
        )
        findings = policy_audit.parse_readelf_hardening(bad)
        self.assertEqual(len(findings), 5)

    def test_scan_binary_host_paths_positive_and_negative(self) -> None:
        self.assertEqual(policy_audit.scan_binary_host_paths(b"\x00/src/vargo/main.rs\x00"), [])
        leaked = policy_audit.scan_binary_host_paths(
            b"\x00/home/alice/.cargo/registry/src/crate/lib.rs\x00/Users/bob/proj/main.rs\x00C:\\Users\\carol\\proj\\main.rs\x00"
        )
        self.assertEqual(len(leaked), 1)
        self.assertIn("3 host home path(s)", leaked[0])

    def test_pe_hardening_parser_positive_and_negative(self) -> None:
        def make_pe(magic: int, dll_chars: int) -> bytes:
            buf = bytearray(0x120)
            buf[0:2] = b"MZ"
            pe_off = 0x80
            buf[0x3C:0x40] = pe_off.to_bytes(4, "little")
            buf[pe_off : pe_off + 4] = b"PE\x00\x00"
            opt_off = pe_off + 24
            buf[opt_off : opt_off + 2] = magic.to_bytes(2, "little")
            buf[opt_off + 70 : opt_off + 72] = dll_chars.to_bytes(2, "little")
            return bytes(buf)

        self.assertEqual(policy_audit.parse_pe_hardening(make_pe(0x20B, 0x0160)), [])
        findings = policy_audit.parse_pe_hardening(make_pe(0x20B, 0x0000))
        self.assertEqual(len(findings), 3)
        self.assertIn("ASLR", "\n".join(findings))
        self.assertIn("DEP/NX", "\n".join(findings))
        self.assertIn("HIGH_ENTROPY_VA", "\n".join(findings))


class TestLicenseAuditBranding(unittest.TestCase):
    BANNED_TEMPLATE_STRINGS = (
        "v0.1.124",
        "MSVC",
        "vcruntime",
        "msvcp",
        "Microsoft DLL",
        "VC++",
        "EULA Clause",
        "BYO-key",
        "Tulosz",
        "Omni",
        "Krypton",
        "Nexus",
        "Tauri",
        "WebView",
        "Electron",
        "Sidecar",
    )

    def test_template_and_generator_have_no_leftover_branding(self) -> None:
        template_text = (TOOLS_DIR / "license_audit_template.html").read_text(encoding="utf-8")
        generator_text = (TOOLS_DIR / "generate_license_audit.py").read_text(encoding="utf-8")

        for banned in self.BANNED_TEMPLATE_STRINGS:
            self.assertNotIn(banned.lower(), template_text.lower(), f"leftover '{banned}' in template")
            self.assertNotIn(banned.lower(), generator_text.lower(), f"leftover '{banned}' in generator")

        self.assertIn("{{VERSION}}", template_text)
        self.assertIn("{{DATE}}", template_text)
        self.assertIn("{{DATA_JSON}}", template_text)
        self.assertIn("{{VERSION}}", generator_text)
        self.assertIn("{{DATE}}", generator_text)
        self.assertIn("vargo-third-party-licenses.csv", template_text)
        self.assertIn("vargo-third-party-licenses.json", template_text)
        self.assertNotIn("M14 19H35V25H27.5V45H21.5V25H14V19Z", template_text)


if __name__ == "__main__":
    unittest.main()
