//! The few direct calls to the C library that several modules need, each in one place with its
//! reason, so that the rest of the code stays free of `unsafe`.
use std::path::Path;

/// Whether this process runs as root (effective user id 0). Always false off Unix.
pub fn is_root() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: `geteuid` takes no arguments, cannot fail and touches no memory.
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Total and available bytes of the file system that holds `path`, or `None` when it cannot be
/// read.
#[cfg(unix)]
pub fn space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is a plain struct of integers, for which all-zero bytes are a valid value.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated string that outlives the call, and `st` is a valid,
    // writable `statvfs` that the call fills in.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let unit = st.f_frsize as u64;
    Some((
        (st.f_blocks as u64).saturating_mul(unit),
        (st.f_bavail as u64).saturating_mul(unit),
    ))
}

#[cfg(not(unix))]
pub fn space(_: &Path) -> Option<(u64, u64)> {
    None
}

/// Available megabytes (MiB) on the file system that holds `path`.
pub fn free_mib(path: &Path) -> Option<u64> {
    space(path).map(|(_, free)| free / (1024 * 1024))
}
