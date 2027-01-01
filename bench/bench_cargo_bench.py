"""Benchmarks `cargo bench` (opt-level=3 release codegen + execution) across Vanilla, Rust POC, and Blood POC."""

from __future__ import annotations

import re
import shutil
from pathlib import Path

from bench_util import dir_disk_usage, parse_rfb_summary, run_measured


def extract_bench_accs(stdout: str) -> dict[str, str]:
    accs: dict[str, str] = {}
    for m in re.finditer(r"(bench_\w+):.*acc=([0-9a-f]{16})", stdout):
        accs[m.group(1)] = m.group(2)
    return accs


def bench_cargo_bench(
    fixture: Path,
    rfb_rs: Path,
    rfb_blood: Path,
    env: dict[str, str],
    scratch_root: Path,
) -> dict:
    print("[6/6] Running `cargo bench` (opt-level=3) — Vanilla vs Rust POC vs Blood POC...")
    ws_target = fixture / "target"
    results: dict = {}

    # 1. Vanilla `cargo bench` (cold opt-level=3 compile + run 3 bench targets)
    shutil.rmtree(ws_target, ignore_errors=True)
    rc, van_s, van_rss, van_out, van_err = run_measured(["cargo", "bench"], fixture, env)
    assert rc == 0, f"Vanilla cargo bench failed:\n{van_err}"
    expected_accs = extract_bench_accs(van_out)
    assert len(expected_accs) == 3, f"Expected 3 bench targets, got: {expected_accs}\n{van_out}"
    _, van_phys = dir_disk_usage([ws_target])

    # Vanilla `cargo bench --no-run` (cold pure opt-level=3 compile only)
    shutil.rmtree(ws_target, ignore_errors=True)
    rc, van_norun_s, van_norun_rss, _, van_err2 = run_measured(
        ["cargo", "bench", "--no-run"], fixture, env
    )
    assert rc == 0, f"Vanilla cargo bench --no-run failed:\n{van_err2}"

    results["vanilla_cargo"] = {
        "cold_run_s": round(van_s, 3),
        "cold_norun_s": round(van_norun_s, 3),
        "peak_rss_mb": round(max(van_rss, van_norun_rss), 1),
        "target_mb": round(van_phys / (1024 * 1024), 2),
        "bench_targets": len(expected_accs),
    }
    print(
        f"   vanilla cargo bench: cold_run={van_s:.2f}s cold_norun={van_norun_s:.2f}s "
        f"rss={max(van_rss, van_norun_rss):.1f}MB disk={van_phys/1048576:.1f}MB"
    )

    # 2. Rust POC and Blood POC (`bench` subcommand)
    for label, binary in [("rust_poc", rfb_rs), ("blood_poc", rfb_blood)]:
        cas_bench = scratch_root / f"cas_bench_{label}"

        # Cold `bench` (opt-level=3 + wild linker + Hardlink CAS + execute 3 benches)
        shutil.rmtree(ws_target, ignore_errors=True)
        rc, cold_s, cold_rss, cold_out, cold_err = run_measured(
            [str(binary), "bench", "--cas", str(cas_bench)], fixture, env
        )
        assert rc == 0, f"{label} bench cold failed:\n{cold_err}"
        assert extract_bench_accs(cold_out) == expected_accs, f"{label} cold bench checksum mismatch"
        cold_meta = parse_rfb_summary(cold_err)
        _, phys_bytes = dir_disk_usage([ws_target, cas_bench])

        # Warm clean `bench` (rm -rf target -> 100% CAS hardlink hits + execute 3 benches)
        shutil.rmtree(ws_target, ignore_errors=True)
        rc, warm_s, warm_rss, warm_out, warm_err = run_measured(
            [str(binary), "bench", "--cas", str(cas_bench)], fixture, env
        )
        assert rc == 0, f"{label} bench warm failed:\n{warm_err}"
        assert extract_bench_accs(warm_out) == expected_accs, f"{label} warm bench checksum mismatch"
        warm_meta = parse_rfb_summary(warm_err)

        # Warm clean `bench --no-run` (pure opt-level=3 cache restore speed)
        shutil.rmtree(ws_target, ignore_errors=True)
        rc, warm_norun_s, warm_norun_rss, _, warm_err2 = run_measured(
            [str(binary), "bench", "--cas", str(cas_bench), "--no-run"], fixture, env
        )
        assert rc == 0, f"{label} bench --no-run warm failed:\n{warm_err2}"
        warm_norun_meta = parse_rfb_summary(warm_err2)

        results[label] = {
            "cold_run_s": round(cold_s, 3),
            "cold_rss_mb": round(cold_rss, 1),
            "cold_misses": cold_meta["misses"],
            "linker": cold_meta["linker"],
            "warm_clean_run_s": round(warm_s, 3),
            "warm_clean_norun_s": round(warm_norun_s, 3),
            "warm_rss_mb": round(warm_rss, 1),
            "warm_norun_rss_mb": round(warm_norun_rss, 1),
            "warm_hits": warm_meta["hits"],
            "warm_norun_hits": warm_norun_meta["hits"],
            "target_plus_cas_phys_mb": round(phys_bytes / (1024 * 1024), 2),
        }
        print(
            f"   {label} bench: cold_run={cold_s:.2f}s warm_run={warm_s:.2f}s "
            f"warm_norun={warm_norun_s:.2f}s (hits={warm_meta['hits']}) disk={phys_bytes/1048576:.1f}MB"
        )

    return results
