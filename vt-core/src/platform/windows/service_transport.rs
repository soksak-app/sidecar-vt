//! The transport of the persistent service on Windows (core docs/spec/persistent-services.md#service-transport): the named
//! pipe `\\.\pipe\soksak-service-<executable-name>-<pid>`, whose protected access list `D:P(A;;GA;;;<user SID>)` grants the
//! user of the service alone, which refuses clients of other computers (`PIPE_REJECT_REMOTE_CLIENTS`) and whose first
//! instance fails when another process holds the name (`FILE_FLAG_FIRST_PIPE_INSTANCE`), and the console control events that
//! end the service.
//!
//! The pipe of core is `packages/sok/rust/src/platform/windows/pipe.rs` of the crate soksak-sok. sidecar-vt does not depend
//! on that crate, which is the client and host library of core with its own endpoint protocol, so this module creates the same
//! pipe, with the same name form, access list and flags, through the named pipe server of tokio, which the service already
//! runs on: tokio waits for a client and for each read and write on its reactor, so one task reads a connection while another
//! writes it. The pipe of core is the source of truth: until the copy is removed (the item S329 of docs/features.md), a change
//! of the name form, the access list or the flags is made to both.

use std::ffi::c_void;
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::signal::windows::{CtrlC, CtrlClose, CtrlLogoff, CtrlShutdown};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::core::PCWSTR;

/// The prefix of the name of every service pipe.
const PIPE_PREFIX: &str = r"\\.\pipe\soksak-service-";

/// The half of a connection that the service reads.
pub type ReadHalf = tokio::io::ReadHalf<NamedPipeServer>;

/// The half of a connection that the service writes.
pub type WriteHalf = tokio::io::WriteHalf<NamedPipeServer>;

/// A security descriptor that ConvertStringSecurityDescriptorToSecurityDescriptorW allocated; dropping it frees it.
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is memory that only the creation of a pipe instance reads, and nothing writes it after its creation.
unsafe impl Send for SecurityDescriptor {}
// SAFETY: as above, the descriptor is read only.
unsafe impl Sync for SecurityDescriptor {}

impl SecurityDescriptor {
    /// The descriptor whose protected access list grants GENERIC_ALL to the user of this process alone, so no inherited or
    /// default entry grants another user.
    fn current_user_only() -> Result<SecurityDescriptor, String> {
        let user = super::security::User::current().and_then(|user| user.text())?;
        let sddl = format!("D:P(A;;GA;;;{user})");
        let wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: wide is a NUL-terminated string; descriptor receives memory that Drop frees.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(|error| format!("the security descriptor {sddl}: {error}"))?;
        Ok(SecurityDescriptor(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated with LocalAlloc and is freed once.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// The listener of the service: the pipe name, its security descriptor and the instance that the next client opens.
pub struct Listener {
    address: String,
    security: SecurityDescriptor,
    instance: tokio::sync::Mutex<NamedPipeServer>,
}

impl Listener {
    /// Creates the first instance of the pipe of this service, `\\.\pipe\soksak-service-<executable-name>-<pid>`.
    pub fn bind() -> Result<Listener, String> {
        let executable =
            std::env::current_exe().map_err(|e| format!("bind service pipe: executable: {e}"))?;
        let name = executable
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                format!(
                    "bind service pipe: the executable {} has no name",
                    executable.display()
                )
            })?;
        Listener::bind_at(format!("{PIPE_PREFIX}{name}-{}", std::process::id()))
    }

    /// Creates the first instance of the pipe `address`, which fails when another process holds the name.
    fn bind_at(address: String) -> Result<Listener, String> {
        let security = SecurityDescriptor::current_user_only()
            .map_err(|e| format!("bind service pipe: {e}"))?;
        let instance = instance(&address, &security, true)?;
        Ok(Listener {
            address,
            security,
            instance: tokio::sync::Mutex::new(instance),
        })
    }

    /// The address of the endpoint, the name of the pipe.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The folder that the service removes when it ends: none, because the system removes a pipe with its last handle.
    pub fn folder(&self) -> Option<PathBuf> {
        None
    }

    /// Waits for the next client, creates the instance for the client after it and returns the halves of the connection.
    /// The wait is cancel safe: a client that connected during a cancelled wait is returned by the next accept.
    pub async fn accept(&self) -> Result<(ReadHalf, WriteHalf), String> {
        let mut waiting = self.instance.lock().await;
        waiting
            .connect()
            .await
            .map_err(|e| format!("accept service client: {e}"))?;
        let next = instance(&self.address, &self.security, false)?;
        let connected = std::mem::replace(&mut *waiting, next);
        Ok(tokio::io::split(connected))
    }
}

/// Creates an instance of the pipe address with the access list of security. Every instance refuses clients of other
/// computers; the first fails when the name exists.
fn instance(
    address: &str,
    security: &SecurityDescriptor,
    first: bool,
) -> Result<NamedPipeServer, String> {
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: security.0.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: attributes is a valid SECURITY_ATTRIBUTES whose descriptor lives in security for the call.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                address,
                (&mut attributes as *mut SECURITY_ATTRIBUTES).cast::<c_void>(),
            )
    }
    .map_err(|e| format!("bind service pipe {address}: {e}"))
}

/// The folder of the endpoint `socket` of a previous service that ended without its cleanup: none for a service pipe,
/// which the system removed with the process. Another address is an error.
pub fn previous_folder(socket: &str) -> Result<Option<PathBuf>, String> {
    if socket.starts_with(PIPE_PREFIX) {
        Ok(None)
    } else {
        Err(format!("previous endpoint {socket} is not a service pipe"))
    }
}

/// The termination requests of the service: the console control events CTRL_C, CTRL_CLOSE, CTRL_SHUTDOWN and CTRL_LOGOFF.
/// The process installs their handlers before it creates anything that its exit must remove, so an event ends the serve
/// loop and the cleanup runs; an event that arrives before the serve loop runs is held, and the loop ends with it on its
/// first turn.
pub struct Termination {
    interrupt: CtrlC,
    close: CtrlClose,
    shutdown: CtrlShutdown,
    logoff: CtrlLogoff,
}

impl Termination {
    /// Installs the handlers of the four events. It runs inside the runtime.
    pub fn install() -> Result<Termination, String> {
        use tokio::signal::windows::{ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};
        Ok(Termination {
            interrupt: ctrl_c().map_err(|e| format!("CTRL_C event: {e}"))?,
            close: ctrl_close().map_err(|e| format!("CTRL_CLOSE event: {e}"))?,
            shutdown: ctrl_shutdown().map_err(|e| format!("CTRL_SHUTDOWN event: {e}"))?,
            logoff: ctrl_logoff().map_err(|e| format!("CTRL_LOGOFF event: {e}"))?,
        })
    }

    /// Waits for the next request and returns the name of its event.
    pub async fn requested(&mut self) -> &'static str {
        tokio::select! {
            _ = self.interrupt.recv() => "CTRL_C",
            _ = self.close.recv() => "CTRL_CLOSE",
            _ = self.shutdown.recv() => "CTRL_SHUTDOWN",
            _ = self.logoff.recv() => "CTRL_LOGOFF",
        }
    }
}

/// The output of a connection of the persistent service, a named pipe. A frame on Windows travels as a section handle that
/// the host pulls (core docs/spec/native-surfaces.md), so no line carries a descriptor here.
pub struct SocketOutput(pub WriteHalf);

impl crate::protocol::OutputWriter for SocketOutput {
    async fn write_line(&mut self, line: crate::protocol::OutputLine) -> std::io::Result<()> {
        if let Some(descriptor) = line.descriptor {
            match descriptor {}
        }
        let mut bytes = line.text.into_bytes();
        bytes.push(b'\n');
        self.0.write_all(&bytes).await?;
        self.0.flush().await
    }
}

/// A connected pair for the tests: the client end and the halves of the service end, on a pipe of its own name.
#[cfg(test)]
pub(crate) async fn pair() -> (
    tokio::net::windows::named_pipe::NamedPipeClient,
    (ReadHalf, WriteHalf),
) {
    let listener = Listener::bind_at(format!(
        "{PIPE_PREFIX}test-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ))
    .expect("bind a test pipe");
    let client = tokio::net::windows::named_pipe::ClientOptions::new()
        .open(listener.address())
        .expect("open the test pipe");
    let halves = listener.accept().await.expect("accept the test client");
    (client, halves)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
    use windows::Win32::Security::{
        ACCESS_ALLOWED_ACE, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
        GetSecurityDescriptorControl, PSID, SE_DACL_PROTECTED,
    };
    use windows::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows::Win32::System::SystemServices::ACCESS_ALLOWED_ACE_TYPE;

    /// The access list of a pipe instance as the test judges it: whether it is protected, and each entry as its type, its
    /// access mask and whether its SID is the user of the process.
    #[derive(Debug, PartialEq, Eq)]
    struct AccessList {
        protected: bool,
        entries: Vec<(u32, u32, bool)>,
    }

    /// The access list of the pipe instance, read by its structure. Its SDDL text is not compared: the text names a
    /// well-known SID by an abbreviation, such as `LA` for the built-in Administrator of a CI runner, and other SIDs in
    /// full (S331).
    fn access_list(pipe: &NamedPipeServer) -> AccessList {
        let user = super::super::security::User::current().expect("the user of the test");
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: the handle is an open pipe instance; descriptor receives memory that LocalFree releases.
        let status = unsafe {
            GetSecurityInfo(
                HANDLE(pipe.as_raw_handle()),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                None,
                None,
                None,
                None,
                Some(&mut descriptor),
            )
        };
        assert_eq!(status, ERROR_SUCCESS, "read the security of the pipe");
        let (mut control, mut revision) = (0u16, 0u32);
        // SAFETY: descriptor is the live descriptor read above.
        unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) }
            .expect("read the control of the descriptor");
        let dacl = super::super::security::access_list(descriptor)
            .expect("read the access list")
            .expect("the descriptor has an access list");
        assert!(!dacl.is_null(), "the access list is a NULL list");
        // SAFETY: dacl points to a valid list inside descriptor.
        let count = unsafe { (*dacl).AceCount };
        let entries = (0..u32::from(count))
            .map(|index| {
                let mut entry = std::ptr::null_mut::<c_void>();
                // SAFETY: index is below the entry count of the list, and the call stores a pointer into it.
                unsafe { GetAce(dacl, index, &mut entry) }.expect("read an access entry");
                let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
                // SAFETY: every entry starts with its header.
                let kind = u32::from(unsafe { (*entry).Header.AceType });
                if kind != ACCESS_ALLOWED_ACE_TYPE {
                    return (kind, 0, false);
                }
                // SAFETY: an allowing entry holds its mask and its SID from SidStart on.
                let mask = unsafe { (*entry).Mask };
                let sid = PSID(unsafe { std::ptr::addr_of_mut!((*entry).SidStart) }.cast());
                // EqualSid answers FALSE for two different SIDs, which the crate gives as an error.
                // SAFETY: both SIDs are valid for the call.
                (kind, mask, unsafe { EqualSid(sid, user.sid()) }.is_ok())
            })
            .collect();
        // SAFETY: the descriptor was allocated by LocalAlloc and is released once, after the last read of dacl.
        unsafe {
            LocalFree(Some(HLOCAL(descriptor.0)));
        }
        AccessList {
            protected: control & SE_DACL_PROTECTED.0 != 0,
            entries,
        }
    }

    // The pipe of the service is named for its executable and process, only its user may open it, and a second service
    // cannot take the name (core docs/spec/persistent-services.md#service-transport).
    #[tokio::test]
    async fn the_service_pipe_is_named_for_the_process_and_private_to_its_user() {
        let listener = Listener::bind().expect("bind the service pipe");
        let executable = std::env::current_exe().unwrap();
        let name = executable.file_stem().unwrap().to_str().unwrap();
        assert_eq!(
            listener.address(),
            format!(r"\\.\pipe\soksak-service-{name}-{}", std::process::id())
        );
        assert_eq!(listener.folder(), None);
        // The system maps the generic right GA of the descriptor to the rights of a file, FA (FILE_ALL_ACCESS), when it
        // assigns the descriptor to the new pipe; P is the protection flag, so the list holds no inherited entry. The list
        // is one entry that allows the user of the process.
        assert_eq!(
            access_list(&*listener.instance.lock().await),
            AccessList {
                protected: true,
                entries: vec![(ACCESS_ALLOWED_ACE_TYPE, FILE_ALL_ACCESS.0, true)],
            }
        );
        let second = Listener::bind();
        assert!(
            second
                .as_ref()
                .is_err_and(|error| error.starts_with("bind service pipe ")),
            "{:?}",
            second.as_ref().map(Listener::address)
        );
    }

    // A client line reaches the service end and the service line reaches the client, and the next client finds the
    // instance that the accept created.
    #[tokio::test]
    async fn a_pipe_pair_carries_lines_both_ways() {
        let (client, (read_half, write_half)) = pair().await;
        let (client_read, mut client_write) = tokio::io::split(client);
        client_write.write_all(b"ping\n").await.unwrap();
        let mut line = String::new();
        BufReader::new(read_half)
            .read_line(&mut line)
            .await
            .unwrap();
        assert_eq!(line, "ping\n");
        let mut output = SocketOutput(write_half);
        crate::protocol::OutputWriter::write_line(
            &mut output,
            crate::protocol::OutputLine::from("pong".to_string()),
        )
        .await
        .unwrap();
        let mut answer = String::new();
        BufReader::new(client_read)
            .read_line(&mut answer)
            .await
            .unwrap();
        assert_eq!(answer, "pong\n");
    }

    // Each accept leaves an instance for the next client, so two clients connect one after the other.
    #[tokio::test]
    async fn each_accept_leaves_an_instance_for_the_next_client() {
        let listener = Listener::bind_at(format!(
            "{PIPE_PREFIX}test-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ))
        .unwrap();
        for _ in 0..2 {
            let _client = tokio::net::windows::named_pipe::ClientOptions::new()
                .open(listener.address())
                .expect("open the pipe");
            listener.accept().await.expect("accept the client");
        }
    }

    // A previous endpoint on a service pipe leaves no folder; another address is not one of a service.
    #[test]
    fn a_previous_pipe_has_no_folder() {
        assert_eq!(
            previous_folder(r"\\.\pipe\soksak-service-vt-1234"),
            Ok(None)
        );
        assert!(previous_folder(r"C:\Temp\service.sock").is_err());
    }
}
