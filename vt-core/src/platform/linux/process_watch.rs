//! Watches the processes of the background jobs of a session for their exits, so that the process list follows them
//! without output (core docs/spec/process-list.md#session-state).
//!
//! Linux reports the exit of another process to an unprivileged process through a pidfd (`pidfd_open`), which becomes
//! readable when the process ends; it has no unprivileged notification of an `exec` or a signal of another process (the
//! process events connector needs `CAP_NET_ADMIN`), so a watch on Linux reports exits only
//! (docs/spec/vt-core.md#linux-platform). One epoll descriptor holds the pidfds of a session and serves the tokio reactor.
//! nix 0.27 has no `pidfd_open`, so it is called through libc.

use nix::sys::epoll::{Epoll, EpollCreateFlags, EpollEvent, EpollFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use tokio::io::unix::AsyncFd;

/// The epoll descriptor of a session and the pidfds of the processes that it watches.
pub struct ProcessWatch {
    queue: AsyncFd<EpollQueue>,
    pidfds: BTreeMap<i32, OwnedFd>,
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

/// The epoll descriptor in the form that the tokio reactor registers: `Epoll` of nix gives its descriptor only as a field.
struct EpollQueue(Epoll);

impl AsRawFd for EpollQueue {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.0.0.as_raw_fd()
    }
}

impl ProcessWatch {
    /// Creates the epoll descriptor of a session. It closes when the watch is dropped.
    pub fn new() -> Result<ProcessWatch, String> {
        let queue = Epoll::new(EpollCreateFlags::EPOLL_CLOEXEC)
            .map_err(|error| format!("create the process watch: {error}"))?;
        // An epoll descriptor reports only readiness to read.
        let queue = AsyncFd::with_interest(EpollQueue(queue), tokio::io::Interest::READABLE)
            .map_err(|error| format!("register the process watch: {error}"))?;
        Ok(ProcessWatch {
            queue,
            pidfds: BTreeMap::new(),
            watched: BTreeSet::new(),
        })
    }

    /// The processes that the watch holds.
    pub fn watched(&self) -> &BTreeSet<i32> {
        &self.watched
    }

    /// Watches each process of `pids` that it does not watch yet for its exit; a process that ended before its watch
    /// began (`ESRCH`) sets `ended`. A watch ends only at the exit of its process.
    pub fn add(&mut self, pids: &BTreeSet<i32>) -> Update {
        let mut update = Update::default();
        let added: Vec<i32> = pids.difference(&self.watched).copied().collect();
        for pid in added {
            match self.open(pid) {
                Ok(()) => {
                    self.watched.insert(pid);
                }
                Err(error) if error.raw_os_error() == Some(libc::ESRCH) => update.ended = true,
                Err(error) => update.refused.push(format!("watch process {pid}: {error}")),
            }
        }
        update
    }

    /// Removes every watch, after a failed read of the watch. Closing a pidfd removes it from the epoll descriptor, which
    /// refuses nothing, so no refusal is returned.
    pub fn clear(&mut self) -> Vec<String> {
        self.pidfds.clear();
        self.watched.clear();
        Vec::new()
    }

    /// Waits until a watched process ends, and takes every exit that waits. A process that ended leaves the watch.
    pub async fn changed(&mut self) -> Result<(), String> {
        let mut ready = self
            .queue
            .readable()
            .await
            .map_err(|error| format!("wait for the process watch: {error}"))?;
        let mut events = [EpollEvent::empty(); 16];
        loop {
            let taken = ready
                .get_inner()
                .0
                .wait(&mut events, 0)
                .map_err(|error| format!("read the process watch: {error}"))?;
            for event in &events[..taken] {
                let pid = event.data() as i32;
                self.pidfds.remove(&pid);
                self.watched.remove(&pid);
            }
            if taken < events.len() {
                break;
            }
        }
        ready.clear_ready();
        Ok(())
    }

    /// Opens the pidfd of `pid` and adds it to the epoll descriptor with the pid as its data.
    fn open(&mut self, pid: i32) -> Result<(), std::io::Error> {
        let descriptor = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
        if descriptor < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: pidfd_open returned a new descriptor that nothing else owns.
        let pidfd = unsafe { OwnedFd::from_raw_fd(descriptor as i32) };
        self.queue
            .get_ref()
            .0
            .add(
                pidfd.as_fd(),
                EpollEvent::new(EpollFlags::EPOLLIN, pid as u64),
            )
            .map_err(std::io::Error::from)?;
        self.pidfds.insert(pid, pidfd);
        Ok(())
    }
}
