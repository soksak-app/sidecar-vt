//! Watches the processes of the background jobs of a session for their exits, so that the process list follows them
//! without output (core docs/spec/process-list.md#session-state).
//!
//! Windows signals a process object when its process ends. Each watched process has a handle with SYNCHRONIZE access and a
//! wait of the thread pool of Windows (`RegisterWaitForSingleObject`), whose callback sends the pid to the channel that
//! `changed` reads. Windows reports no `exec` and no stop of another process, so a watch on Windows reports exits only, as
//! on Linux.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use tokio::sync::mpsc;
use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Threading::{
    INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, RegisterWaitForSingleObject, UnregisterWaitEx,
    WT_EXECUTEONLYONCE,
};

/// The watches of a session and the channel of their exits.
pub struct ProcessWatch {
    sender: mpsc::UnboundedSender<i32>,
    exits: mpsc::UnboundedReceiver<i32>,
    waits: BTreeMap<i32, Wait>,
    watched: BTreeSet<i32>,
}

/// The result of an update of the watches.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Update {
    /// A process ended before its watch began, so the list is read again at once.
    pub ended: bool,
    /// The watches that the system refused for another reason, each with the pid and the reason.
    pub refused: Vec<String>,
}

/// The context of the callback of one wait: the pid and the sender of the exits.
struct Context {
    pid: i32,
    sender: mpsc::UnboundedSender<i32>,
}

/// One wait of the thread pool, its process handle and its context. The drop ends the wait and waits for a callback that
/// runs, so the context is freed after its last use.
struct Wait {
    wait: HANDLE,
    _process: OwnedHandle,
    context: *mut Context,
}

// SAFETY: the wait handle and the context belong to this value alone; the callback reads the context only until
// UnregisterWaitEx returns in the drop.
unsafe impl Send for Wait {}

impl Drop for Wait {
    fn drop(&mut self) {
        // SAFETY: wait is the handle that RegisterWaitForSingleObject returned; INVALID_HANDLE_VALUE waits for a callback
        // that runs.
        // silent: a failed unregistration leaves the wait of a process that ended in the thread pool; the context is then
        // not freed, so the callback never reads freed memory.
        if unsafe { UnregisterWaitEx(self.wait, Some(INVALID_HANDLE_VALUE)) }.is_ok() {
            // SAFETY: the context was leaked by Box::into_raw in `watch`, and no callback runs after the unregistration.
            drop(unsafe { Box::from_raw(self.context) });
        }
    }
}

/// The callback of a wait: the process ended, so its pid goes to the channel.
unsafe extern "system" fn process_ended(context: *mut c_void, _timed_out: bool) {
    // SAFETY: the context is the Context of the wait, which lives until the wait is unregistered.
    let context = unsafe { &*context.cast::<Context>() };
    // silent: a watch whose session ended has no receiver, and nothing follows the exit.
    let _ = context.sender.send(context.pid);
}

impl ProcessWatch {
    /// Creates the watch of a session. Its waits end when it is dropped.
    pub fn new() -> Result<ProcessWatch, String> {
        let (sender, exits) = mpsc::unbounded_channel();
        Ok(ProcessWatch {
            sender,
            exits,
            waits: BTreeMap::new(),
            watched: BTreeSet::new(),
        })
    }

    /// The processes that the watch holds.
    pub fn watched(&self) -> &BTreeSet<i32> {
        &self.watched
    }

    /// Watches each process of `pids` that it does not watch yet for its exit; a process that ended before its watch began
    /// (`ERROR_INVALID_PARAMETER` of `OpenProcess`) sets `ended`. A watch ends only at the exit of its process.
    pub fn add(&mut self, pids: &BTreeSet<i32>) -> Update {
        let mut update = Update::default();
        let added: Vec<i32> = pids.difference(&self.watched).copied().collect();
        for pid in added {
            match self.watch(pid) {
                Ok(Some(wait)) => {
                    self.waits.insert(pid, wait);
                    self.watched.insert(pid);
                }
                Ok(None) => update.ended = true,
                Err(error) => update.refused.push(format!("watch process {pid}: {error}")),
            }
        }
        update
    }

    /// Removes every watch, after a failed read of the watch. The end of a wait refuses nothing, so no refusal is returned.
    pub fn clear(&mut self) -> Vec<String> {
        self.waits.clear();
        self.watched.clear();
        Vec::new()
    }

    /// Waits until a watched process ends, and takes every exit that waits. A process that ended leaves the watch.
    pub async fn changed(&mut self) -> Result<(), String> {
        let pid = self
            .exits
            .recv()
            .await
            .ok_or("wait for the process watch: the channel of the exits closed")?;
        self.remove(pid);
        while let Ok(pid) = self.exits.try_recv() {
            self.remove(pid);
        }
        Ok(())
    }

    fn remove(&mut self, pid: i32) {
        self.waits.remove(&pid);
        self.watched.remove(&pid);
    }

    /// Opens `pid` and registers the wait for its end; a process that no longer exists gives none.
    fn watch(&self, pid: i32) -> Result<Option<Wait>, String> {
        let id = u32::try_from(pid).map_err(|_| "no such process id".to_string())?;
        // SAFETY: OpenProcess takes no pointer.
        let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, id) } {
            Ok(handle) => handle,
            Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        // SAFETY: the handle was just opened and nothing else owns it.
        let process = unsafe { OwnedHandle::from_raw_handle(handle.0) };
        let context = Box::into_raw(Box::new(Context {
            pid,
            sender: self.sender.clone(),
        }));
        let mut wait = HANDLE::default();
        // SAFETY: the process handle and the context live until the wait is unregistered in the drop of Wait.
        let registered = unsafe {
            RegisterWaitForSingleObject(
                &mut wait,
                HANDLE(process.as_raw_handle()),
                Some(process_ended),
                Some(context.cast_const().cast()),
                INFINITE,
                WT_EXECUTEONLYONCE,
            )
        };
        if let Err(error) = registered {
            // SAFETY: the registration failed, so no callback holds the context.
            drop(unsafe { Box::from_raw(context) });
            return Err(error.to_string());
        }
        Ok(Some(Wait {
            wait,
            _process: process,
            context,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::ProcessWatch;
    use std::collections::BTreeSet;

    #[tokio::test]
    async fn the_end_of_a_watched_process_is_reported_and_leaves_the_watch() {
        let mut child = std::process::Command::new(
            std::env::var("ComSpec").expect("ComSpec names the command interpreter"),
        )
        .args(["/d", "/c", "ping -n 2 127.0.0.1 > nul"])
        .spawn()
        .expect("the child starts");
        let pid = child.id() as i32;
        let mut watch = ProcessWatch::new().expect("the watch");
        let update = watch.add(&BTreeSet::from([pid]));
        assert_eq!(update.refused, Vec::<String>::new());
        assert!(!update.ended);
        assert!(watch.watched().contains(&pid));
        tokio::time::timeout(std::time::Duration::from_secs(30), watch.changed())
            .await
            .expect("the end is reported within 30 s")
            .expect("the watch reads the end");
        assert!(watch.watched().is_empty());
        child.wait().expect("the child is waited for");
    }

    #[test]
    fn a_process_that_does_not_exist_is_reported_as_ended() {
        let mut watch = ProcessWatch::new().expect("the watch");
        // Windows gives process ids that are multiples of 4, so 3 is no process.
        let update = watch.add(&BTreeSet::from([3]));
        assert!(update.ended);
        assert!(watch.watched().is_empty());
    }
}
