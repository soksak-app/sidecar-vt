//! The PTY of a session on each platform: the forms that every platform shares, and the calls of the platform, which
//! `platform/unix/pty.rs` and `platform/windows/pty.rs` implement with the same names.

use portable_pty::MasterPty;

#[cfg(unix)]
pub use crate::platform::unix::pty::*;
#[cfg(windows)]
pub use crate::platform::windows::pty::*;

/// The number of bytes in the PTY input queue that the master wrote and the child has not read yet.
/// This is a diagnostic measurement.
pub fn pending_input(master: &dyn MasterPty) -> Result<usize, String> {
    crate::platform::pending_input(master)
}

/// What a signal to a process or a group reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillResult {
    /// The signal was sent.
    Sent,
    /// The operating system answered ESRCH: nothing with that identifier exists any more.
    NoSuchProcess,
    /// The operating system answered EPERM because every member of the group is ending and waits to
    /// be reaped.
    Ending,
}

impl KillResult {
    /// The value of the field `result` of the event `sidecar.vt.kill`.
    pub fn name(self) -> &'static str {
        match self {
            KillResult::Sent => "sent",
            KillResult::NoSuchProcess => "ESRCH",
            KillResult::Ending => "EPERM: the members are ending",
        }
    }
}

/// What the close of a session asks of its child: a hangup, which lets a shell pass it to its jobs, or the end of the
/// child. The platform names the call of each in `signal_name`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildSignal {
    Hangup,
    Kill,
}
