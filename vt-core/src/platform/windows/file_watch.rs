//! The watch of a file through `ReadDirectoryChangesW` (core docs/spec/logging.md#classes-and-policy). The folder of the
//! file is watched: Windows reports the creation, the removal, the renames and the writes of each entry of a watched folder
//! with the name of the entry, so one watch of the folder sees every change of the file at the path and no timer reads the
//! file. The crate notify is not used for the reason of the Linux watch: the stop of this watch returns only after its
//! thread ended. The thread waits for the completion of the read of the changes and for an event that the stop sets.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::Arc;

use super::security::wide;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ACTION, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED,
    FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE, FILE_NOTIFY_CHANGE_ATTRIBUTES,
    FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::PCWSTR;

/// The callback that receives the changes of each completed read.
pub type Changed = Arc<dyn Fn(&[Change]) + Send + Sync>;

/// The callback that receives a failure of the system calls of the watch.
pub type Failed = Arc<dyn Fn(String) + Send + Sync>;

/// One change that the watch reports: what changed (`file` for the entry of the file, `folder` for another entry or the
/// folder itself) and the names of its actions.
pub struct Change {
    pub vnode: &'static str,
    pub flags: Vec<&'static str>,
}

/// The changes of the folder that the watch asks for.
fn folder_changes() -> FILE_NOTIFY_CHANGE {
    FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION
}

/// The name of an action of `FILE_NOTIFY_INFORMATION`, in the names of the inotify flags of the Linux watch.
fn action_name(action: FILE_ACTION) -> &'static str {
    match action {
        FILE_ACTION_ADDED => "create",
        FILE_ACTION_REMOVED => "delete",
        FILE_ACTION_MODIFIED => "modify",
        FILE_ACTION_RENAMED_OLD_NAME => "moved_from",
        FILE_ACTION_RENAMED_NEW_NAME => "moved_to",
        _ => "unrecognized",
    }
}

/// The size of the buffer of one read of the changes; a buffer of more than 64 KiB fails on a folder of the network.
const BUFFER_BYTES: usize = 64 * 1024;

/// The changes that a completed read wrote into `buffer[..size]`. A read that completed with no bytes lost changes because
/// its buffer was full, which is the overflow of the Linux watch. Windows reports a write of the time of an entry of a
/// folder in `folder` as a modification of that folder, which inotify of Linux does not report for the watch of the parent;
/// the log folder of the writer is such a folder beside the policy file, so each line that the writer stored there woke
/// the policy watch, which stored a line of its own. A modification of a folder in `folder` is left out, as on Linux (S331).
fn changes_of(buffer: &[u32], size: usize, name: &OsString, folder: &Path) -> Vec<Change> {
    if size == 0 {
        return vec![Change {
            vnode: "folder",
            flags: vec!["overflow"],
        }];
    }
    let bytes = buffer.as_ptr().cast::<u8>();
    let mut changes = Vec::new();
    let mut offset = 0usize;
    loop {
        // SAFETY: the system writes the entries aligned to four bytes within the size that it reported.
        let entry = unsafe { &*bytes.add(offset).cast::<FILE_NOTIFY_INFORMATION>() };
        // SAFETY: the name of an entry follows its header and has FileNameLength bytes.
        let entry_name = unsafe {
            std::slice::from_raw_parts(
                entry.FileName.as_ptr(),
                entry.FileNameLength as usize / size_of::<u16>(),
            )
        };
        let entry_name = OsString::from_wide(entry_name);
        let of_file = same_name(&entry_name, name);
        if of_file || entry.Action != FILE_ACTION_MODIFIED || !folder.join(&entry_name).is_dir() {
            changes.push(Change {
                vnode: if of_file { "file" } else { "folder" },
                flags: vec![action_name(entry.Action)],
            });
        }
        if entry.NextEntryOffset == 0 {
            return changes;
        }
        offset += entry.NextEntryOffset as usize;
    }
}

/// Whether two names of entries name the same entry: names of NTFS compare without case.
fn same_name(a: &OsString, b: &OsString) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// The handles of the watch, which its thread uses until it ends.
struct Handles {
    folder: OwnedHandle,
    completed: OwnedHandle,
    stop: OwnedHandle,
}

/// The loop of the watch thread. It reads the changes of the folder, waits for the completion of the read and for the stop
/// event, reports the changes of each read through `changed`, and reports a failed system call through `failed`; it returns
/// when the stop event is set or when a call fails.
fn watch_loop(
    handles: &Handles,
    ready: std::sync::mpsc::Sender<Result<(), String>>,
    name: &OsString,
    path: &Path,
    changed: &(dyn Fn(&[Change]) + Send + Sync),
    failed: &(dyn Fn(String) + Send + Sync),
) {
    let folder = HANDLE(handles.folder.as_raw_handle());
    let mut buffer = vec![0u32; BUFFER_BYTES / size_of::<u32>()];
    let mut ready = Some(ready);
    loop {
        let mut overlapped = OVERLAPPED {
            hEvent: HANDLE(handles.completed.as_raw_handle()),
            ..Default::default()
        };
        // SAFETY: the buffer and overlapped live until the read completed or was cancelled and its completion was taken
        // below.
        if let Err(error) = unsafe {
            ReadDirectoryChangesW(
                folder,
                buffer.as_mut_ptr().cast(),
                BUFFER_BYTES as u32,
                false,
                folder_changes(),
                None,
                Some(&raw mut overlapped),
                None,
            )
        } {
            let error = format!("watch {}: read the changes: {error}", path.display());
            match ready.take() {
                // silent: watch_file holds the receiver until it took this answer, so the send does not fail; nothing is
                // left to report when it does.
                Some(ready) => drop(ready.send(Err(error))),
                None => failed(error),
            }
            return;
        }
        // The first read is issued: the system records the changes of the folder from now on, also between two reads.
        if let Some(ready) = ready.take() {
            // silent: as for the failure above.
            drop(ready.send(Ok(())));
        }
        let events = [
            HANDLE(handles.completed.as_raw_handle()),
            HANDLE(handles.stop.as_raw_handle()),
        ];
        // SAFETY: both handles are open events.
        let woken = unsafe { WaitForMultipleObjects(&events, false, INFINITE) };
        let mut size = 0u32;
        if woken.0 == WAIT_OBJECT_0.0 + 1 {
            // SAFETY: the read of overlapped is pending on the folder; the wait below takes its end, so the buffer is not
            // written after this function returns.
            // silent: a read that completed before the cancel has nothing to cancel; its completion is taken below.
            let _ = unsafe { CancelIoEx(folder, Some(&raw const overlapped)) };
            // SAFETY: overlapped is the structure of the read; the call waits for its end.
            // silent: the end of a cancelled read is the error ERROR_OPERATION_ABORTED, and the watch stops either way.
            let _ = unsafe { GetOverlappedResult(folder, &overlapped, &mut size, true) };
            return;
        }
        if woken.0 != WAIT_OBJECT_0.0 {
            failed(format!(
                "watch {}: wait for the changes: {}",
                path.display(),
                std::io::Error::last_os_error()
            ));
            // SAFETY: as for the stop above.
            // silent: the watch stops after the failure that it reported.
            let _ = unsafe { CancelIoEx(folder, Some(&raw const overlapped)) };
            // SAFETY: as for the stop above.
            // silent: the watch stops after the failure that it reported.
            let _ = unsafe { GetOverlappedResult(folder, &overlapped, &mut size, true) };
            return;
        }
        // SAFETY: the read completed, and the call reads its size.
        if let Err(error) = unsafe { GetOverlappedResult(folder, &overlapped, &mut size, false) } {
            failed(format!(
                "watch {}: read the changes: {error}",
                path.display()
            ));
            return;
        }
        // default: watch_file names a path with a folder, so the parent is there.
        let changes = changes_of(&buffer, size as usize, name, path.parent().unwrap_or(path));
        if !changes.is_empty() {
            changed(&changes);
        }
    }
}

/// A new event without a name, reset by each wait that it ends when `manual` is false.
fn event(manual: bool) -> windows::core::Result<OwnedHandle> {
    // SAFETY: the call takes no pointer but the absent name and attributes.
    let handle = unsafe { CreateEventW(None, manual, false, PCWSTR::null()) }?;
    // SAFETY: the event was just created and nothing else owns it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

/// Watches the file at `path` and calls `changed` on a thread of the watch with the changes of each completed read, after
/// the file was created, written, replaced, renamed or removed. A failure of a system call is passed to `failed`. The
/// returned function stops the watch, waits until its thread ended and closes the handles.
pub fn watch_file(
    path: &Path,
    changed: Changed,
    failed: Failed,
) -> Result<Box<dyn FnOnce() + Send>, String> {
    let fail = |error: String| format!("watch {}: {error}", path.display());
    let directory = path
        .parent()
        .ok_or_else(|| fail("the path has no folder".into()))?;
    let name = path
        .file_name()
        .ok_or_else(|| fail("the path has no file name".into()))?
        .to_os_string();
    let folder_name = wide(directory);
    // SAFETY: folder_name is a NUL-terminated path.
    let folder = unsafe {
        CreateFileW(
            PCWSTR(folder_name.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    }
    .map_err(|error| fail(format!("open {}: {error}", directory.display())))?;
    // SAFETY: the folder was just opened and nothing else owns it.
    let folder = unsafe { OwnedHandle::from_raw_handle(folder.0) };
    let handles = Handles {
        folder,
        completed: event(false).map_err(|error| fail(format!("the completion event: {error}")))?,
        stop: event(true).map_err(|error| fail(format!("the stop event: {error}")))?,
    };
    let stop = handles
        .stop
        .try_clone()
        .map_err(|error| fail(format!("duplicate the stop event: {error}")))?;
    let watched = path.to_path_buf();
    let thread_changed = Arc::clone(&changed);
    let thread_failed = Arc::clone(&failed);
    let (ready, started) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("file-watch".into())
        .spawn(move || {
            watch_loop(
                &handles,
                ready,
                &name,
                &watched,
                &*thread_changed,
                &*thread_failed,
            )
        })
        .map_err(|error| fail(format!("the watch thread: {error}")))?;
    // The watch returns after its first read was issued, so a change right after the return is reported.
    let first_read = started
        .recv()
        .map_err(|_| fail("the watch thread ended before its first read".into()))
        .and_then(|issued| issued);
    if let Err(error) = first_read {
        if handle.join().is_err() {
            return Err(fail("the thread of the watch ended with a panic".into()));
        }
        return Err(error);
    }
    let stop_path = path.to_path_buf();
    Ok(Box::new(move || {
        // SAFETY: stop is an open event.
        if let Err(error) = unsafe { SetEvent(HANDLE(stop.as_raw_handle())) } {
            // Without the stop the thread keeps waiting, so the thread and its handles are left as they are.
            failed(format!("watch {}: the stop: {error}", stop_path.display()));
            return;
        }
        if handle.join().is_err() {
            failed(format!(
                "watch {}: the thread of the watch ended with a panic",
                stop_path.display()
            ));
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::{Change, watch_file};
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    /// Takes the reported changes until one of the file has `flag`, and returns every change it took.
    fn wait_for(
        changes: &Receiver<(String, Vec<String>)>,
        flag: &str,
    ) -> Vec<(String, Vec<String>)> {
        let start = Instant::now();
        let mut seen = Vec::new();
        loop {
            let left = Duration::from_secs(10).saturating_sub(start.elapsed());
            // silent: a test; the closure panics with the changes it took, which fails the test.
            let change = changes.recv_timeout(left).unwrap_or_else(|error| {
                panic!("no {flag} of the file within 10 s ({error}): {seen:?}")
            });
            let found = change.0 == "file" && change.1.iter().any(|seen| seen == flag);
            seen.push(change);
            if found {
                return seen;
            }
        }
    }

    #[test]
    fn the_creation_the_write_and_the_removal_of_the_file_are_reported() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let path = folder.path().join("endpoint.json");
        let (sender, changes) = channel();
        let (failure, failures) = channel();
        let stop = watch_file(
            &path,
            Arc::new(move |seen: &[Change]| {
                for change in seen {
                    // silent: a test that failed dropped its receiver, and its failure is the report.
                    drop(sender.send((
                        change.vnode.to_string(),
                        change.flags.iter().map(|flag| flag.to_string()).collect(),
                    )));
                }
            }),
            Arc::new(move |error| failure.send(error).expect("the test takes the failures")),
        )
        .expect("the watch starts");
        std::fs::write(folder.path().join("other"), b"x").expect("another entry is written");
        std::fs::write(&path, b"{}").expect("the file is created");
        let mut seen = wait_for(&changes, "create");
        std::fs::write(&path, b"{\"a\":1}").expect("the file is written");
        seen.extend(wait_for(&changes, "modify"));
        std::fs::remove_file(&path).expect("the file is removed");
        seen.extend(wait_for(&changes, "delete"));
        stop();
        assert_eq!(
            failures.try_iter().collect::<Vec<String>>(),
            Vec::<String>::new()
        );
        assert!(
            seen.iter().any(|(vnode, _)| vnode == "folder"),
            "the other entry is a change of the folder: {seen:?}"
        );
    }
}
