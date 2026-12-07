//! The host name of the computer and the monotonic clock of macOS and Linux.

/// Host name of this computer (gethostname).
pub fn host_name() -> Result<String, String> {
    let mut buffer = [0u8; 256];
    let result = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) };
    if result != 0 {
        return Err(format!("gethostname: {}", std::io::Error::last_os_error()));
    }
    let end = buffer
        .iter()
        .position(|byte| *byte == 0)
        // default: a name that fills the buffer has no NUL, so the whole buffer is the name.
        .unwrap_or(buffer.len());
    String::from_utf8(buffer[..end].to_vec()).map_err(|_| "the host name is not UTF-8".to_string())
}

/// The system-wide monotonic clock in nanoseconds, comparable across the processes of one boot (core
/// docs/spec/logging.md): `CLOCK_UPTIME_RAW` on macOS, which `mach_absolute_time` also reads, and `CLOCK_MONOTONIC` on
/// Linux.
pub fn monotonic_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid timespec that lives through the call.
    #[cfg(target_os = "macos")]
    let clock = libc::CLOCK_UPTIME_RAW;
    #[cfg(target_os = "linux")]
    let clock = libc::CLOCK_MONOTONIC;
    let status = unsafe { libc::clock_gettime(clock, &mut time) };
    assert_eq!(status, 0, "the monotonic clock cannot be read");
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

/// The separator of the entries of `PATH`.
pub const PATH_LIST_SEPARATOR: char = ':';
