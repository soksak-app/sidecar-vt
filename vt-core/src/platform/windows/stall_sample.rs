//! The dump of a stall of the service on Windows: what the system states of each thread of this process, as the Linux dump
//! writes the process table states of its threads. The thread list is a Toolhelp snapshot, and each thread gives its
//! description (the name that Rust sets) and its processor times (`GetThreadTimes`).

use std::fmt::Write as _;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;

use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::Threading::{
    GetThreadDescription, GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION,
};

/// Writes the id, the name, the base priority and the kernel and user processor times of each thread of this process into
/// `path`.
pub fn sample_threads(path: &Path) -> Result<(), String> {
    let process = std::process::id();
    // SAFETY: the call takes no pointer.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }
        .map_err(|error| format!("list the threads: {error}"))?;
    // SAFETY: the snapshot was just created and nothing else owns it.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(snapshot.0) };
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut text = String::new();
    // SAFETY: the snapshot is open, and entry states its size.
    let mut next = unsafe { Thread32First(HANDLE(snapshot.as_raw_handle()), &mut entry) };
    loop {
        match next {
            Ok(()) => {}
            Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => break,
            Err(error) => return Err(format!("list the threads: {error}")),
        }
        if entry.th32OwnerProcessID == process {
            // A thread that ended after the snapshot has no state left, and the dump lists the threads that exist.
            let Some((name, kernel, user)) = thread_state(entry.th32ThreadID)? else {
                // SAFETY: the snapshot is open, and entry states its size.
                next = unsafe { Thread32Next(HANDLE(snapshot.as_raw_handle()), &mut entry) };
                continue;
            };
            writeln!(
                text,
                "thread {} name={name} priority={} kernel_ms={kernel} user_ms={user}",
                entry.th32ThreadID, entry.tpBasePri,
            )
            .map_err(|error| format!("format the dump: {error}"))?;
        }
        // SAFETY: the snapshot is open, and entry states its size.
        next = unsafe { Thread32Next(HANDLE(snapshot.as_raw_handle()), &mut entry) };
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// The description and the kernel and user processor times in milliseconds of the thread `id`, or none for a thread
/// that no longer exists (`ERROR_INVALID_PARAMETER` of `OpenThread`).
fn thread_state(id: u32) -> Result<Option<(String, u64, u64)>, String> {
    // SAFETY: OpenThread takes no pointer.
    let thread = match unsafe { OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, id) } {
        Ok(thread) => thread,
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(None),
        Err(error) => return Err(format!("open thread {id}: {error}")),
    };
    // SAFETY: the handle was just opened and nothing else owns it.
    let thread = unsafe { OwnedHandle::from_raw_handle(thread.0) };
    let handle = HANDLE(thread.as_raw_handle());
    // SAFETY: the handle is open; the call allocates the description, which LocalFree releases.
    let description = unsafe { GetThreadDescription(handle) }
        .map_err(|error| format!("read the name of thread {id}: {error}"))?;
    // SAFETY: the call wrote a NUL-terminated string.
    let name = unsafe { description.to_string() };
    super::security::free_local(description.0.cast())?;
    let name = name.map_err(|error| format!("read the name of thread {id}: {error}"))?;
    let (mut creation, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: the handle is open, and the four times live during the call.
    unsafe { GetThreadTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) }
        .map_err(|error| format!("read the times of thread {id}: {error}"))?;
    let milliseconds = |time: FILETIME| {
        ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) / 10_000
    };
    Ok(Some((name, milliseconds(kernel), milliseconds(user))))
}

#[cfg(test)]
mod tests {
    use super::sample_threads;

    #[test]
    fn the_dump_names_the_threads_of_the_process() {
        let (end, ended) = std::sync::mpsc::channel::<()>();
        let (started, running) = std::sync::mpsc::channel::<()>();
        // The standard library names a thread from inside it, with SetThreadDescription at its start, so the dump waits
        // until the thread runs; a dump taken before found the thread without a name (S332-2).
        let named = std::thread::Builder::new()
            .name("stall-sample-test".to_string())
            .spawn(move || {
                // silent: the test waits on the receiver below, so it is there.
                let _ = started.send(());
                ended.recv()
            })
            .expect("the named thread starts");
        running.recv().expect("the named thread runs");
        let folder = tempfile::tempdir().expect("a temporary folder");
        let path = folder.path().join("stall.txt");
        sample_threads(&path).expect("the dump is written");
        drop(end);
        named
            .join()
            .expect("the named thread ends")
            .expect_err("the channel closed");
        let text = std::fs::read_to_string(&path).expect("the dump reads");
        assert!(
            text.lines()
                .any(|line| line.starts_with("thread ") && line.contains("name=stall-sample-test")),
            "{text}"
        );
    }
}
