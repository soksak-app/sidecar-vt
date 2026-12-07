//! The operations that Windows does not implement yet. Each answers `<operation>: not implemented on windows`, so a caller
//! reports which operation is missing (docs/spec/vt-core.md#windows-platform).

/// The text of an operation that Windows does not implement.
pub(crate) fn unsupported(operation: &str) -> String {
    format!("{operation}: not implemented on windows")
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
