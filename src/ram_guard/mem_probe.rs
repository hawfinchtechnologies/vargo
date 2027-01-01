//! Cross-OS available physical memory probe for the Live RAM Guard.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemInfo {
    pub total_mb: u64,
    pub avail_mb: u64,
}

/// Probes total and currently available physical RAM in MiB.
pub fn probe_mem_mb() -> MemInfo {
    #[cfg(target_os = "linux")]
    {
        probe_linux_meminfo()
    }
    #[cfg(target_os = "macos")]
    {
        probe_macos_mem()
    }
    #[cfg(windows)]
    {
        probe_windows_mem()
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        MemInfo {
            total_mb: 8192,
            avail_mb: 4096,
        }
    }
}

/// Parses Linux `/proc/meminfo` text into `(total_mb, avail_mb)`.
pub fn parse_proc_meminfo(content: &str) -> MemInfo {
    let mut total_kb: u64 = 0;
    let mut avail_kb: u64 = 0;
    let mut free_kb: u64 = 0;
    let mut buffers_kb: u64 = 0;
    let mut cached_kb: u64 = 0;

    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(val_s) = parts.next() else { continue };
        let Ok(val) = val_s.parse::<u64>() else {
            continue;
        };
        match key {
            "MemTotal:" => total_kb = val,
            "MemAvailable:" => avail_kb = val,
            "MemFree:" => free_kb = val,
            "Buffers:" => buffers_kb = val,
            "Cached:" => cached_kb = val,
            _ => {}
        }
    }

    if avail_kb == 0 {
        avail_kb = free_kb.saturating_add(buffers_kb).saturating_add(cached_kb);
    }
    MemInfo {
        total_mb: total_kb / 1024,
        avail_mb: avail_kb / 1024,
    }
}

#[cfg(target_os = "linux")]
fn probe_linux_meminfo() -> MemInfo {
    match std::fs::read_to_string("/proc/meminfo") {
        Ok(content) => parse_proc_meminfo(&content),
        Err(_) => MemInfo {
            total_mb: 8192,
            avail_mb: 4096,
        },
    }
}

#[cfg(target_os = "macos")]
fn probe_macos_mem() -> MemInfo {
    let total_bytes = macos_sysctl_u64([libc::CTL_HW, libc::HW_MEMSIZE]).unwrap_or(0);
    let total_mb = total_bytes / (1024 * 1024);
    let avail_mb = macos_mach_avail_mb().unwrap_or(total_mb / 2);
    MemInfo { total_mb, avail_mb }
}

#[cfg(target_os = "macos")]
fn macos_sysctl_u64(mut mib: [libc::c_int; 2]) -> Option<u64> {
    let mut val: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: `mib` is a valid 2-element sysctl MIB; `val` and `len` are valid writable pointers.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut val as *mut u64).cast::<libc::c_void>(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        Some(val)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn macos_mach_avail_mb() -> Option<u64> {
    let mut vm_stat: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = (std::mem::size_of::<libc::vm_statistics64>()
        / std::mem::size_of::<libc::integer_t>())
        as libc::mach_msg_type_number_t;

    // SAFETY: POSIX `sysconf(_SC_PAGESIZE)` and Mach `host_statistics64` with valid out-pointers.
    let page_size: u64 = unsafe {
        let ps = libc::sysconf(libc::_SC_PAGESIZE);
        if ps > 0 {
            ps as u64
        } else {
            4096
        }
    };
    unsafe {
        let host = libc::mach_host_self();
        let rc = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            (&mut vm_stat as *mut libc::vm_statistics64).cast::<libc::integer_t>(),
            &mut count,
        );
        if rc != libc::KERN_SUCCESS {
            return None;
        }
    }
    let avail_pages = (vm_stat.free_count as u64).saturating_add(vm_stat.inactive_count as u64);
    let avail_bytes = avail_pages.saturating_mul(page_size);
    Some(avail_bytes / (1024 * 1024))
}

#[cfg(windows)]
fn probe_windows_mem() -> MemInfo {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    // SAFETY: `status.dwLength` is initialized to the struct size and `&mut status` is valid.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok != 0 {
        MemInfo {
            total_mb: status.ullTotalPhys / (1024 * 1024),
            avail_mb: status.ullAvailPhys / (1024 * 1024),
        }
    } else {
        MemInfo {
            total_mb: 8192,
            avail_mb: 4096,
        }
    }
}
