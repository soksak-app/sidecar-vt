//! The operations that Linux does not implement.

use portable_pty::MasterPty;

/// The bytes that the master wrote and the child has not read. A Linux master answers FIONREAD with the output of the
/// child, and the input queue of the slave is readable only through a descriptor of the slave; a write of the master
/// reaches that queue later, when a kernel worker moves it from the buffer of the PTY port, so no reading of the
/// queue states the bytes of a write that returned (docs/spec/vt-core.md#linux-platform).
pub fn pending_input(_master: &dyn MasterPty) -> Result<usize, String> {
    Err("read PTY pending input: not implemented on linux".to_string())
}
