//! The transport of the persistent service on macOS and Linux (core docs/spec/persistent-services.md#service-transport): a
//! Unix domain socket in a private folder `/tmp/spv-<uuid>`, whose short path stays below the 104-byte limit of a socket
//! path on macOS, and the termination signals that end the service.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{Signal, SignalKind, signal};
use uuid::Uuid;

/// The half of a connection that the service reads.
pub type ReadHalf = tokio::net::unix::OwnedReadHalf;

/// The half of a connection that the service writes.
pub type WriteHalf = tokio::net::unix::OwnedWriteHalf;

/// The listener of the service: the socket and the private folder that holds it.
pub struct Listener {
    listener: UnixListener,
    folder: PathBuf,
    address: String,
}

impl Listener {
    /// Creates the private folder of the socket and listens on `service.sock` in it.
    pub fn bind() -> Result<Listener, String> {
        let folder = PathBuf::from("/tmp").join(format!("spv-{}", Uuid::new_v4()));
        fs::create_dir(&folder).map_err(|e| format!("create socket directory: {e}"))?;
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("secure socket directory: {e}"))?;
        let socket = folder.join("service.sock");
        let listener =
            UnixListener::bind(&socket).map_err(|e| format!("bind service socket: {e}"))?;
        Ok(Listener {
            listener,
            folder,
            address: socket.to_string_lossy().into_owned(),
        })
    }

    /// The address of the endpoint, the path of the socket.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The folder that the service removes when it ends: the folder of the socket.
    pub fn folder(&self) -> Option<PathBuf> {
        Some(self.folder.clone())
    }

    /// Waits for the next client and returns the halves of its connection.
    pub async fn accept(&self) -> Result<(ReadHalf, WriteHalf), String> {
        let (stream, _) = self
            .listener
            .accept()
            .await
            .map_err(|e| format!("accept service client: {e}"))?;
        Ok(stream.into_split())
    }
}

/// The folder of the socket `socket` of a previous service that ended without its cleanup. Only a folder `/tmp/spv-*`,
/// which a service creates, is named; a socket elsewhere is an error.
pub fn previous_folder(socket: &str) -> Result<Option<PathBuf>, String> {
    let socket = Path::new(socket);
    let owned = socket.parent().filter(|directory| {
        directory.parent() == Some(Path::new("/tmp"))
            && directory
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("spv-"))
    });
    match owned {
        Some(directory) => Ok(Some(directory.to_path_buf())),
        None => Err(format!(
            "previous socket {} is not in a service socket directory",
            socket.display()
        )),
    }
}

/// The termination requests of the process: SIGTERM and SIGINT. `install` replaces the default
/// action of both signals, which ends the process without its cleanup, so the process installs it
/// before it creates anything that its exit must remove. A signal that arrives before the serve
/// loop runs is held, and the loop ends with it on its first turn.
pub struct Termination {
    terminate: Signal,
    interrupt: Signal,
}

impl Termination {
    /// Installs the handlers of SIGTERM and SIGINT. It runs inside the runtime.
    pub fn install() -> Result<Termination, String> {
        Ok(Termination {
            terminate: signal(SignalKind::terminate())
                .map_err(|e| format!("terminate signal: {e}"))?,
            interrupt: signal(SignalKind::interrupt())
                .map_err(|e| format!("interrupt signal: {e}"))?,
        })
    }

    /// Waits for the next termination request and returns the name of its signal.
    pub async fn requested(&mut self) -> &'static str {
        tokio::select! {
            _ = self.terminate.recv() => "SIGTERM",
            _ = self.interrupt.recv() => "SIGINT",
        }
    }
}

/// The output of a connection of the persistent service, a Unix domain socket. A line with a descriptor is sent with
/// `sendmsg` and the descriptor as `SCM_RIGHTS` ancillary data with the first bytes of the line, so the host reads the
/// descriptor with the bytes of its line (core docs/spec/native-surfaces.md#image-frames-on-linux); the descriptor is
/// closed after the send.
pub struct SocketOutput(pub WriteHalf);

impl crate::protocol::OutputWriter for SocketOutput {
    async fn write_line(&mut self, line: crate::protocol::OutputLine) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        let mut bytes = line.text.into_bytes();
        bytes.push(b'\n');
        let mut sent = 0;
        if let Some(descriptor) = line.descriptor {
            let stream: &UnixStream = self.0.as_ref();
            sent = stream
                .async_io(tokio::io::Interest::WRITABLE, || {
                    let descriptors = [descriptor.as_raw_fd()];
                    nix::sys::socket::sendmsg::<()>(
                        stream.as_raw_fd(),
                        &[std::io::IoSlice::new(&bytes)],
                        &[nix::sys::socket::ControlMessage::ScmRights(&descriptors)],
                        nix::sys::socket::MsgFlags::empty(),
                        None,
                    )
                    .map_err(std::io::Error::from)
                })
                .await?;
        }
        self.0.write_all(&bytes[sent..]).await?;
        self.0.flush().await
    }
}

/// A connected pair for the tests: the client stream and the halves of the service end.
#[cfg(test)]
pub(crate) async fn pair() -> (UnixStream, (ReadHalf, WriteHalf)) {
    let (client, server) = UnixStream::pair().expect("create a socket pair");
    (client, server.into_split())
}
