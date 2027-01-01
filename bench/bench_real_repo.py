#!/usr/bin/env python3
"""Real-world OSS repo benchmark (BurntSushi/ripgrep, 62 crates) for Vanilla Cargo vs Rust POC vs Blood POC."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from bench_util import build_env, dir_disk_usage, parse_rfb_summary, run_measured

ROOT = Path("/home/kirocrew/workplace/Test/OSS/compiler")
RFB_RS = ROOT / "rust-poc" / "target" / "release" / "rfb-rs"
RFB_BLOOD = ROOT / "blood-poc" / "target" / "rfb-blood"
OUT_JSON = ROOT / "bench" / "real_repo_results.json"


def verify_rg(repo: Path, profile: str) -> str:
    rg = repo / "target" / profile / "rg"
    assert rg.exists(), f"Missing rg binary at {rg}"
    ver = subprocess.check_output([str(rg), "--version"], text=True).splitlines()[0].strip()
    hit = subprocess.check_output(
        [str(rg), "fn main", str(repo / "crates" / "core" / "main.rs")], text=True
    ).strip()
    assert "fn main" in hit, f"Unexpected rg search output: {hit}"
    return ver


def ensure_ripgrep(env: dict[str, str]) -> Path:
    scratch = Path(env.get("KIROCREW_SCRATCH", tempfile.gettempdir()))
    repo = scratch / "ripgrep"
    if not (repo / "Cargo.toml").exists():
        subprocess.run(
            ["git", "clone", "--depth", "1", "https://github.com/BurntSushi/ripgrep.git", str(repo)],
            env=env,
            check=True,
        )
        subprocess.run(["cargo", "fetch", "--locked"], cwd=str(repo), env=env, check=True)
    return repo


def run_profile_suite(repo: Path, profile: str, extra_args: list[str], env: dict[str, str], scratch: Path) -> dict:
    print(f"\n=== ripgrep ({profile} profile) ===")
    ws_target = repo / "target"
    res: dict = {}

    # 1. Vanilla cargo
    shutil.rmtree(ws_target, ignore_errors=True)
    rc, van_s, van_rss, _, van_err = run_measured(["cargo", "build", "--offline", *extra_args], repo, env)
    assert rc == 0, f"Vanilla ripgrep ({profile}) failed:\n{van_err}"
    ver = verify_rg(repo, profile)
    _, van_phys = dir_disk_usage([ws_target])
    res["vanilla_cargo"] = {
        "cold_s": round(van_s, 3),
        "peak_rss_mb": round(van_rss, 1),
        "target_mb": round(van_phys / (1024 * 1024), 2),
        "rg_version": ver,
    }
    print(f"  vanilla:   cold={van_s:.2f}s rss={van_rss:.1f}MB disk={van_phys/1048576:.1f}MB ({ver})")

    # 2. Rust POC and Blood POC
    for label, binary in [("rust_poc", RFB_RS), ("blood_poc", RFB_BLOOD)]:
        cas_dir = scratch / f"cas_{profile}_{label}"
        shutil.rmtree(ws_target, ignore_errors=True)
        rc, cold_s, cold_rss, _, cold_err = run_measured(
            [str(binary), "build", "--cas", str(cas_dir), "--offline", *extra_args], repo, env
        )
        assert rc == 0, f"{label} ({profile}) cold failed:\n{cold_err}"
        assert verify_rg(repo, profile) == ver
        cold_meta = parse_rfb_summary(cold_err)
        _, phys_bytes = dir_disk_usage([ws_target, cas_dir])

        # Warm clean rebuild (rm -rf target -> CAS hardlink hits)
        shutil.rmtree(ws_target, ignore_errors=True)
        rc, warm_s, warm_rss, _, warm_err = run_measured(
            [str(binary), "build", "--cas", str(cas_dir), "--offline", *extra_args], repo, env
        )
        assert rc == 0, f"{label} ({profile}) warm failed:\n{warm_err}"
        assert verify_rg(repo, profile) == ver
        warm_meta = parse_rfb_summary(warm_err)

        res[label] = {
            "cold_s": round(cold_s, 3),
            "cold_rss_mb": round(cold_rss, 1),
            "cold_misses": cold_meta["misses"],
            "linker": cold_meta["linker"],
            "warm_clean_s": round(warm_s, 3),
            "warm_rss_mb": round(warm_rss, 1),
            "warm_hits": warm_meta["hits"],
            "warm_misses": warm_meta["misses"],
            "target_plus_cas_phys_mb": round(phys_bytes / (1024 * 1024), 2),
        }
        print(
            f"  {label:9s}: cold={cold_s:.2f}s (rss={cold_rss:.0f}MB) "
            f"warm_clean={warm_s:.2f}s (hits={warm_meta['hits']}/{warm_meta['hits']+warm_meta['misses']}, rss={warm_rss:.0f}MB) "
            f"disk={phys_bytes/1048576:.1f}MB"
        )

    return res


def run_dedup_and_ram(repo: Path, env: dict[str, str], scratch: Path) -> dict:
    print("\n=== ripgrep Disk Dedup (3x debug target) & RAM Guard ===")
    cas_dedup = scratch / "cas_rg_dedup"
    targets = [scratch / f"rg_target_{i}" for i in range(3)]
    for t in targets:
        shutil.rmtree(t, ignore_errors=True)
        rc, _, _, _, err = run_measured(
            [str(RFB_BLOOD), "build", "--cas", str(cas_dedup), "--offline", "--target-dir", str(t)],
            repo,
            env,
        )
        assert rc == 0, f"ripgrep dedup build failed:\n{err}"
    log_3, phys_3 = dir_disk_usage(targets + [cas_dedup])
    saved_pct = (1.0 - (phys_3 / log_3)) * 100.0 if log_3 > 0 else 0.0
    print(f"  3x target + CAS: logical={log_3/1048576:.1f}MB physical={phys_3/1048576:.1f}MB saved={saved_pct:.1f}%")

    # RAM Guard on release build (unbounded vs RFB_MAX_JOBS=2)
    ws_target = repo / "target"
    shutil.rmtree(ws_target, ignore_errors=True)
    rc, unb_s, unb_rss, _, err = run_measured(["cargo", "build", "--offline", "--release"], repo, env)
    assert rc == 0, f"ripgrep unbounded release failed:\n{err}"

    guarded_env = env.copy()
    guarded_env["RFB_MAX_JOBS"] = "2"
    cas_ram = scratch / "cas_rg_ram"
    shutil.rmtree(ws_target, ignore_errors=True)
    rc, grd_s, grd_rss, _, err = run_measured(
        [str(RFB_BLOOD), "build", "--cas", str(cas_ram), "--offline", "--release"], repo, guarded_env
    )
    assert rc == 0, f"ripgrep guarded release failed:\n{err}"
    red_pct = (1.0 - (grd_rss / unb_rss)) * 100.0 if unb_rss > 0 else 0.0
    print(f"  RAM guard (release): unbounded={unb_rss:.0f}MB ({unb_s:.2f}s) -> guarded_2slots={grd_rss:.0f}MB ({grd_s:.2f}s), -{red_pct:.1f}%")

    return {
        "disk_dedup_3x": {
            "logical_mb": round(log_3 / (1024 * 1024), 2),
            "physical_mb": round(phys_3 / (1024 * 1024), 2),
            "saved_pct": round(saved_pct, 1),
        },
        "ram_guard_release": {
            "unbounded_peak_rss_mb": round(unb_rss, 1),
            "unbounded_s": round(unb_s, 3),
            "guarded_2slots_peak_rss_mb": round(grd_rss, 1),
            "guarded_2slots_s": round(grd_s, 3),
            "rss_reduction_pct": round(red_pct, 1),
        },
    }


def main() -> None:
    env = build_env()
    repo = ensure_ripgrep(env)
    scratch = Path(tempfile.mkdtemp(prefix="rfb_rg_", dir=env.get("KIROCREW_SCRATCH", None)))
    try:
        report = {
            "repo": "BurntSushi/ripgrep",
            "crate_count": 62,
            "debug": run_profile_suite(repo, "debug", [], env, scratch),
            "release": run_profile_suite(repo, "release", ["--release"], env, scratch),
            **run_dedup_and_ram(repo, env, scratch),
        }
        OUT_JSON.write_text(json.dumps(report, indent=2) + "\n")
        print("\n=== REAL REPO BENCHMARK COMPLETE ===")
        print(json.dumps(report, indent=2))
    finally:
        shutil.rmtree(scratch, ignore_errors=True)
        shutil.rmtree(repo / "target", ignore_errors=True)


if __name__ == "__main__":
    main()
