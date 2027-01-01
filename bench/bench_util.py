"""Shared measurement helpers for the Rust vs Blood Fast Builder benchmark."""

from __future__ import annotations

import os
import re
import subprocess
import threading
import time
from pathlib import Path


def build_env() -> dict[str, str]:
    env = os.environ.copy()
    scratch = env.get("KIROCREW_SCRATCH", "")
    extra = []
    if scratch:
        extra.append(f"{scratch}/bin")
        extra.append(f"{scratch}/blood")
    env["PATH"] = ":".join(extra + [env.get("PATH", "")])
    return env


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
    m = re.search(r"hits=(\d+)\s+misses=(\d+)\s+linker=(\S+).*ram_slots=(\d+)", stderr)
    if not m:
        return {"hits": 0, "misses": 0, "linker": "unknown", "ram_slots": 0}
    return {
        "hits": int(m.group(1)),
        "misses": int(m.group(2)),
        "linker": m.group(3),
        "ram_slots": int(m.group(4)),
    }
