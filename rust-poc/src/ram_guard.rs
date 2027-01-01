//! Live /proc/meminfo RAM Guard using POSIX flock slots (zero external crates).

use std::fs::{self, File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::thread;
use std::time::Duration;

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

pub struct RamSlotGuard {
    _file: File,
}

#[derive(Clone, Copy, Debug)]
pub struct RamConfig {
    pub reserve_mb: u64,
    pub per_job_mb: u64,
    pub max_jobs: u64,
}

impl RamConfig {
    pub fn from_env() -> Self {
        let reserve_mb = env_u64("RFB_RAM_RESERVE_MB", 1024);
        let per_job_mb = env_u64("RFB_PER_JOB_MB", 450).max(64);
        let cpus = thread::available_parallelism()
            .map(|n| n.get() as u64)
            .unwrap_or(4);
        let max_jobs = env_u64("RFB_MAX_JOBS", cpus).max(1);
        Self {
            reserve_mb,
            per_job_mb,
            max_jobs,
        }
    }
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}

/// Returns `(mem_total_mb, mem_available_mb)` from `/proc/meminfo`.
pub fn read_mem_mb() -> (u64, u64) {
    let text = match fs::read_to_string("/proc/meminfo") {
        Ok(s) => s,
        Err(_) => return (8192, 4096),
    };
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = parse_kb(rest);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = parse_kb(rest);
        }
    }
    (total_kb / 1024, avail_kb / 1024)
}

fn parse_kb(s: &str) -> u64 {
    s.split_whitespace()
        .next()
        .and_then(|t| t.parse::<u64>().ok())
        .unwrap_or(0)
}

/// Dynamically computes how many concurrent `rustc` jobs fit inside current free RAM.
pub fn allowed_slots(cfg: RamConfig) -> u64 {
    let (_, avail_mb) = read_mem_mb();
    let usable = avail_mb.saturating_sub(cfg.reserve_mb);
    let slots = usable / cfg.per_job_mb;
    slots.clamp(1, cfg.max_jobs)
}

/// Blocks until a RAM-permitted slot lock is acquired. Never deadlocks (slot 0 always allowed).
pub fn acquire_slot(cas_dir: &Path, cfg: RamConfig) -> Option<RamSlotGuard> {
    let lock_dir = cas_dir.join("locks");
    let _ = fs::create_dir_all(&lock_dir);

    loop {
        let limit = allowed_slots(cfg);
        for slot in 0..limit {
            let path = lock_dir.join(format!("slot_{slot}.lock"));
            let Ok(file) = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path)
            else {
                continue;
            };
            let rc = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
            if rc == 0 {
                return Some(RamSlotGuard { _file: file });
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}
