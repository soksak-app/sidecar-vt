//! The operations that Windows does not implement yet. Each answers `<operation>: not implemented on windows`, so a caller
//! reports which operation is missing (docs/spec/vt-core.md#windows-platform).

/// The text of an operation that Windows does not implement.
fn unsupported(operation: &str) -> String {
    format!("{operation}: not implemented on windows")
}

/// The I/O error of an operation that Windows does not implement.
fn unsupported_io(operation: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, unsupported(operation))
}

pub mod frame {
    /// The token of the image envelope of a frame, a section that Windows does not draw yet.
    pub(crate) fn image_token(
        _frame: &crate::frame::Frame,
    ) -> Result<crate::frame::ImageToken, String> {
        Err(super::unsupported("the image token of a frame"))
    }
}

/// The bytes that the master wrote and the child has not read.
pub fn pending_input(_master: &dyn portable_pty::MasterPty) -> Result<usize, String> {
    Err(unsupported("read PTY pending input"))
}

pub mod files {
    use super::unsupported_io;
    use std::fs::File;
    use std::io::Result;
    use std::path::Path;

    pub fn create_private_directories(_path: &Path) -> Result<()> {
        Err(unsupported_io("create a private folder"))
    }

    pub fn create_private_directory(_path: &Path) -> Result<()> {
        Err(unsupported_io("create a private folder"))
    }

    pub fn make_private_directory(_path: &Path) -> Result<()> {
        Err(unsupported_io("make a folder private"))
    }

    pub fn private_directory_fault(_path: &Path, _metadata: &std::fs::Metadata) -> Option<String> {
        Some(super::unsupported("check a private folder"))
    }

    pub fn open_private_append(_path: &Path) -> Result<File> {
        Err(unsupported_io("open a private file"))
    }

    pub fn create_private_file(_path: &Path) -> Result<File> {
        Err(unsupported_io("create a private file"))
    }

    /// Who may use a private file of the user of the process: read and write it, or also run it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Access {
        Private,
        Executable,
    }

    pub fn has_access(_metadata: &std::fs::Metadata, _access: Access) -> bool {
        false
    }

    pub fn private_temporary_file_in(
        _folder: &Path,
        _access: Access,
    ) -> Result<tempfile::NamedTempFile> {
        Err(unsupported_io("create a private temporary file"))
    }

    pub fn open_private_lock(_path: &Path) -> Result<File> {
        Err(unsupported_io("open a lock file"))
    }

    pub fn try_lock(_file: &File) -> Result<bool> {
        Err(unsupported_io("lock a file"))
    }

    pub fn unlock(_file: &File) -> Result<()> {
        Err(unsupported_io("unlock a file"))
    }

    /// The identity of a file as last seen.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Stamp;

    pub fn stamp(_path: &Path) -> Option<Stamp> {
        None
    }
}

pub mod file_watch {
    use std::path::Path;
    use std::sync::Arc;

    pub type Changed = Arc<dyn Fn(&[Change]) + Send + Sync>;
    pub type Failed = Arc<dyn Fn(String) + Send + Sync>;

    pub struct Change {
        pub vnode: &'static str,
        pub flags: Vec<&'static str>,
    }

    pub fn watch_file(
        path: &Path,
        _changed: Changed,
        _failed: Failed,
    ) -> Result<Box<dyn FnOnce() + Send>, String> {
        Err(super::unsupported(&format!("watch {}", path.display())))
    }
}

pub mod locale {
    pub const UTF8_CTYPE: &str = "C.UTF-8";

    pub fn codes() -> Result<(Option<String>, Option<String>), String> {
        Err(super::unsupported("read the locale of the system"))
    }

    pub fn installed(_name: &str) -> bool {
        false
    }
}

pub mod process_group {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TerminalMember {
        pub member: crate::process_list::Member,
        pub parent: i32,
    }

    pub fn terminal(device: u32) -> Result<Vec<TerminalMember>, String> {
        Err(super::unsupported(&format!(
            "list the processes of terminal {device}"
        )))
    }

    pub fn controlling_terminal(pid: i32) -> Result<u32, String> {
        Err(super::unsupported(&format!(
            "read the terminal of process {pid}"
        )))
    }
}

pub mod process_info {
    use crate::process_list::Process;

    pub fn process(group: i32, pid: i32) -> Process {
        Process {
            group,
            pid,
            command: None,
            arguments: None,
            cwd: None,
            started: None,
            error: Some(super::unsupported(&format!("read process {pid}"))),
        }
    }

    pub fn start(pid: i32) -> Result<u64, String> {
        Err(super::unsupported(&format!(
            "read the start of process {pid}"
        )))
    }
}

pub mod process_watch {
    use std::collections::BTreeSet;

    pub struct ProcessWatch {
        watched: BTreeSet<i32>,
    }

    #[derive(Debug, Default, PartialEq, Eq)]
    pub struct Update {
        pub ended: bool,
        pub refused: Vec<String>,
    }

    impl ProcessWatch {
        pub fn new() -> Result<ProcessWatch, String> {
            Err(super::unsupported("create the process watch"))
        }

        pub fn watched(&self) -> &BTreeSet<i32> {
            &self.watched
        }

        pub fn add(&mut self, pids: &BTreeSet<i32>) -> Update {
            Update {
                ended: false,
                refused: pids
                    .iter()
                    .map(|pid| super::unsupported(&format!("watch process {pid}")))
                    .collect(),
            }
        }

        pub fn clear(&mut self) -> Vec<String> {
            Vec::new()
        }

        pub async fn changed(&mut self) -> Result<(), String> {
            Err(super::unsupported("wait for the process watch"))
        }
    }
}

pub mod stall_sample {
    pub fn sample_threads(_path: &std::path::Path) -> Result<(), String> {
        Err(super::unsupported("sample the threads"))
    }
}

pub mod service_transport {
    use std::path::PathBuf;
    use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer};

    pub type ReadHalf = tokio::io::ReadHalf<NamedPipeServer>;
    pub type WriteHalf = tokio::io::WriteHalf<NamedPipeServer>;

    pub struct Listener;

    impl Listener {
        pub fn bind() -> Result<Listener, String> {
            Err(super::unsupported("listen on the service pipe"))
        }

        pub fn address(&self) -> &str {
            ""
        }

        pub fn folder(&self) -> Option<PathBuf> {
            None
        }

        pub async fn accept(&self) -> Result<(ReadHalf, WriteHalf), String> {
            Err(super::unsupported("accept a service client"))
        }
    }

    pub fn previous_folder(_socket: &str) -> Result<Option<PathBuf>, String> {
        Ok(None)
    }

    pub struct Termination;

    impl Termination {
        pub fn install() -> Result<Termination, String> {
            Err(super::unsupported(
                "the termination requests of the service",
            ))
        }

        pub async fn requested(&mut self) -> &'static str {
            std::future::pending().await
        }
    }

    pub struct SocketOutput(pub WriteHalf);

    impl crate::protocol::OutputWriter for SocketOutput {
        async fn write_line(&mut self, _line: crate::protocol::OutputLine) -> std::io::Result<()> {
            Err(super::unsupported_io("write the service pipe"))
        }
    }

    #[cfg(test)]
    pub(crate) async fn pair() -> (NamedPipeClient, (ReadHalf, WriteHalf)) {
        panic!("{}", super::unsupported("a pipe pair"))
    }
}

pub mod pty {
    use super::super::super::pty::{ChildSignal, KillResult};
    use portable_pty::{Child, CommandBuilder, MasterPty};

    pub fn shell_command(shell: &str) -> CommandBuilder {
        CommandBuilder::new(shell)
    }

    pub fn check_executable(_path: &std::path::Path) -> Result<(), String> {
        Err(super::unsupported("check an executable"))
    }

    pub fn foreground_group(_master: &dyn MasterPty) -> Result<i32, String> {
        Err(super::unsupported("read the foreground of the session"))
    }

    pub fn is_end_of_terminal(_error: &std::io::Error) -> bool {
        false
    }

    pub type Transfer = std::io::Result<Option<std::io::Result<usize>>>;

    pub fn master_stream(_master: &dyn MasterPty) -> Result<(MasterReader, MasterWriter), String> {
        Err(super::unsupported("read and write the PTY master"))
    }

    pub struct MasterReader;

    impl MasterReader {
        pub async fn read(&mut self, _buffer: &mut [u8]) -> Transfer {
            Err(super::unsupported_io("read the PTY master"))
        }

        pub async fn end_of_output(
            &mut self,
            _take_master: impl FnOnce() -> Option<Box<dyn MasterPty + Send>>,
        ) {
        }

        pub fn read_now(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
            Err(super::unsupported_io("read the PTY master"))
        }
    }

    pub struct MasterWriter;

    impl MasterWriter {
        pub async fn write(&mut self, _data: &[u8]) -> Transfer {
            Err(super::unsupported_io("write the PTY master"))
        }
    }

    #[derive(Debug)]
    pub struct Group;

    impl Group {
        pub fn of_child(_child: &dyn Child) -> Result<Option<Group>, String> {
            Err(super::unsupported("make the process group of a session"))
        }

        pub fn id(&self) -> i32 {
            0
        }
    }

    pub fn kill_group(_group: Option<&Group>) -> Result<KillResult, String> {
        Err(super::unsupported("kill the process group of a session"))
    }

    pub const HANGS_UP: bool = false;

    pub const GROUP_KILL: &str = "TerminateJobObject";

    pub fn signal_name(_signal: ChildSignal) -> &'static str {
        "TerminateProcess"
    }

    pub fn signal_child(
        _child: &(dyn Child + Send),
        _signal: ChildSignal,
    ) -> Result<(i32, KillResult), String> {
        Err(super::unsupported("end the child of a session"))
    }

    pub fn wait_for_exit(pid: u32) -> Result<(), String> {
        Err(super::unsupported(&format!(
            "wait for PTY child {pid} to exit"
        )))
    }

    #[cfg(test)]
    pub(crate) fn native_pty_test_lock() -> NativePtyTestLock {
        NativePtyTestLock
    }

    #[cfg(test)]
    pub(crate) struct NativePtyTestLock;
}
