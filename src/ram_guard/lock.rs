//! Cross-OS non-blocking exclusive slot file locks (POSIX `flock` / Windows `LockFileEx`).

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

pub struct SlotLock {
    file: File,
    slot: usize,
}

impl SlotLock {
    pub fn slot(&self) -> usize {
        self.slot
    }
}

/// Attempts to acquire a non-blocking exclusive lock on `<locks_dir>/slot_<slot>.lock`.
/// Returns `Ok(Some(SlotLock))` if acquired, or `Ok(None)` if currently held by another process.
pub fn try_lock_slot(locks_dir: &Path, slot: usize) -> io::Result<Option<SlotLock>> {
    let path = locks_dir.join(format!("slot_{slot}.lock"));

    #[cfg(unix)]
    {
        try_lock_unix(&path, slot)
    }
    #[cfg(windows)]
    {
        try_lock_windows(&path, slot)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let file = OpenOptions::new().create(true).write(true).open(&path)?;
        Ok(Some(SlotLock { file, slot }))
    }
}

#[cfg(unix)]
fn try_lock_unix(path: &Path, slot: usize) -> io::Result<Option<SlotLock>> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;

    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;

    // SAFETY: `file.as_raw_fd()` is a live open file descriptor owned by `file`.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Some(SlotLock { file, slot }));
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock
        || err.raw_os_error() == Some(libc::EWOULDBLOCK)
        || err.raw_os_error() == Some(libc::EAGAIN)
    {
        return Ok(None);
    }
    Err(err)
}

#[cfg(windows)]
fn try_lock_windows(path: &Path, slot: usize) -> io::Result<Option<SlotLock>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::{
        LockFileEx, LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY,
    };

    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(path)?;

    let mut overlapped: windows_sys::Win32::System::IO::OVERLAPPED = unsafe { std::mem::zeroed() };
    // SAFETY: `file.as_raw_handle()` is a valid Win32 file handle and `overlapped` is zero-initialized.
    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle() as HANDLE,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if ok != 0 {
        return Ok(Some(SlotLock { file, slot }));
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) {
        return Ok(None);
    }
    Err(err)
}

impl Drop for SlotLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;
            // SAFETY: `self.file` is still open until after `drop` finishes.
            unsafe {
                let _ = libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Foundation::HANDLE;
            use windows_sys::Win32::Storage::FileSystem::UnlockFileEx;

            let mut overlapped: windows_sys::Win32::System::IO::OVERLAPPED =
                unsafe { std::mem::zeroed() };
            // SAFETY: `self.file` is valid and locked; unlocking before close is safe.
            unsafe {
                let _ = UnlockFileEx(
                    self.file.as_raw_handle() as HANDLE,
                    0,
                    1,
                    0,
                    &mut overlapped,
                );
            }
        }
    }
}
