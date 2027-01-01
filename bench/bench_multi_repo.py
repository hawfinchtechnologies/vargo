#!/usr/bin/env python3
"""Multi-repo OSS & incremental edit-rebuild benchmark for vargo."""

from __future__ import annotations

import argparse
import json
import re
import shutil
import statistics
import subprocess
import tempfile
from pathlib import Path

from bench_util import (
    bench_scratch_dir,
    build_env,
    collect_host_metadata,
    dir_disk_usage,
    git_head_sha,
    run_measured,
)

ROOT = Path(__file__).resolve().parent.parent
VARGO = ROOT / "target" / "release" / "vargo"
OUT_JSON = ROOT / "bench" / "multi_repo_results.json"


def require(cond: bool, msg: str) -> None:
    if not cond:
        raise RuntimeError(msg)


def parse_vargo_summary(stderr: str) -> dict:
    m_hits = re.search(r"\bhits=(\d+)", stderr)
    m_misses = re.search(r"\bmisses=(\d+)", stderr)
    m_linker = re.search(r"\blinker=(\S+)", stderr)
    return {
        "hits": int(m_hits.group(1)) if m_hits else 0,
        "misses": int(m_misses.group(1)) if m_misses else 0,
        "linker": m_linker.group(1) if m_linker else "unknown",
    }


def verify_bin(repo: Path, bin_name: str) -> str:
    bin_path = repo / "target" / "debug" / bin_name
    require(bin_path.exists(), f"Missing binary: {bin_path}")
    out = subprocess.check_output([str(bin_path), "--version"], text=True).splitlines()[0].strip()
    require(bool(out), f"Empty --version output from {bin_path}")
    return out


def bench_one_repo(
    name: str,
    repo: Path,
    bin_name: str,
    env: dict[str, str],
    scratch: Path,
    runs: int,
) -> dict:
    meta_raw = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--offline"],
        cwd=str(repo),
        env=env,
        text=True,
    )
    pkg_count = len(json.loads(meta_raw)["packages"])
    commit = git_head_sha(repo)
    print(f"\n=== {name} ({pkg_count} packages, {commit[:10]}, runs={runs}) ===")
    target = repo / "target"

    van_times, van_rss_list = [], []
    def_times, def_rss_list = [], []
    warm_times, warm_rss_list = [], []
    fast_times, fast_rss_list = [], []
    ver = ""
    van_disk = def_disk = fast_disk = 0
    def_meta = warm_meta = {"hits": 0, "misses": 0, "linker": "unknown"}

    for idx in range(runs):
        cas_def = scratch / f"cas_def_{name.replace('/', '_')}_{idx}"
        cas_fast = scratch / f"cas_fast_{name.replace('/', '_')}_{idx}"
        try:
            # 1. Vanilla cargo build (cold)
            shutil.rmtree(target, ignore_errors=True)
            rc, van_s, van_rss, _, err = run_measured(["cargo", "build", "--offline"], repo, env)
            require(rc == 0, f"{name} vanilla failed:\n{err[-600:]}")
            ver = verify_bin(repo, bin_name)
            _, van_disk = dir_disk_usage([target])
            van_times.append(van_s)
            van_rss_list.append(van_rss)

            # 2. vargo build (cold default)
            shutil.rmtree(target, ignore_errors=True)
            rc, def_s, def_rss, _, err = run_measured(
                [str(VARGO), "build", "--cas", str(cas_def), "--offline"], repo, env
            )
            require(rc == 0, f"{name} vargo default cold failed:\n{err[-600:]}")
            require(verify_bin(repo, bin_name) == ver, f"{name} default version mismatch")
            def_meta = parse_vargo_summary(err)
            _, def_disk = dir_disk_usage([target])
            def_times.append(def_s)
            def_rss_list.append(def_rss)

            # 3. vargo build (warm clean: rm -rf target)
            shutil.rmtree(target, ignore_errors=True)
            rc, warm_s, warm_rss, _, err = run_measured(
                [str(VARGO), "build", "--cas", str(cas_def), "--offline"], repo, env
            )
            require(rc == 0, f"{name} vargo warm failed:\n{err[-600:]}")
            require(verify_bin(repo, bin_name) == ver, f"{name} warm version mismatch")
            warm_meta = parse_vargo_summary(err)
            warm_times.append(warm_s)
            warm_rss_list.append(warm_rss)

            # 4. vargo build --fast-dev (cold)
            shutil.rmtree(target, ignore_errors=True)
            rc, fast_s, fast_rss, _, err = run_measured(
                [str(VARGO), "build", "--cas", str(cas_fast), "--fast-dev", "--offline"], repo, env
            )
            require(rc == 0, f"{name} vargo fast-dev failed:\n{err[-600:]}")
            require(verify_bin(repo, bin_name) == ver, f"{name} fast-dev version mismatch")
            _, fast_disk = dir_disk_usage([target])
            fast_times.append(fast_s)
            fast_rss_list.append(fast_rss)
        finally:
            shutil.rmtree(target, ignore_errors=True)
            shutil.rmtree(cas_def, ignore_errors=True)
            shutil.rmtree(cas_fast, ignore_errors=True)

    van_s_med = statistics.median(van_times)
    van_rss_med = statistics.median(van_rss_list)
    def_s_med = statistics.median(def_times)
    def_rss_med = statistics.median(def_rss_list)
    warm_s_med = statistics.median(warm_times)
    warm_rss_med = statistics.median(warm_rss_list)
    fast_s_med = statistics.median(fast_times)
    fast_rss_med = statistics.median(fast_rss_list)

    print(f"  vanilla:        time={van_s_med:5.2f}s | rss={van_rss_med:7.1f} MiB | disk={van_disk/1048576:6.1f} MiB | {ver}")
    print(
        f"  vargo default:  time={def_s_med:5.2f}s | rss={def_rss_med:7.1f} MiB | disk={def_disk/1048576:6.1f} MiB "
        f"| misses={def_meta['misses']} linker={def_meta['linker']}"
    )
    print(
        f"  vargo warm:     time={warm_s_med:5.2f}s | rss={warm_rss_med:7.1f} MiB "
        f"| hits={warm_meta['hits']}/{warm_meta['hits']+warm_meta['misses']} ({van_s_med/max(warm_s_med,0.01):.1f}x)"
    )
    print(f"  vargo fast-dev: time={fast_s_med:5.2f}s | rss={fast_rss_med:7.1f} MiB | disk={fast_disk/1048576:6.1f} MiB")

    return {
        "packages": pkg_count,
        "commit": commit,
        "version": ver,
        "vanilla": {
            "cold_s": round(van_s_med, 3),
            "peak_rss_mib": round(van_rss_med, 1),
            "target_mib": round(van_disk / 1048576, 1),
        },
        "vargo_default_cold": {
            "cold_s": round(def_s_med, 3),
            "peak_rss_mib": round(def_rss_med, 1),
            "target_mib": round(def_disk / 1048576, 1),
            "time_delta_pct": round((def_s_med - van_s_med) / van_s_med * 100.0, 1),
            "rss_delta_pct": round((def_rss_med - van_rss_med) / van_rss_med * 100.0, 1),
            "disk_delta_pct": round((def_disk - van_disk) / van_disk * 100.0, 1),
            "linker": def_meta["linker"],
            "crates_cached": def_meta["misses"],
        },
        "vargo_fast_dev_cold": {
            "cold_s": round(fast_s_med, 3),
            "peak_rss_mib": round(fast_rss_med, 1),
            "target_mib": round(fast_disk / 1048576, 1),
            "time_delta_pct": round((fast_s_med - van_s_med) / van_s_med * 100.0, 1),
            "rss_delta_pct": round((fast_rss_med - van_rss_med) / van_rss_med * 100.0, 1),
            "disk_delta_pct": round((fast_disk - van_disk) / van_disk * 100.0, 1),
        },
        "vargo_warm_clean": {
            "warm_s": round(warm_s_med, 3),
            "peak_rss_mib": round(warm_rss_med, 1),
            "speedup_x": round(van_s_med / max(warm_s_med, 0.001), 1),
            "hits": warm_meta["hits"],
            "misses": warm_meta["misses"],
        },
    }


def bench_incremental_edit(
    repo: Path,
    bin_name: str,
    rel_src: str,
    env: dict[str, str],
    scratch: Path,
    runs: int,
) -> dict:
    """Measures warm 1-line edit rebuild: vanilla incremental vs vargo default vs vargo --strict."""
    src_file = repo / rel_src
    require(src_file.is_file(), f"Missing source file for incremental bench: {src_file}")
    orig_text = src_file.read_text(encoding="utf-8")
    target = repo / "target"
    cas_def = scratch / "cas_inc_default"
    cas_fast = scratch / "cas_inc_fast"
    cas_strict = scratch / "cas_inc_strict"

    print(f"\n=== Incremental 1-line edit rebuild ({rel_src}, runs={runs}) ===")

    def _run_mode(label: str, cmd: list[str]) -> dict:
        shutil.rmtree(target, ignore_errors=True)
        src_file.write_text(orig_text, encoding="utf-8")
        # Prime the workspace target/ (and CAS if vargo).
        rc, _, _, _, err = run_measured(cmd, repo, env)
        require(rc == 0, f"Incremental prime ({label}) failed:\n{err[-600:]}")
        ver = verify_bin(repo, bin_name)

        times, rss_vals = [], []
        last_meta = {"hits": 0, "misses": 0, "linker": "default"}
        for i in range(runs):
            # Modify 1 line in the binary crate so rustc must recompile & relink it.
            src_file.write_text(
                orig_text + f"\n#[allow(dead_code)] const _VARGO_INC_EDIT: usize = {i + 1};\n",
                encoding="utf-8",
            )
            rc, dt, rss, _, err = run_measured(cmd, repo, env)
            require(rc == 0, f"Incremental edit ({label}, run {i + 1}) failed:\n{err[-600:]}")
            require(verify_bin(repo, bin_name) == ver, f"Incremental ({label}) version mismatch")
            times.append(dt)
            rss_vals.append(rss)
            if "hits=" in err:
                last_meta = parse_vargo_summary(err)

        med_s = statistics.median(times)
        med_rss = statistics.median(rss_vals)
        print(f"  {label:20s}: time={med_s:5.3f}s | rss={med_rss:6.1f} MiB")
        return {
            "edit_rebuild_s": round(med_s, 3),
            "peak_rss_mib": round(med_rss, 1),
            "hits": last_meta["hits"],
            "misses": last_meta["misses"],
        }

    try:
        vanilla = _run_mode("vanilla_incremental", ["cargo", "build", "--offline"])
        vargo_def = _run_mode(
            "vargo_default", [str(VARGO), "build", "--cas", str(cas_def), "--offline"]
        )
        vargo_fast = _run_mode(
            "vargo_fast_dev",
            [str(VARGO), "build", "--cas", str(cas_fast), "--fast-dev", "--offline"],
        )
        vargo_strict = _run_mode(
            "vargo_strict", [str(VARGO), "build", "--cas", str(cas_strict), "--strict", "--offline"]
        )
    finally:
        src_file.write_text(orig_text, encoding="utf-8")
        shutil.rmtree(target, ignore_errors=True)
        shutil.rmtree(cas_def, ignore_errors=True)
        shutil.rmtree(cas_fast, ignore_errors=True)
        shutil.rmtree(cas_strict, ignore_errors=True)

    return {
        "repo": "BurntSushi/ripgrep",
        "commit": git_head_sha(repo),
        "edited_file": rel_src,
        "runs": runs,
        "vanilla_incremental": vanilla,
        "vargo_default": vargo_def,
        "vargo_fast_dev": vargo_fast,
        "vargo_strict": vargo_strict,
    }


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description="Multi-repo and incremental edit-rebuild benchmark.")
    parser.add_argument("--runs", type=int, default=1, help="Number of repeats per phase (reports median).")
    args = parser.parse_args(argv)
    require(args.runs >= 1, "--runs must be >= 1")
    require(VARGO.is_file(), f"Missing release binary: {VARGO} (run cargo build --release first)")

    env = build_env()
    scratch_base = bench_scratch_dir(env)
    repos = [
        ("BurntSushi/ripgrep", scratch_base / "ripgrep", "rg"),
        ("sharkdp/fd", scratch_base / "repos" / "fd", "fd"),
        ("sharkdp/hyperfine", scratch_base / "repos" / "hyperfine", "hyperfine"),
        ("ajeetdsouza/zoxide", scratch_base / "repos" / "zoxide", "zoxide"),
    ]
    run_scratch = Path(tempfile.mkdtemp(prefix="vargo_multi_", dir=str(scratch_base)))
    try:
        metadata = collect_host_metadata(ROOT, env)
        metadata["runs"] = args.runs
        repo_results = {}
        for label, path, bin_name in repos:
            require((path / "Cargo.toml").exists(), f"Missing repo: {path}")
            repo_results[label] = bench_one_repo(label, path, bin_name, env, run_scratch, args.runs)

        inc_result = bench_incremental_edit(
            scratch_base / "ripgrep", "rg", "crates/core/main.rs", env, run_scratch, args.runs
        )
        report = {
            "metadata": metadata,
            "repos": repo_results,
            "incremental_1line_edit": inc_result,
        }
        OUT_JSON.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        print("\n=== MULTI-REPO BENCHMARK COMPLETE ===")
        print(json.dumps(report, indent=2))
    finally:
        shutil.rmtree(run_scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
