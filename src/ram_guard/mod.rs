//! Live RAM Guard: dynamically paces concurrent `rustc` / `build.rs` jobs based on free RAM.

pub mod lock;
pub mod mem_probe;

use crate::cas::link::ensure_secure_dir;
use lock::{try_lock_slot, SlotLock};
use mem_probe::{probe_mem_mb, MemInfo};
use std::path::Path;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RamConfig {
    pub reserve_mb: u64,
    pub per_job_mb: u64,
    pub max_jobs: usize,
}

impl RamConfig {
    pub fn from_env() -> Self {
        let cpus = thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        Self {
            reserve_mb: env_u64("VARGO_RAM_RESERVE_MB", 2048),
            per_job_mb: env_u64("VARGO_RAM_PER_JOB_MB", 768).max(64),
            max_jobs: env_u64("VARGO_MAX_JOBS", cpus as u64).clamp(1, 32) as usize,
        }
    }
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}

/// Computes how many concurrent compiler slots are allowed for `avail_mb` free RAM.
/// Always returns at least `1` so slot `0` can never deadlock under zero free RAM.
pub fn allowed_slots_for(avail_mb: u64, cfg: RamConfig) -> usize {
    let headroom = avail_mb.saturating_sub(cfg.reserve_mb);
    let raw = (headroom / cfg.per_job_mb.max(1)) as usize;
    raw.clamp(1, cfg.max_jobs.max(1))
}

/// Computes allowed slots using the live host memory probe.
pub fn allowed_slots(cfg: RamConfig) -> usize {
    allowed_slots_for(probe_mem_mb().avail_mb, cfg)
}

/// RAII guard holding one RAM Guard slot lock; automatically released on drop or process exit.
pub struct RamSlotGuard {
    _lock: Option<SlotLock>,
    slot: usize,
}

impl RamSlotGuard {
    pub fn slot(&self) -> usize {
        self.slot
    }
}

/// Acquires a RAM Guard slot using the live OS memory probe.
pub fn acquire_slot(cas_dir: &Path, cfg: RamConfig) -> RamSlotGuard {
    acquire_slot_with_probe(cas_dir, cfg, probe_mem_mb)
}

/// Acquires a RAM Guard slot using a custom memory probe (useful for deterministic tests).
pub fn acquire_slot_with_probe<F>(cas_dir: &Path, cfg: RamConfig, probe: F) -> RamSlotGuard
where
    F: Fn() -> MemInfo,
{
    let locks_dir = cas_dir.join("locks");
    if ensure_secure_dir(&locks_dir).is_err() {
        return RamSlotGuard {
            _lock: None,
            slot: 0,
        };
    }

    let mut consecutive_io_errors = 0u32;
    loop {
        let slots = allowed_slots_for(probe().avail_mb, cfg);
        for slot in 0..slots {
            match try_lock_slot(&locks_dir, slot) {
                Ok(Some(lock)) => {
                    return RamSlotGuard {
                        _lock: Some(lock),
                        slot,
                    };
                }
                Ok(None) => {
                    consecutive_io_errors = 0;
                }
                Err(_) => {
                    consecutive_io_errors += 1;
                    if consecutive_io_errors >= 5 {
                        return RamSlotGuard {
                            _lock: None,
                            slot: 0,
                        };
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
}
