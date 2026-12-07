//! The host name of the computer and the monotonic clock of Windows.

use windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTimePrecise;
use windows::core::PWSTR;

/// Host name of this computer: its DNS host name (`GetComputerNameExW` with `ComputerNameDnsHostname`), the name that
/// `gethostname` answers on macOS and Linux.
pub fn host_name() -> Result<String, String> {
    let mut size = 0u32;
    // SAFETY: a call without a buffer stores the size that the name needs, with its NUL, and fails with ERROR_MORE_DATA.
    // silent: the size is read from `size`; the failure of the first call is the expected answer of a query of the size.
    let _ = unsafe { GetComputerNameExW(ComputerNameDnsHostname, None, &mut size) };
    if size == 0 {
        return Err(format!(
            "GetComputerNameExW: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut buffer = vec![0u16; size as usize];
    // SAFETY: the buffer holds size units, and the call stores the name and its length without the NUL in size.
    unsafe {
        GetComputerNameExW(
            ComputerNameDnsHostname,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut size,
        )
    }
    .map_err(|error| format!("GetComputerNameExW: {error}"))?;
    String::from_utf16(&buffer[..size as usize])
        .map_err(|_| "the host name is not UTF-16".to_string())
}

/// The system-wide monotonic clock in nanoseconds, comparable across the processes of one boot (core
/// docs/spec/logging.md): `QueryUnbiasedInterruptTimePrecise`, whose unit is 100 ns and which stops while the machine
/// sleeps.
pub fn monotonic_ns() -> u64 {
    // SAFETY: the call takes no pointer from this code and returns the time.
    let units = unsafe { QueryUnbiasedInterruptTimePrecise() };
    units * 100
}

/// The separator of the entries of `PATH`.
pub const PATH_LIST_SEPARATOR: char = ';';

#[cfg(test)]
mod tests {
    #[test]
    fn the_host_name_is_the_name_of_the_computer() {
        let name = super::host_name().expect("the host name");
        assert!(!name.is_empty());
        // COMPUTERNAME is the NetBIOS name, the host name in capitals cut to 15 characters.
        let computer = std::env::var("COMPUTERNAME").unwrap();
        assert!(
            name.to_ascii_uppercase()
                .starts_with(&computer.to_ascii_uppercase()),
            "{name} {computer}"
        );
    }

    #[test]
    fn the_monotonic_clock_advances() {
        let first = super::monotonic_ns();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let second = super::monotonic_ns();
        assert!(second >= first + 10_000_000, "{first} {second}");
    }
}
