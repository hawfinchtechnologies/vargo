#!/usr/bin/env python3
"""End-to-end benchmark comparing Vanilla Cargo, Rust POC (rfb-rs), and Blood POC (rfb-blood)."""

from __future__ import annotations

import json
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from bench_cargo_bench import bench_cargo_bench
from bench_util import (
    build_env,
    count_loc,
    dir_disk_usage,
    measure_single_rss_kb,
    parse_rfb_summary,
    run_measured,
    verify_fixture_bin,
)

ROOT = Path("/home/kirocrew/workplace/Test/OSS/compiler")
RUST_POC = ROOT / "rust-poc"
BLOOD_POC = ROOT / "blood-poc"
FIXTURE = ROOT / "fixture-ws"
RESULTS_PATH = ROOT / "bench" / "results.json"

RFB_RS = RUST_POC / "target" / "release" / "rfb-rs"
RFB_BLOOD = BLOOD_POC / "target" / "rfb-blood"


def bench_tool_builds(env: dict[str, str]) -> dict:
    print("[1/6] Benchmarking tool builds (Rust POC vs Blood POC)...")
    rust_target = RUST_POC / "target"
    if rust_target.exists():
        shutil.rmtree(rust_target)
    rc, rs_clean_s, rs_build_rss, _, err = run_measured(
        ["cargo", "build", "--release"], RUST_POC, env
    )
    assert rc == 0, f"Rust build failed: {err}"

    main_rs = RUST_POC / "src" / "main.rs"
    orig_rs = main_rs.read_text()
    main_rs.write_text(orig_rs + "\n// bench_touch\n")
    rc, rs_inc_s, _, _, err = run_measured(["cargo", "build", "--release"], RUST_POC, env)
    main_rs.write_text(orig_rs)
    assert rc == 0, f"Rust inc build failed: {err}"
    subprocess.run(
        ["cargo", "build", "--release"],
        cwd=str(RUST_POC),
        env=env,
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )

    blood_db = Path(
        tempfile.mkdtemp(prefix="blood_clean_db_", dir=env.get("KIROCREW_SCRATCH", None))
    )
    (BLOOD_POC / "target").mkdir(exist_ok=True)
    if RFB_BLOOD.exists():
        RFB_BLOOD.unlink()
    rc, bl_clean_s, bl_build_rss, _, err = run_measured(
        ["blood", "--db", str(blood_db), "build", "--release", "--lto", "thin", "-o", str(RFB_BLOOD)],
        BLOOD_POC,
        env,
    )
    assert rc == 0, f"Blood clean build failed: {err}"

    main_bl = BLOOD_POC / "src" / "main.blood"
    orig_bl = main_bl.read_text()
    main_bl.write_text(orig_bl + "\n// bench_touch\n")
    rc, bl_inc_s, _, _, err = run_measured(
        ["blood", "--db", str(blood_db), "build", "--release", "--lto", "thin", "-o", str(RFB_BLOOD)],
        BLOOD_POC,
        env,
    )
    main_bl.write_text(orig_bl)
    assert rc == 0, f"Blood inc build failed: {err}"
    subprocess.run(
        ["blood", "--db", str(blood_db), "build", "--release", "--lto", "thin", "-o", str(RFB_BLOOD)],
        cwd=str(BLOOD_POC),
        env=env,
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    shutil.rmtree(blood_db, ignore_errors=True)

    return {
        "rust": {
            "loc": count_loc(RUST_POC / "src", ".rs"),
            "clean_build_s": round(rs_clean_s, 3),
            "inc_build_s": round(rs_inc_s, 3),
            "build_peak_rss_mb": round(rs_build_rss, 1),
            "binary_kb": round(RFB_RS.stat().st_size / 1024.0, 1),
        },
        "blood": {
            "loc": count_loc(BLOOD_POC / "src", ".blood"),
            "clean_build_s": round(bl_clean_s, 3),
            "inc_build_s": round(bl_inc_s, 3),
            "build_peak_rss_mb": round(bl_build_rss, 1),
            "binary_kb": round(RFB_BLOOD.stat().st_size / 1024.0, 1),
        },
    }


def bench_micro(env: dict[str, str], scratch_root: Path) -> dict:
    print("[2/6] Running wrapper micro-benchmarks (200x spawn + 160MB BLAKE2b hash)...")
    res = {}
    blob_dir = scratch_root / "hash_corpus"
    blob_dir.mkdir(parents=True, exist_ok=True)
    chunk = (b"rfb-benchmark-artifact-block-0123456789abcdef" * 47000)[: 2 * 1024 * 1024]
    for i in range(16):
        (blob_dir / f"libcrate_{i:02d}.rlib").write_bytes(bytes([i]) + chunk[1:])

    for name, binary in [("rust", RFB_RS), ("blood", RFB_BLOOD)]:
        subprocess.run([str(binary), "noop"], env=env, check=True)
        samples_ms = []
        for _ in range(200):
            t0 = time.perf_counter()
            subprocess.run([str(binary), "noop"], env=env, check=True)
            samples_ms.append((time.perf_counter() - t0) * 1000.0)

        max_rss_kb = measure_single_rss_kb([str(binary), "bench-hash", str(blob_dir), "1"], env)
        out = subprocess.check_output(
            [str(binary), "bench-hash", str(blob_dir), "5"], env=env, text=True
        ).strip()
        m_ms = re.search(r"time_ms=([0-9.]+)", out)
        m_bytes = re.search(r"total_bytes=([0-9]+)", out)
        m_dig = re.search(r"digest_prefix=([0-9a-f]+)", out)
        hash_ms = float(m_ms.group(1)) if m_ms else 0.0
        total_mb = (int(m_bytes.group(1)) / (1024 * 1024)) if m_bytes else 0.0
        mb_per_s = (total_mb / (hash_ms / 1000.0)) if hash_ms > 0 else 0.0

        res[name] = {
            "spawn_median_ms": round(statistics.median(samples_ms), 3),
            "spawn_mean_ms": round(statistics.mean(samples_ms), 3),
            "spawn_total_200_ms": round(sum(samples_ms), 1),
            "wrapper_rss_mb": round(max_rss_kb / 1024.0, 2),
            "hash_160mb_ms": round(hash_ms, 2),
            "hash_mb_s": round(mb_per_s, 1),
            "digest_prefix": m_dig.group(1) if m_dig else "",
        }
    assert res["rust"]["digest_prefix"] == res["blood"]["digest_prefix"], "Digest mismatch!"
    return res


def bench_workspace(env: dict[str, str], scratch_root: Path) -> dict:
    print("[3/6] Running 16-crate workspace builds (Vanilla vs Rust POC vs Blood POC)...")
    ws_target = FIXTURE / "target"
    results = {}

    if ws_target.exists():
        shutil.rmtree(ws_target)
    rc, van_s, van_rss, _, err = run_measured(["cargo", "build"], FIXTURE, env)
    assert rc == 0, f"Vanilla cargo build failed:\n{err}"
    expected_ck = verify_fixture_bin(ws_target, None)
    _, van_phys = dir_disk_usage([ws_target])
    results["vanilla_cargo"] = {
        "cold_s": round(van_s, 3),
        "peak_rss_mb": round(van_rss, 1),
        "target_mb": round(van_phys / (1024 * 1024), 2),
        "checksum": expected_ck,
    }
    print(f"   vanilla cargo: cold={van_s:.2f}s rss={van_rss:.1f}MB disk={van_phys/1048576:.1f}MB")

    for label, binary in [("rust_poc", RFB_RS), ("blood_poc", RFB_BLOOD)]:
        cas_std = scratch_root / f"cas_std_{label}"
        cas_fast = scratch_root / f"cas_fast_{label}"

        shutil.rmtree(ws_target, ignore_errors=True)
        rc, cold_s, cold_rss, _, err_cold = run_measured(
            [str(binary), "build", "--cas", str(cas_std)], FIXTURE, env
        )
        assert rc == 0, f"{label} cold failed:\n{err_cold}"
        verify_fixture_bin(ws_target, expected_ck)
        cold_meta = parse_rfb_summary(err_cold)
        _, std_phys = dir_disk_usage([ws_target, cas_std])

        shutil.rmtree(ws_target)
        rc, warm_s, warm_rss, _, err_warm = run_measured(
            [str(binary), "build", "--cas", str(cas_std)], FIXTURE, env
        )
        assert rc == 0, f"{label} warm failed:\n{err_warm}"
        verify_fixture_bin(ws_target, expected_ck)
        warm_meta = parse_rfb_summary(err_warm)

        shutil.rmtree(ws_target)
        rc, fast_cold_s, fast_cold_rss, _, err_fc = run_measured(
            [str(binary), "build", "--cas", str(cas_fast), "--fast-dev"], FIXTURE, env
        )
        assert rc == 0, f"{label} fast-dev cold failed:\n{err_fc}"
        verify_fixture_bin(ws_target, expected_ck)
        _, fast_phys = dir_disk_usage([ws_target, cas_fast])

        shutil.rmtree(ws_target)
        rc, fast_warm_s, fast_warm_rss, _, err_fw = run_measured(
            [str(binary), "build", "--cas", str(cas_fast), "--fast-dev"], FIXTURE, env
        )
        assert rc == 0, f"{label} fast-dev warm failed:\n{err_fw}"
        verify_fixture_bin(ws_target, expected_ck)
        fw_meta = parse_rfb_summary(err_fw)

        results[label] = {
            "cold_s": round(cold_s, 3),
            "cold_rss_mb": round(cold_rss, 1),
            "cold_misses": cold_meta["misses"],
            "linker": cold_meta["linker"],
            "warm_clean_s": round(warm_s, 3),
            "warm_rss_mb": round(warm_rss, 1),
            "warm_hits": warm_meta["hits"],
            "std_target_plus_cas_phys_mb": round(std_phys / (1024 * 1024), 2),
            "fast_dev_cold_s": round(fast_cold_s, 3),
            "fast_dev_cold_rss_mb": round(fast_cold_rss, 1),
            "fast_dev_warm_s": round(fast_warm_s, 3),
            "fast_dev_warm_hits": fw_meta["hits"],
            "fast_dev_phys_mb": round(fast_phys / (1024 * 1024), 2),
        }
        print(
            f"   {label}: cold={cold_s:.2f}s warm_clean={warm_s:.2f}s (hits={warm_meta['hits']}) "
            f"fast_cold={fast_cold_s:.2f}s fast_warm={fast_warm_s:.2f}s disk={fast_phys/1048576:.1f}MB"
        )

    return results


def bench_disk_dedup(env: dict[str, str], scratch_root: Path) -> dict:
    print("[4/6] Measuring Hardlink CAS disk dedup across 3 target dirs...")
    cas_dir = scratch_root / "cas_dedup"
    targets = [scratch_root / f"target_copy_{i}" for i in range(3)]
    for t in targets:
        shutil.rmtree(t, ignore_errors=True)
        rc, _, _, _, err = run_measured(
            [str(RFB_BLOOD), "build", "--cas", str(cas_dir), "--target-dir", str(t)],
            FIXTURE,
            env,
        )
        assert rc == 0, f"Dedup build {t} failed:\n{err}"

    logical_3, physical_3 = dir_disk_usage(targets + [cas_dir])
    t0_log, _ = dir_disk_usage([targets[0]])
    saved_pct = (1.0 - (physical_3 / logical_3)) * 100.0 if logical_3 > 0 else 0.0

    rs_stat = subprocess.check_output(
        [str(RFB_RS), "stats", *[str(t) for t in targets], str(cas_dir)], env=env, text=True
    ).strip()
    bl_stat = subprocess.check_output(
        [str(RFB_BLOOD), "stats", *[str(t) for t in targets], str(cas_dir)], env=env, text=True
    ).strip()
    assert rs_stat == bl_stat, f"Stats mismatch:\n{rs_stat}\n{bl_stat}"

    return {
        "copies": 3,
        "single_target_mb": round(t0_log / (1024 * 1024), 2),
        "logical_3x_plus_cas_mb": round(logical_3 / (1024 * 1024), 2),
        "physical_3x_plus_cas_mb": round(physical_3 / (1024 * 1024), 2),
        "saved_pct": round(saved_pct, 1),
        "stats_cli_line": bl_stat,
    }


def bench_ram_guard(env: dict[str, str], scratch_root: Path) -> dict:
    print("[5/6] Measuring live RAM Guard throttling (unbounded vs RFB_MAX_JOBS=2)...")
    ws_target = FIXTURE / "target"

    shutil.rmtree(ws_target, ignore_errors=True)
    rc, unb_s, unb_rss, _, err = run_measured(["cargo", "build"], FIXTURE, env)
    assert rc == 0, f"Unbounded build failed:\n{err}"

    guarded_env = env.copy()
    guarded_env["RFB_MAX_JOBS"] = "2"

    shutil.rmtree(ws_target, ignore_errors=True)
    cas_ram = scratch_root / "cas_ram_guard"
    rc, grd_s, grd_rss, _, err = run_measured(
        [str(RFB_BLOOD), "build", "--cas", str(cas_ram)], FIXTURE, guarded_env
    )
    assert rc == 0, f"Blood RAM-guarded build failed:\n{err}"

    shutil.rmtree(ws_target, ignore_errors=True)
    cas_ram_rs = scratch_root / "cas_ram_guard_rs"
    rc, grd_rs_s, grd_rs_rss, _, err = run_measured(
        [str(RFB_RS), "build", "--cas", str(cas_ram_rs)], FIXTURE, guarded_env
    )
    assert rc == 0, f"Rust RAM-guarded build failed:\n{err}"

    rss_reduction_pct = (1.0 - (grd_rss / unb_rss)) * 100.0 if unb_rss > 0 else 0.0
    return {
        "unbounded_peak_rss_mb": round(unb_rss, 1),
        "unbounded_s": round(unb_s, 3),
        "blood_guarded_2slots_rss_mb": round(grd_rss, 1),
        "blood_guarded_2slots_s": round(grd_s, 3),
        "rust_guarded_2slots_rss_mb": round(grd_rs_rss, 1),
        "rust_guarded_2slots_s": round(grd_rs_s, 3),
        "rss_reduction_pct": round(rss_reduction_pct, 1),
    }


def main() -> None:
    env = build_env()
    if not FIXTURE.exists():
        subprocess.run([sys.executable, str(ROOT / "bench" / "gen_fixture.py")], check=True)

    scratch_base = Path(env.get("KIROCREW_SCRATCH", tempfile.gettempdir()))
    scratch_root = Path(tempfile.mkdtemp(prefix="rfb_bench_", dir=str(scratch_base)))
    try:
        report = {
            "tool_builds": bench_tool_builds(env),
            "micro": bench_micro(env, scratch_root),
            "workspace_16crates": bench_workspace(env, scratch_root),
            "disk_dedup_3x": bench_disk_dedup(env, scratch_root),
            "ram_guard": bench_ram_guard(env, scratch_root),
            "cargo_bench_opt3": bench_cargo_bench(FIXTURE, RFB_RS, RFB_BLOOD, env, scratch_root),
        }
        RESULTS_PATH.write_text(json.dumps(report, indent=2) + "\n")
        print("\n=== BENCHMARK COMPLETE ===")
        print(json.dumps(report, indent=2))
    finally:
        shutil.rmtree(scratch_root, ignore_errors=True)
        shutil.rmtree(FIXTURE / "target", ignore_errors=True)


if __name__ == "__main__":
    main()
