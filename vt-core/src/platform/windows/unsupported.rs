//! The operations that Windows does not implement yet. Each answers `<operation>: not implemented on windows`, so a caller
//! reports which operation is missing (docs/spec/vt-core.md#windows-platform).

/// The text of an operation that Windows does not implement.
pub(crate) fn unsupported(operation: &str) -> String {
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

pub mod service_transport {
    use std::path::PathBuf;
    use tokio::net::windows::named_pipe::NamedPipeServer;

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
    pub(crate) async fn pair() -> (
        tokio::net::windows::named_pipe::NamedPipeClient,
        (ReadHalf, WriteHalf),
    ) {
        panic!("{}", super::unsupported("a pipe pair"))
    }
}
