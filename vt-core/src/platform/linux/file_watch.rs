//! The watch of a file through the inotify of the kernel (core docs/spec/logging.md#classes-and-policy). The folder of the
//! file is watched: inotify reports the creation, the replacement, the removal and the writes of each entry of a watched
//! folder with the name of the entry, so one watch of the folder sees every change of the file at the path and no timer
//! reads the file. The crate notify 8.2 is not used: its inotify watcher does not wait for its thread when it is dropped,
//! and the stop of this watch returns only after the thread ended. The thread waits for the inotify descriptor and an
//! eventfd that the stop writes.

use nix::poll::{PollFd, PollFlags, poll};
use nix::sys::eventfd::{EfdFlags, eventfd};
use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify};
use std::ffi::OsString;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::sync::Arc;

/// The callback that receives the changes of each wait of the kernel.
pub type Changed = Arc<dyn Fn(&[Change]) + Send + Sync>;

/// The callback that receives a failure of the kernel calls of the watch.
pub type Failed = Arc<dyn Fn(String) + Send + Sync>;

/// One change that the watch reports: what changed (`file` for the entry of the file, `folder` for another entry or the
/// folder itself) and the names of its inotify flags.
pub struct Change {
    pub vnode: &'static str,
    pub flags: Vec<&'static str>,
}

/// The changes of the folder that the watch asks for.
fn folder_events() -> AddWatchFlags {
    AddWatchFlags::IN_CREATE
        | AddWatchFlags::IN_DELETE
        | AddWatchFlags::IN_MOVED_FROM
        | AddWatchFlags::IN_MOVED_TO
        | AddWatchFlags::IN_MODIFY
        | AddWatchFlags::IN_CLOSE_WRITE
        | AddWatchFlags::IN_ATTRIB
        | AddWatchFlags::IN_DELETE_SELF
        | AddWatchFlags::IN_MOVE_SELF
}

/// The names of the flags of an inotify event.
fn flag_names(mask: AddWatchFlags) -> Vec<&'static str> {
    const NAMES: [(AddWatchFlags, &str); 12] = [
        (AddWatchFlags::IN_CREATE, "create"),
        (AddWatchFlags::IN_DELETE, "delete"),
        (AddWatchFlags::IN_MOVED_FROM, "moved_from"),
        (AddWatchFlags::IN_MOVED_TO, "moved_to"),
        (AddWatchFlags::IN_MODIFY, "modify"),
        (AddWatchFlags::IN_CLOSE_WRITE, "close_write"),
        (AddWatchFlags::IN_ATTRIB, "attrib"),
        (AddWatchFlags::IN_DELETE_SELF, "delete_self"),
        (AddWatchFlags::IN_MOVE_SELF, "move_self"),
        (AddWatchFlags::IN_IGNORED, "ignored"),
        (AddWatchFlags::IN_UNMOUNT, "unmount"),
        (AddWatchFlags::IN_Q_OVERFLOW, "overflow"),
    ];
    let mut names: Vec<&'static str> = NAMES
        .iter()
        .filter(|(flag, _)| mask.contains(*flag))
        .map(|(_, name)| *name)
        .collect();
    let known = NAMES
        .iter()
        .fold(AddWatchFlags::IN_ISDIR, |all, (flag, _)| all | *flag);
    if !(mask & !known).is_empty() {
        names.push("unrecognized");
    }
    names
}

/// The loop of the watch thread. It waits for the inotify descriptor and the stop descriptor, reports the changes of each
/// wait through `changed`, and reports a failed kernel call through `failed`; it returns when the stop descriptor becomes
/// readable or when the wait fails.
fn watch_loop(
    inotify: &Inotify,
    stop: &OwnedFd,
    name: &OsString,
    path: &Path,
    changed: &(dyn Fn(&[Change]) + Send + Sync),
    failed: &(dyn Fn(String) + Send + Sync),
) {
    loop {
        let mut descriptors = [
            PollFd::new(inotify, PollFlags::POLLIN),
            PollFd::new(stop, PollFlags::POLLIN),
        ];
        match poll(&mut descriptors, -1) {
            Ok(_) => {}
            Err(nix::errno::Errno::EINTR) => continue,
            Err(error) => {
                failed(format!(
                    "watch {}: wait for events: {error}",
                    path.display()
                ));
                return;
            }
        }
        let ready = |descriptor: &PollFd| {
            descriptor
                .revents()
                .is_some_and(|events| !events.is_empty())
        };
        if ready(&descriptors[1]) {
            return;
        }
        if !ready(&descriptors[0]) {
            continue;
        }
        let events = match inotify.read_events() {
            Ok(events) => events,
            Err(nix::errno::Errno::EAGAIN) => continue,
            Err(error) => {
                failed(format!("watch {}: read events: {error}", path.display()));
                return;
            }
        };
        let changes: Vec<Change> = events
            .iter()
            .map(|event| Change {
                vnode: if event.name.as_ref() == Some(name) {
                    "file"
                } else {
                    "folder"
                },
                flags: flag_names(event.mask),
            })
            .collect();
        if !changes.is_empty() {
            changed(&changes);
        }
    }
}

/// Watches the file at `path` and calls `changed` on a thread of the watch with the changes of each wait of the kernel,
/// after the file was created, written, replaced, renamed or removed. A failure of a kernel call is passed to `failed`.
/// The returned function stops the watch, waits until its thread ended and closes the kernel descriptors.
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
    let inotify = Inotify::init(InitFlags::IN_CLOEXEC | InitFlags::IN_NONBLOCK)
        .map_err(|error| fail(format!("inotify_init1: {error}")))?;
    inotify
        .add_watch(directory, folder_events())
        .map_err(|error| fail(format!("watch {}: {error}", directory.display())))?;
    let stop = eventfd(0, EfdFlags::EFD_CLOEXEC | EfdFlags::EFD_NONBLOCK)
        .map_err(|error| fail(format!("eventfd: {error}")))?;
    let thread_stop = stop
        .try_clone()
        .map_err(|error| fail(format!("duplicate the eventfd: {error}")))?;
    let watched = path.to_path_buf();
    let thread_changed = Arc::clone(&changed);
    let thread_failed = Arc::clone(&failed);
    let handle = std::thread::Builder::new()
        .name("file-watch".into())
        .spawn(move || {
            watch_loop(
                &inotify,
                &thread_stop,
                &name,
                &watched,
                &*thread_changed,
                &*thread_failed,
            )
        })
        .map_err(|error| fail(format!("the watch thread: {error}")))?;
    let stop_path = path.to_path_buf();
    Ok(Box::new(move || {
        if let Err(error) = nix::unistd::write(stop.as_raw_fd(), &1u64.to_ne_bytes()) {
            // Without the stop the thread keeps waiting, so the thread and its descriptors are left as they are.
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
