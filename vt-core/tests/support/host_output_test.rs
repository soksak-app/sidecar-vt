//! The output of a connection as the host of the persistent transport receives it: over an in-memory pipe whose capacity
//! a test chooses, or from the Unix socket of a service (`SocketLines`). The host reads each image envelope with the
//! descriptor of its frame and closes the descriptor once it checked it, so the output fails, and the serve loop with it, when an image envelope of Linux comes without a sealed
//! memfd of the size of its frame or another line carries a descriptor (core
//! docs/spec/native-surfaces.md#image-frames-on-linux). The token of macOS travels without a descriptor.

#![allow(dead_code)]

use soksak_sidecar_vt_core::protocol::{OutputLine, OutputWriter};
#[cfg(unix)]
use tokio::io::{AsyncRead, ReadBuf};
use tokio::io::{AsyncWrite, AsyncWriteExt, DuplexStream};

/// The output of the serve loop and the pipe from which the test reads its lines.
pub fn pair(capacity: usize) -> (HostOutput<DuplexStream>, DuplexStream) {
    let (output, lines) = tokio::io::duplex(capacity);
    (HostOutput(output), lines)
}

/// The host that writes the lines it receives to a pipe or a buffer of the test.
pub struct HostOutput<W>(pub W);

impl<W: AsyncWrite + Unpin + Send> OutputWriter for HostOutput<W> {
    async fn write_line(&mut self, line: OutputLine) -> std::io::Result<()> {
        let image = line.text.contains(r#""token":{"kind":"memfd"}"#);
        match (line.descriptor, image) {
            (Some(descriptor), true) => check_memfd(&line.text, descriptor)?,
            (None, false) => {}
            (Some(_), false) => {
                return Err(refused(format!(
                    "a line that is not an image envelope carries a descriptor: {}",
                    line.text
                )));
            }
            (None, true) => {
                return Err(refused(format!(
                    "an image envelope carries no descriptor: {}",
                    line.text
                )));
            }
        }
        self.0.write_all(line.text.as_bytes()).await?;
        self.0.write_all(b"\n").await?;
        self.0.flush().await
    }
}

fn refused(reason: String) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, reason)
}

/// Only Linux sends a memfd with an image envelope. The descriptor is the type of the platform, which has no value on
/// Windows (S331).
#[cfg(not(target_os = "linux"))]
fn check_memfd(
    text: &str,
    _descriptor: soksak_sidecar_vt_core::platform::Descriptor,
) -> std::io::Result<()> {
    Err(refused(format!("a memfd token outside Linux: {text}")))
}

/// Checks that the descriptor is a memfd of width x 4 x height bytes that can neither shrink nor grow, and closes it.
#[cfg(target_os = "linux")]
fn check_memfd(text: &str, descriptor: std::os::fd::OwnedFd) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let envelope: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| refused(format!("parse the image envelope {text}: {error}")))?;
    let image = &envelope["body"]["image"];
    let (Some(width), Some(height)) = (image["width"].as_u64(), image["height"].as_u64()) else {
        return Err(refused(format!(
            "the image envelope names no width and height: {text}"
        )));
    };
    let seals = unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_GET_SEALS) };
    if seals < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let required = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW;
    if seals & required != required {
        return Err(refused(format!(
            "the memfd of {text} has the seals {seals:#x}, not shrink and grow"
        )));
    }
    let size = std::fs::File::from(descriptor).metadata()?.len();
    if size != width * 4 * height {
        return Err(refused(format!(
            "the memfd of {text} holds {size} bytes, not width x 4 x height"
        )));
    }
    Ok(())
}

/// The bytes of the socket of a service as a host reads them: each read is one `recvmsg`, which receives the descriptor
/// of an image envelope with the bytes of its line, and the host closes the descriptor. A read of a Unix stream socket
/// ends with the bytes of a message that carries descriptors, so a read can return fewer bytes than the socket holds; the
/// reader of tokio takes such a read for a drained socket and waits for the next readiness, which the service may never
/// cause (docs/spec/vt-core.md#linux-platform). This reader waits for readiness only after a read that would block.
/// Windows has no Unix socket: its service listens on a named pipe, whose lines carry no descriptor (S331).
#[cfg(unix)]
pub struct SocketLines(pub tokio::net::unix::OwnedReadHalf);

/// The flags of each `recvmsg`: Linux marks a received descriptor close-on-exec as it arrives; macOS has no such flag and
/// sends no descriptor with a line, and the reader closes a received descriptor at once on both.
#[cfg(target_os = "linux")]
const RECEIVE_FLAGS: nix::sys::socket::MsgFlags = nix::sys::socket::MsgFlags::MSG_CMSG_CLOEXEC;
#[cfg(target_os = "macos")]
const RECEIVE_FLAGS: nix::sys::socket::MsgFlags = nix::sys::socket::MsgFlags::empty();

#[cfg(unix)]
impl AsyncRead for SocketLines {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        context: &mut std::task::Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::os::fd::AsRawFd;
        let stream: &tokio::net::UnixStream = self.0.as_ref();
        loop {
            std::task::ready!(stream.poll_read_ready(context))?;
            let unfilled = buffer.initialize_unfilled();
            let read = stream.try_io(tokio::io::Interest::READABLE, || {
                let mut space = nix::cmsg_space!([std::os::fd::RawFd; 4]);
                let mut slices = [std::io::IoSliceMut::new(unfilled)];
                let message = nix::sys::socket::recvmsg::<()>(
                    stream.as_raw_fd(),
                    &mut slices,
                    Some(&mut space),
                    RECEIVE_FLAGS,
                )
                .map_err(std::io::Error::from)?;
                for control in message.cmsgs() {
                    if let nix::sys::socket::ControlMessageOwned::ScmRights(descriptors) = control {
                        for descriptor in descriptors {
                            // SAFETY: recvmsg installed the descriptor in this process, and nothing else owns it.
                            drop(unsafe {
                                <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(
                                    descriptor,
                                )
                            });
                        }
                    }
                }
                Ok(message.bytes)
            });
            match read {
                Ok(bytes) => {
                    buffer.advance(bytes);
                    return std::task::Poll::Ready(Ok(()));
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(error) => return std::task::Poll::Ready(Err(error)),
            }
        }
    }
}
