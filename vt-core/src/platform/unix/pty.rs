//! The PTY calls of macOS and Linux: the foreground group of the terminal, the non-blocking master that the session task
//! reads and writes, the signals to the child and its process group, and the wait for the end of the child.

use super::super::pty::{ChildSignal, KillResult};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use portable_pty::{Child, CommandBuilder, MasterPty};
use std::fs::File;
use std::io::{Read, Write};
use std::sync::Arc;
use tokio::io::unix::AsyncFd;

#[cfg(test)]
use std::sync::{Mutex, MutexGuard, OnceLock};

/// The command that starts the login shell `shell` of a session: the default program of the PTY library, which starts the
/// shell that `SHELL` names as a login shell (argv[0] is `-` followed by the shell name).
pub fn shell_command(_shell: &str) -> CommandBuilder {
    CommandBuilder::new_default_prog()
}

/// Checks that the file at `path` is executable for the user of the process (`access` with `X_OK`).
pub fn check_executable(path: &std::path::Path) -> Result<(), String> {
    nix::unistd::access(path, nix::unistd::AccessFlags::X_OK).map_err(|error| error.to_string())
}

/// The foreground process group of the terminal of the master, which `tcgetpgrp` names (core
/// docs/spec/process-list.md#foreground-program). `process_group_leader` of the PTY library answers
/// a failure of the call as no group, so this function calls `tcgetpgrp` and reports the failure.
pub fn foreground_group(master: &dyn MasterPty) -> Result<i32, String> {
    let fd = master
        .as_raw_fd()
        .ok_or("read the foreground of the session: the PTY master has no descriptor")?;
    let group = unsafe { libc::tcgetpgrp(fd) };
    if group < 0 {
        return Err(format!(
            "read the foreground of the session: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(group)
}

/// Whether a read or a write of the master failed because no process holds the terminal any more: `EIO`, which Linux
/// answers after the last process closed the slave.
pub fn is_end_of_terminal(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(nix::errno::Errno::EIO as i32)
}

/// The result of one transfer of the master: `Err` when the wait for its readiness failed, `Ok(None)` when the readiness was
/// stale and nothing was transferred, so the caller waits again, and `Ok(Some(result))` for one read or write.
pub type Transfer = std::io::Result<Option<std::io::Result<usize>>>;

/// The two halves of a non-blocking duplicate of the master, which the session task reads and writes through the reactor of
/// tokio. A duplicate shares the file status flags of the master, and the master then serves only ioctl calls. The caller
/// runs inside the runtime of the session task, whose reactor registers the duplicate.
pub fn master_stream(master: &dyn MasterPty) -> Result<(MasterReader, MasterWriter), String> {
    use std::os::fd::BorrowedFd;
    let fd = master.as_raw_fd().ok_or("PTY master fd is unavailable")?;
    // SAFETY: `master` owns `fd` and stays open during this call, and the duplicate owns its own
    // descriptor.
    let duplicate = unsafe { BorrowedFd::borrow_raw(fd) }
        .try_clone_to_owned()
        .map_err(|error| format!("duplicate the PTY master: {error}"))?;
    nix::fcntl::fcntl(
        fd,
        nix::fcntl::FcntlArg::F_SETFL(nix::fcntl::OFlag::O_NONBLOCK | nix::fcntl::OFlag::O_RDWR),
    )
    .map_err(|error| format!("set the PTY master non-blocking: {error}"))?;
    let stream = AsyncFd::new(File::from(duplicate))
        .map_err(|error| format!("register the PTY master: {error}"))?;
    let stream = Arc::new(stream);
    Ok((MasterReader(Arc::clone(&stream)), MasterWriter(stream)))
}

/// The half of the master that the session task reads.
pub struct MasterReader(Arc<AsyncFd<File>>);

impl MasterReader {
    /// Waits until the master is readable and reads it once. A wait that a select drops reads nothing, so the call is safe
    /// to cancel.
    pub async fn read(&mut self, buffer: &mut [u8]) -> Transfer {
        let mut ready = self.0.readable().await?;
        Ok(ready
            .try_io(|stream| stream.get_ref().read(buffer))
            // silent: a stale readiness is no read, and the caller waits again.
            .ok())
    }

    /// Prepares the read of the output that remains after the end of the child. The terminal of macOS and Linux holds that
    /// output while the master is open, so nothing is closed here and `take_master` is not called.
    pub async fn end_of_output(
        &mut self,
        _take_master: impl FnOnce() -> Option<Box<dyn MasterPty + Send>>,
    ) {
    }

    /// Reads the output that the terminal holds now, without waiting: `WouldBlock` when it holds none.
    pub fn read_now(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.0.get_ref().read(buffer)
    }
}

/// The half of the master that the session task writes.
pub struct MasterWriter(Arc<AsyncFd<File>>);

impl MasterWriter {
    /// Waits until the master is writable and writes `data` once. A wait that a select drops writes nothing, so the call is
    /// safe to cancel.
    pub async fn write(&mut self, data: &[u8]) -> Transfer {
        let mut ready = self.0.writable().await?;
        Ok(ready
            .try_io(|stream| stream.get_ref().write(data))
            // silent: a stale readiness is no write, and the caller waits again.
            .ok())
    }
}

/// Whether the output that remains after the end of the child ends: on macOS and Linux a job of the session can hold the
/// terminal and write on, so the session reads one buffer of it.
pub const LAST_OUTPUT_ENDS: bool = false;

/// Closes the master of a session. The terminal of macOS and Linux closes at once.
pub fn close_master(master: Option<Box<dyn MasterPty + Send>>) -> Result<(), String> {
    drop(master);
    Ok(())
}

/// The process group of a session: the child starts a new session (setsid) before its program starts, so its process
/// group is its pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group(pub i32);

impl Group {
    /// The group of the child that a session started.
    pub fn of_child(child: &dyn Child) -> Result<Option<Group>, String> {
        Ok(child.process_id().map(|pid| Group(pid as i32)))
    }

    /// The identifier of the group in the event `sidecar.vt.kill`.
    pub fn id(&self) -> i32 {
        self.0
    }
}

/// Kills the process group of a session with SIGKILL.
pub fn kill_group(group: Option<&Group>) -> Result<KillResult, String> {
    kill_process_group(group.map(|group| group.0))
}

/// Kills the PTY process group when the platform exposes it.
pub fn kill_process_group(group: Option<i32>) -> Result<KillResult, String> {
    let group = group.ok_or("PTY process group is unavailable")?;
    match kill(Pid::from_raw(-group), Signal::SIGKILL) {
        Ok(()) => Ok(KillResult::Sent),
        Err(nix::errno::Errno::ESRCH) => Ok(KillResult::NoSuchProcess),
        #[cfg(target_os = "macos")]
        Err(nix::errno::Errno::EPERM) => {
            // On macOS, a signal to a group whose members are all handling exit() or waiting to
            // be reaped (zombies) returns EPERM. A shell that ends with unread output left is
            // ending while it closes the terminal and waits for the output to drain. Such a
            // group has no process left to end. If a member has not ended, the call fails and
            // records its state.
            let members = crate::platform::process_group::members(group)
                .map_err(|error| format!("kill PTY process group {group}: EPERM; {error}"))?;
            if members.iter().all(|member| member.ended()) {
                return Ok(KillResult::Ending);
            }
            Err(format!(
                "kill PTY process group {group}: EPERM with members {members:?}"
            ))
        }
        Err(error) => Err(format!("kill PTY process group {group}: {error}")),
    }
}

/// Whether the close of a session hangs up its child first, which lets a shell pass the hangup to its jobs.
pub const HANGS_UP: bool = true;

/// The name of the call that kills the process group of a session in the event `sidecar.vt.kill`.
pub const GROUP_KILL: &str = "SIGKILL";

/// The name of the signal of `signal` in the event `sidecar.vt.kill`.
pub fn signal_name(signal: ChildSignal) -> &'static str {
    match signal {
        ChildSignal::Hangup => "SIGHUP",
        ChildSignal::Kill => "SIGKILL",
    }
}

/// Sends `signal` (`SIGHUP` or `SIGKILL`) to the child of a session. The caller holds the child lock and has confirmed that
/// the reaper thread has not reaped the child yet. It returns the pid of the child and what the signal reached.
pub fn signal_child(
    child: &(dyn Child + Send),
    signal: ChildSignal,
) -> Result<(i32, KillResult), String> {
    let pid = child
        .process_id()
        .ok_or_else(|| "PTY child has no process id".to_string())?;
    let pid = i32::try_from(pid).map_err(|_| format!("PTY child process id {pid} is invalid"))?;
    let signal = match signal {
        ChildSignal::Hangup => Signal::SIGHUP,
        ChildSignal::Kill => Signal::SIGKILL,
    };
    match kill(Pid::from_raw(pid), signal) {
        Ok(()) => Ok((pid, KillResult::Sent)),
        // ESRCH: the child has already ended and waits to be reaped. The reaper thread reaps it.
        Err(nix::errno::Errno::ESRCH) => Ok((pid, KillResult::NoSuchProcess)),
        Err(error) => Err(format!("kill PTY child {pid}: {error}")),
    }
}

/// Waits until the child pid ends, without reaping it (WNOWAIT of waitid). The child stays a zombie
/// until it is reaped, so the pid is not reused by another process.
pub fn wait_for_exit(pid: u32) -> Result<(), String> {
    loop {
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(format!("wait for PTY child {pid} to exit: {error}"));
        }
    }
}

/// Serializes the real PTY tests within the Rust test process and across processes.
#[cfg(test)]
pub(crate) fn native_pty_test_lock() -> NativePtyTestLock {
    use std::os::fd::AsRawFd;
    static LOCAL: OnceLock<Mutex<()>> = OnceLock::new();
    let local = LOCAL
        .get_or_init(|| Mutex::new(()))
        .lock()
        // default: this lock serves the tests only; an earlier test that failed holding it was
        // reported, and the later tests go on.
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = std::env::temp_dir().join("soksak-vt-core-pty-tests.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .expect("PTY test lock file must open");
    nix::fcntl::flock(file.as_raw_fd(), nix::fcntl::FlockArg::LockExclusive)
        .expect("PTY test lock must acquire");
    NativePtyTestLock {
        _local: local,
        _file: file,
    }
}

#[cfg(test)]
pub(crate) struct NativePtyTestLock {
    _local: MutexGuard<'static, ()>,
    _file: std::fs::File,
}
