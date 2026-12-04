use portable_pty::MasterPty;

/// The number of bytes in the PTY input queue that the master wrote and the child has not read yet.
pub fn pending_input(master: &dyn MasterPty) -> Result<usize, String> {
    let fd = master.as_raw_fd().ok_or("PTY master fd is unavailable")?;
    let mut pending: libc::c_int = 0;
    // The xnu (BSD-derived) PTY shares a struct tty between the master and the slave. A write
    // by the master goes into t_rawq/t_canq through line-discipline input processing, and
    // FIONREAD (ttnread) returns their sum: the bytes the master wrote that the child has not
    // read yet. TIOCOUTQ reads t_outq, the output the child wrote, so it is not this value
    // (both were measured in the ownership check to tell them apart). In canonical mode, a line
    // that is not complete yet stays in the assembly buffer of t_rawq and is not counted.
    let result = unsafe { libc::ioctl(fd, libc::FIONREAD, &mut pending) };
    if result < 0 {
        return Err(format!(
            "read PTY pending input: {}",
            std::io::Error::last_os_error()
        ));
    }
    usize::try_from(pending).map_err(|_| format!("PTY pending input {pending} is negative"))
}
