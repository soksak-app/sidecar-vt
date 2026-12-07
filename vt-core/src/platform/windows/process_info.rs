//! The start time of a process on Windows (core docs/spec/sidecars.md#process-identity). The process list of a terminal
//! (`process`) reads the members of a terminal, which Windows does not have yet (docs/spec/vt-core.md#windows-platform).

use crate::process_list::Process;
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// The milliseconds between 1601-01-01, the start of the time of Windows, and 1970-01-01, the Unix epoch.
const EPOCH_DIFFERENCE_MS: u64 = 11_644_473_600_000;

/// The process `pid` of the group `group`, which Windows does not read yet: the process list has no members on Windows.
pub fn process(group: i32, pid: i32) -> Process {
    Process {
        group,
        pid,
        command: None,
        arguments: None,
        cwd: None,
        started: None,
        error: Some(super::unsupported::unsupported(&format!(
            "read process {pid}"
        ))),
    }
}

/// The start time in milliseconds since the Unix epoch: the creation time of the process (`GetProcessTimes`), in units
/// of 100 ns since 1601, divided by 10 000, less the milliseconds from 1601 to 1970.
pub fn start(pid: i32) -> Result<u64, String> {
    let failure = |error: windows::core::Error| format!("read the start of process {pid}: {error}");
    let pid_value =
        u32::try_from(pid).map_err(|_| format!("read the start of process {pid}: no such id"))?;
    // SAFETY: OpenProcess takes no pointer.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid_value) }
        .map_err(failure)?;
    // SAFETY: the handle was just opened and nothing else owns it; it closes when the value is dropped.
    let process = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let (mut creation, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the handle is open, and the four times live during the call.
    unsafe {
        GetProcessTimes(
            windows::Win32::Foundation::HANDLE(std::os::windows::io::AsRawHandle::as_raw_handle(
                &process,
            )),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .map_err(failure)?;
    let units = (u64::from(creation.dwHighDateTime) << 32) | u64::from(creation.dwLowDateTime);
    (units / 10_000)
        .checked_sub(EPOCH_DIFFERENCE_MS)
        .ok_or_else(|| format!("read the start of process {pid}: {units} is before 1970"))
}

#[cfg(test)]
mod tests {
    use super::start;

    #[test]
    fn the_start_of_this_process_is_before_now_and_after_the_epoch() {
        let started = start(std::process::id() as i32).expect("the start of this process");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the time after the epoch")
            .as_millis() as u64;
        assert!(started <= now, "{started} is after {now}");
        assert!(
            now - started < 24 * 60 * 60 * 1000,
            "the test process started more than a day ago: {started}"
        );
    }

    #[test]
    fn a_missing_process_has_no_start() {
        let error = start(-1).expect_err("a negative id is no process");
        assert!(error.starts_with("read the start of process -1"), "{error}");
    }
}
