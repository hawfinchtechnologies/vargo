"""Shared measurement helpers for the Rust vs Blood Fast Builder benchmark."""

from __future__ import annotations

import os
import platform
import re
import subprocess
import tempfile
import threading
import time
from pathlib import Path


def bench_scratch_dir(env: dict[str, str] | None = None) -> Path:
    src = env if env is not None else os.environ
    raw = src.get("VARGO_BENCH_SCRATCH") or src.get("KIROCREW_SCRATCH") or tempfile.gettempdir()
    return Path(raw)


def build_env() -> dict[str, str]:
    env = os.environ.copy()
    scratch = bench_scratch_dir(env)
    extra = []
    for sub in ("bin", "blood"):
        cand = scratch / sub
        if cand.is_dir():
            extra.append(str(cand))
    if extra:
        env["PATH"] = ":".join(extra + [env.get("PATH", "")])
    return env


def git_head_sha(repo: Path) -> str:
    try:
        return subprocess.check_output(
            ["git", "-C", str(repo), "rev-parse", "HEAD"],
            text=True,
            stderr=subprocess.DEVNULL,
        ).strip()
    except (OSError, subprocess.CalledProcessError):
        return "unknown"


def _total_ram_mib() -> float:
    try:
        with open("/proc/meminfo", "r", encoding="utf-8") as f:
            for line in f:
                if line.startswith("MemTotal:"):
                    return round(int(line.split()[1]) / 1024.0, 1)
    except OSError:
        pass
    try:
        pages = os.sysconf("SC_PHYS_PAGES")
        page_size = os.sysconf("SC_PAGE_SIZE")
        return round((pages * page_size) / (1024.0 * 1024.0), 1)
    except (AttributeError, OSError, ValueError):
        return 0.0


def collect_host_metadata(repo: Path | None = None, env: dict[str, str] | None = None) -> dict:
    run_env = env if env is not None else os.environ.copy()

    def _tool_ver(cmd: list[str]) -> str:
        try:
            return subprocess.check_output(cmd, env=run_env, text=True).strip()
        except (OSError, subprocess.CalledProcessError):
            return "unknown"

    meta: dict = {
        "os": platform.system(),
        "arch": platform.machine(),
        "cpu_count": os.cpu_count() or 1,
        "total_ram_mib": _total_ram_mib(),
        "rustc": _tool_ver(["rustc", "--version"]),
        "cargo": _tool_ver(["cargo", "--version"]),
    }
    if repo is not None:
        meta["repo_commit"] = git_head_sha(repo)
    return meta


def proc_tree_rss_kb(root_pid: int) -> int:
    """Sums VmRSS (KB) of root_pid and all descendant processes via /proc."""
    children: dict[int, list[int]] = {}
    rss_map: dict[int, int] = {}
    try:
        entries = os.listdir("/proc")
    except OSError:
        return 0
    for name in entries:
        if not name.isdigit():
            continue
        pid = int(name)
        try:
            with open(f"/proc/{pid}/status", "r", encoding="utf-8", errors="ignore") as f:
                ppid = 0
                rss = 0
                for line in f:
                    if line.startswith("PPid:"):
                        ppid = int(line.split()[1])
                    elif line.startswith("VmRSS:"):
                        rss = int(line.split()[1])
                children.setdefault(ppid, []).append(pid)
                rss_map[pid] = rss
        except OSError:
            continue

    total = 0
    stack = [root_pid]
    seen = set()
    while stack:
        p = stack.pop()
        if p in seen:
            continue
        seen.add(p)
        total += rss_map.get(p, 0)
        stack.extend(children.get(p, []))
    return total


def run_measured(
    cmd: list[str],
    cwd: Path,
    env: dict[str, str],
) -> tuple[int, float, float, str, str]:
    """Runs command and returns (exit_code, elapsed_s, peak_rss_mb, stdout, stderr)."""
    peak_kb = [0]
    done = threading.Event()
    t0 = time.perf_counter()
    proc = subprocess.Popen(
        cmd,
        cwd=str(cwd),
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )

    def sampler() -> None:
        while not done.is_set():
            rss = proc_tree_rss_kb(proc.pid)
            if rss > peak_kb[0]:
                peak_kb[0] = rss
            done.wait(0.02)

    th = threading.Thread(target=sampler, daemon=True)
    th.start()
    out, err = proc.communicate()
    elapsed = time.perf_counter() - t0
    done.set()
    th.join(timeout=1.0)
    return proc.returncode, elapsed, peak_kb[0] / 1024.0, out, err


def measure_single_rss_kb(cmd: list[str], env: dict[str, str]) -> int:
    """Measures child peak RSS via wait4 ru_maxrss (accurate on Linux)."""
    pid = os.fork()
    if pid == 0:
        os.dup2(os.open(os.devnull, os.O_WRONLY), 1)
        os.dup2(os.open(os.devnull, os.O_WRONLY), 2)
        os.execvpe(cmd[0], cmd, env)
    _, _, rusage = os.wait4(pid, 0)
    return int(rusage.ru_maxrss)


def dir_disk_usage(paths: list[Path]) -> tuple[int, int]:
    """Returns (logical_bytes, physical_unique_bytes) across paths."""
    seen: set[tuple[int, int]] = set()
    logical = 0
    physical = 0
    for base in paths:
        if not base.exists():
            continue
        for root, _, files in os.walk(base):
            for fn in files:
                p = os.path.join(root, fn)
                try:
                    st = os.lstat(p)
                except OSError:
                    continue
                logical += st.st_size
                key = (st.st_dev, st.st_ino)
                if key not in seen:
                    seen.add(key)
                    physical += st.st_size
    return logical, physical


def count_loc(src_dir: Path, ext: str) -> dict[str, int]:
    files = sorted(src_dir.glob(f"*{ext}"))
    counts = [sum(1 for _ in f.open("r", encoding="utf-8")) for f in files]
    return {"files": len(files), "lines": sum(counts), "max_file_lines": max(counts, default=0)}


def verify_fixture_bin(target_dir: Path, expected_checksum: str | None) -> str:
    app = target_dir / "debug" / "bench_app"
    assert app.exists(), f"Missing binary {app}"
    out = subprocess.check_output([str(app)], text=True).strip()
    assert out.startswith("fixture_checksum="), f"Unexpected output: {out}"
    if expected_checksum is not None:
        assert out == expected_checksum, f"Checksum mismatch: {out} != {expected_checksum}"
    return out


def parse_rfb_summary(stderr: str) -> dict:
    m_hits = re.search(r"\bhits=(\d+)", stderr)
    m_misses = re.search(r"\bmisses=(\d+)", stderr)
    m_linker = re.search(r"\blinker=(\S+)", stderr)
    m_slots = re.search(r"\bram_slots=(\d+)", stderr)
    return {
        "hits": int(m_hits.group(1)) if m_hits else 0,
        "misses": int(m_misses.group(1)) if m_misses else 0,
        "linker": m_linker.group(1) if m_linker else "unknown",
        "ram_slots": int(m_slots.group(1)) if m_slots else 0,
    }
