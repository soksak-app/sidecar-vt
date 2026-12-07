//! The PTY calls of Windows: the pseudoconsole (ConPTY) of the PTY library, whose output and input are blocking anonymous
//! pipes, read and written by a thread each; the job object that holds the processes of a session; the end of the child
//! with `TerminateProcess` and of its job with `TerminateJobObject`; and the wait for the end of the child.
//!
//! A pseudoconsole hands the last output of a program over only when it closes, and its close (`ClosePseudoConsole`)
//! waits until that output is read on Windows releases before Windows 11 24H2. So the reader thread reads the output pipe
//! until its end in every state: it hands each read to the session task, and after the task dropped its reader it reads
//! and discards, and the master closes on a thread of its own.

use crate::platform::pty::{ChildSignal, KillResult};
use portable_pty::{Child, CommandBuilder, MasterPty};
use std::io::{ErrorKind, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use tokio::sync::mpsc;
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{
    INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, TerminateProcess, WaitForSingleObject,
};
use windows::core::PCWSTR;

/// The command that starts the login shell `shell` of a session, the command interpreter that `ComSpec` names (core
/// docs/spec/terminal-runtime.md): Windows has no login form of a shell, and the PTY library starts `ComSpec` without
/// `SHELL` for its default program.
pub fn shell_command(shell: &str) -> CommandBuilder {
    CommandBuilder::new(shell)
}

/// Checks that Windows runs the file at `path`: its extension is one of `PATHEXT`, the extensions of the programs that the
/// command interpreter starts.
pub fn check_executable(path: &std::path::Path) -> Result<(), String> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .ok_or("the file has no extension that Windows runs")?;
    let known = std::env::var("PATHEXT").map_err(|error| format!("read PATHEXT: {error}"))?;
    if known.split(';').any(|known| {
        known
            .trim_start_matches('.')
            .eq_ignore_ascii_case(extension)
    }) {
        Ok(())
    } else {
        Err(format!(
            "its extension .{extension} is not one of PATHEXT {known}"
        ))
    }
}

/// The foreground of the terminal, which a pseudoconsole does not name (docs/spec/vt-core.md#windows-platform).
pub fn foreground_group(_master: &dyn MasterPty) -> Result<i32, String> {
    Err(super::unsupported::unsupported(
        "read the foreground of the session",
    ))
}

/// The error of `ReadFile` or `WriteFile` on a pipe whose other end closed.
const ERROR_BROKEN_PIPE: i32 = 109;
/// The error of `WriteFile` on a pipe whose reading end is closing.
const ERROR_NO_DATA: i32 = 232;

/// Whether a read or a write of the master failed because the pseudoconsole closed its end of the pipe.
pub fn is_end_of_terminal(error: &std::io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(ERROR_BROKEN_PIPE | ERROR_NO_DATA)
    )
}

/// The result of one transfer of the master: `Err` when the thread of the transfer ended, `Ok(None)` for no transfer,
/// which Windows does not answer, and `Ok(Some(result))` for one read or write.
pub type Transfer = std::io::Result<Option<std::io::Result<usize>>>;

/// The bytes of one read of the output pipe.
const READ_BYTES: usize = 64 * 1024;
/// The most bytes of one write to the input pipe, so a long input is written and counted in parts.
const WRITE_BYTES: usize = 64 * 1024;

/// The reader and the writer of the pipes of the pseudoconsole, each served by a thread of its own: a blocking anonymous
/// pipe has no readiness that the reactor of tokio waits for.
pub fn master_stream(master: &dyn MasterPty) -> Result<(MasterReader, MasterWriter), String> {
    let mut output = master
        .try_clone_reader()
        .map_err(|error| format!("read the PTY master: {error}"))?;
    let mut input = master
        .take_writer()
        .map_err(|error| format!("write the PTY master: {error}"))?;
    // One read waits in the channel, so a session task that stops reading stops the reads of the thread.
    let (chunks, chunk_receiver) = mpsc::channel::<std::io::Result<Vec<u8>>>(1);
    std::thread::Builder::new()
        .name("pty-reader".into())
        .spawn(move || {
            let mut buffer = vec![0; READ_BYTES];
            let mut delivering = true;
            loop {
                let read = match output.read(&mut buffer) {
                    Ok(0) => Ok(Vec::new()),
                    Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                    Err(error) if is_end_of_terminal(&error) => Ok(Vec::new()),
                    Ok(size) => Ok(buffer[..size].to_vec()),
                    Err(error) => Err(error),
                };
                let last = !matches!(&read, Ok(chunk) if !chunk.is_empty());
                // A session task that dropped its reader reads no more, and the thread reads on and discards, so the
                // pseudoconsole can close.
                if delivering && chunks.blocking_send(read).is_err() {
                    delivering = false;
                }
                if last {
                    return;
                }
            }
        })
        .map_err(|error| format!("start the PTY reader thread: {error}"))?;
    let (writes, write_receiver) = std::sync::mpsc::channel::<Vec<u8>>();
    let (results, result_receiver) = mpsc::channel::<std::io::Result<usize>>(1);
    std::thread::Builder::new()
        .name("pty-writer".into())
        .spawn(move || {
            // The thread ends when the session task drops its writer, which closes the channel of the writes.
            for data in write_receiver {
                let written = input
                    .write_all(&data)
                    .and_then(|()| input.flush())
                    .map(|()| data.len());
                if results.blocking_send(written).is_err() {
                    return;
                }
            }
        })
        .map_err(|error| format!("start the PTY writer thread: {error}"))?;
    Ok((
        MasterReader {
            chunks: chunk_receiver,
            pending: Vec::new(),
            offset: 0,
            ended: false,
            failure: None,
        },
        MasterWriter {
            writes,
            results: result_receiver,
            in_flight: false,
        },
    ))
}

/// The half of the master that the session task reads: the reads of the reader thread, one of them held at a time.
pub struct MasterReader {
    chunks: mpsc::Receiver<std::io::Result<Vec<u8>>>,
    /// The read that was handed over in part, and the offset of its first byte that was not handed over.
    pending: Vec<u8>,
    offset: usize,
    /// The output ended: the reader thread read the end of the pipe.
    ended: bool,
    /// The failure of the close of the master in `end_of_output`, which the next `read_now` returns.
    failure: Option<std::io::Error>,
}

impl MasterReader {
    /// Hands over the bytes of the pending read, or waits for the next read of the thread. The wait of a channel that a
    /// select drops takes nothing, so the call is safe to cancel. The end of the output is a read of 0 bytes.
    pub async fn read(&mut self, buffer: &mut [u8]) -> Transfer {
        if self.offset == self.pending.len() && !self.ended {
            match self.chunks.recv().await {
                Some(Ok(chunk)) if chunk.is_empty() => self.ended = true,
                Some(Ok(chunk)) => {
                    self.pending = chunk;
                    self.offset = 0;
                }
                Some(Err(error)) => return Ok(Some(Err(error))),
                None => self.ended = true,
            }
        }
        Ok(Some(Ok(self.take(buffer))))
    }

    /// Copies the pending bytes into `buffer` and returns their number.
    fn take(&mut self, buffer: &mut [u8]) -> usize {
        let size = buffer.len().min(self.pending.len() - self.offset);
        buffer[..size].copy_from_slice(&self.pending[self.offset..self.offset + size]);
        self.offset += size;
        size
    }

    /// Closes the master, so the pseudoconsole hands over the last output of the child and closes its output pipe, and
    /// gathers that output until the end of the pipe; `read_now` then hands it over.
    pub async fn end_of_output(
        &mut self,
        take_master: impl FnOnce() -> Option<Box<dyn MasterPty + Send>>,
    ) {
        if let Err(error) = close_master(take_master()) {
            self.failure = Some(std::io::Error::other(error));
            return;
        }
        let mut gathered = self.pending.split_off(self.offset);
        while !self.ended {
            match self.chunks.recv().await {
                Some(Ok(chunk)) if chunk.is_empty() => self.ended = true,
                Some(Ok(chunk)) => gathered.extend_from_slice(&chunk),
                Some(Err(error)) => {
                    self.failure = Some(error);
                    break;
                }
                None => self.ended = true,
            }
        }
        self.pending = gathered;
        self.offset = 0;
    }

    /// Hands over the output that the reader holds now, without waiting: `WouldBlock` when it holds none and the output
    /// has not ended, 0 at its end.
    pub fn read_now(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.offset < self.pending.len() {
            return Ok(self.take(buffer));
        }
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        if self.ended {
            return Ok(0);
        }
        match self.chunks.try_recv() {
            Ok(Ok(chunk)) if chunk.is_empty() => {
                self.ended = true;
                Ok(0)
            }
            Ok(Ok(chunk)) => {
                self.pending = chunk;
                self.offset = 0;
                Ok(self.take(buffer))
            }
            Ok(Err(error)) => Err(error),
            Err(mpsc::error::TryRecvError::Empty) => Err(ErrorKind::WouldBlock.into()),
            Err(mpsc::error::TryRecvError::Disconnected) => {
                self.ended = true;
                Ok(0)
            }
        }
    }
}

/// The half of the master that the session task writes: the writes of the writer thread, one at a time.
pub struct MasterWriter {
    writes: std::sync::mpsc::Sender<Vec<u8>>,
    results: mpsc::Receiver<std::io::Result<usize>>,
    /// A write was handed to the thread and its result was not taken yet.
    in_flight: bool,
}

impl MasterWriter {
    /// Writes up to `WRITE_BYTES` of `data` and returns their number. A call that a select drops leaves its write with the
    /// thread, and the next call, which the session task makes with the same queued bytes, takes its result, so the call
    /// is safe to cancel.
    pub async fn write(&mut self, data: &[u8]) -> Transfer {
        if !self.in_flight {
            let part = data[..data.len().min(WRITE_BYTES)].to_vec();
            self.writes.send(part).map_err(|_| {
                std::io::Error::new(ErrorKind::BrokenPipe, "the PTY writer thread ended")
            })?;
            self.in_flight = true;
        }
        let written = self.results.recv().await.ok_or_else(|| {
            std::io::Error::new(ErrorKind::BrokenPipe, "the PTY writer thread ended")
        })?;
        self.in_flight = false;
        Ok(Some(written))
    }
}

/// Whether the output that remains after the end of the child ends: `MasterReader::end_of_output` gathered it until the
/// end of the output pipe, after the close of the pseudoconsole, so the session hands all of it over.
pub const LAST_OUTPUT_ENDS: bool = true;

/// Closes the master of a session on a thread of its own: the close of a pseudoconsole waits until its output is read,
/// which the reader thread does, and the caller holds no lock that the session task needs during that wait.
pub fn close_master(master: Option<Box<dyn MasterPty + Send>>) -> Result<(), String> {
    let Some(master) = master else {
        return Ok(());
    };
    std::thread::Builder::new()
        .name("pty-close".into())
        .spawn(move || drop(master))
        .map(|_| ())
        .map_err(|error| format!("start the thread that closes the PTY master: {error}"))
}

/// The processes of a session: a job object that holds the child and every process that it starts, which ends them all
/// when the job closes. The child starts before it joins the job, so a program that it starts before that is not in the
/// job.
pub struct Group {
    job: OwnedHandle,
    pid: i32,
}

impl std::fmt::Debug for Group {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Group")
            .field("pid", &self.pid)
            .finish()
    }
}

impl Group {
    /// Creates the job of the child that a session started, which ends its processes when it closes, and assigns the
    /// child to it.
    pub fn of_child(child: &dyn Child) -> Result<Option<Group>, String> {
        let pid = child
            .process_id()
            .ok_or("make the job of the session: the child has no process id")?;
        let process = child
            .as_raw_handle()
            .ok_or("make the job of the session: the child has no process handle")?;
        let failure = |error: windows::core::Error| format!("make the job of the session: {error}");
        // SAFETY: the call takes no pointer but the absent attributes and name.
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(failure)?;
        // SAFETY: the job was just created and nothing else owns it.
        let job = unsafe { OwnedHandle::from_raw_handle(job.0) };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: limits lives during the call and has the size that the call states.
        unsafe {
            SetInformationJobObject(
                HANDLE(job.as_raw_handle()),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(failure)?;
        // SAFETY: both handles are open.
        unsafe { AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(process)) }
            .map_err(failure)?;
        Ok(Some(Group {
            job,
            pid: pid as i32,
        }))
    }

    /// The identifier of the group in the event `sidecar.vt.kill`: the pid of the child whose job it is.
    pub fn id(&self) -> i32 {
        self.pid
    }

    /// The number of processes of the job that run.
    fn active_processes(&self) -> Result<u32, String> {
        let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: accounting lives during the call and has the size that the call states.
        unsafe {
            QueryInformationJobObject(
                Some(HANDLE(self.job.as_raw_handle())),
                JobObjectBasicAccountingInformation,
                (&raw mut accounting).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                None,
            )
        }
        .map_err(|error| format!("read the job of PTY child {}: {error}", self.pid))?;
        Ok(accounting.ActiveProcesses)
    }
}

/// How long the end of a child waits for a child whose end began, when TerminateProcess refused to end it.
const ENDING_WAIT_MS: u32 = 5000;

/// Ends every process of the job of a session (`TerminateJobObject`). A job without a running process answers
/// `NoSuchProcess`.
pub fn kill_group(group: Option<&Group>) -> Result<KillResult, String> {
    let group = group.ok_or("PTY process group is unavailable")?;
    if group.active_processes()? == 0 {
        return Ok(KillResult::NoSuchProcess);
    }
    // SAFETY: the job handle is open.
    unsafe { TerminateJobObject(HANDLE(group.job.as_raw_handle()), 1) }
        .map_err(|error| format!("end the job of PTY child {}: {error}", group.pid))?;
    Ok(KillResult::Sent)
}

/// Whether the close of a session hangs up its child first: Windows has no hangup, and the end of the job ends the
/// programs of the session.
pub const HANGS_UP: bool = false;

/// The name of the call that ends the processes of a session in the event `sidecar.vt.kill`.
pub const GROUP_KILL: &str = "TerminateJobObject";

/// The name of the call of `signal` in the event `sidecar.vt.kill`.
pub fn signal_name(signal: ChildSignal) -> &'static str {
    match signal {
        ChildSignal::Hangup => "hangup",
        ChildSignal::Kill => "TerminateProcess",
    }
}

/// Ends the child of a session (`TerminateProcess`). The caller holds the child lock and has confirmed that the reaper
/// thread has not reaped the child yet; a child that already ended answers `NoSuchProcess`, because Windows refuses the end
/// of a process that ended. A hangup is an error: `HANGS_UP` is false, so close does not ask for one.
pub fn signal_child(
    child: &(dyn Child + Send),
    signal: ChildSignal,
) -> Result<(i32, KillResult), String> {
    let pid = child
        .process_id()
        .ok_or_else(|| "PTY child has no process id".to_string())?;
    let pid = i32::try_from(pid).map_err(|_| format!("PTY child process id {pid} is invalid"))?;
    if signal == ChildSignal::Hangup {
        return Err(format!("hang up PTY child {pid}: Windows has no hangup"));
    }
    let process = HANDLE(
        child
            .as_raw_handle()
            .ok_or_else(|| format!("end PTY child {pid}: the child has no process handle"))?,
    );
    // SAFETY: the process handle of the child is open while the caller holds the child.
    let state = unsafe { WaitForSingleObject(process, 0) };
    if state == WAIT_OBJECT_0 {
        return Ok((pid, KillResult::NoSuchProcess));
    }
    if state != WAIT_TIMEOUT {
        return Err(format!(
            "end PTY child {pid}: read its state: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: the process handle of the child is open.
    match unsafe { TerminateProcess(process, 1) } {
        Ok(()) => Ok((pid, KillResult::Sent)),
        // The handle of the child has every right, so TerminateProcess refuses it only for a process whose end began, such
        // as by the close of its pseudoconsole or the end of its job. Windows sets the exit code of such a process when its
        // end begins and signals its handle only when its threads ended, so a child whose exit code was read, as by wait of
        // the PTY library, can still be unsignaled at the check above.
        Err(error) if error.code() == E_ACCESSDENIED => {
            // timer bound child end: a process that refuses the end without ending gives no event, so the wait for the end
            // that began lasts at most ENDING_WAIT_MS.
            // SAFETY: the process handle of the child is open.
            let state = unsafe { WaitForSingleObject(process, ENDING_WAIT_MS) };
            if state == WAIT_OBJECT_0 {
                return Ok((pid, KillResult::NoSuchProcess));
            }
            if state == WAIT_TIMEOUT {
                return Err(format!(
                    "end PTY child {pid}: TerminateProcess answered {error}, and the child did not end within {ENDING_WAIT_MS} ms"
                ));
            }
            Err(format!(
                "end PTY child {pid}: wait for its end after {error}: {}",
                std::io::Error::last_os_error()
            ))
        }
        Err(error) => Err(format!("end PTY child {pid}: {error}")),
    }
}

/// Waits until the child pid ends, without closing the handle of the child, which the PTY library holds, so the pid is
/// not reused by another process until the child is reaped.
pub fn wait_for_exit(pid: u32) -> Result<(), String> {
    // SAFETY: OpenProcess takes no pointer.
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
        .map_err(|error| format!("wait for PTY child {pid} to exit: {error}"))?;
    // SAFETY: the handle was just opened and nothing else owns it.
    let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    // SAFETY: the handle is open.
    let state = unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), INFINITE) };
    if state == WAIT_OBJECT_0 {
        Ok(())
    } else {
        Err(format!(
            "wait for PTY child {pid} to exit: {}",
            std::io::Error::last_os_error()
        ))
    }
}

/// Serializes the real PTY tests within the Rust test process and across processes.
#[cfg(test)]
pub(crate) fn native_pty_test_lock() -> NativePtyTestLock {
    use std::sync::{Mutex, OnceLock};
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
    std::fs::File::lock(&file).expect("PTY test lock must acquire");
    NativePtyTestLock {
        _local: local,
        _file: file,
    }
}

#[cfg(test)]
pub(crate) struct NativePtyTestLock {
    _local: std::sync::MutexGuard<'static, ()>,
    _file: std::fs::File,
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{PtySize, native_pty_system};

    fn command_interpreter() -> String {
        std::env::var("ComSpec").expect("ComSpec names the command interpreter")
    }

    #[test]
    fn the_command_interpreter_is_executable_and_a_text_file_is_not() {
        check_executable(std::path::Path::new(&command_interpreter()))
            .expect("the command interpreter runs");
        let folder = tempfile::tempdir().expect("a temporary folder");
        let text = folder.path().join("notes.txt");
        std::fs::write(&text, b"x").expect("the text file is written");
        let error = check_executable(&text).expect_err("a text file does not run");
        assert!(error.contains(".txt"), "{error}");
    }

    #[test]
    fn the_end_of_a_broken_pipe_is_the_end_of_the_terminal() {
        assert!(is_end_of_terminal(&std::io::Error::from_raw_os_error(
            ERROR_BROKEN_PIPE
        )));
        assert!(!is_end_of_terminal(&std::io::Error::from_raw_os_error(5)));
    }

    /// Opens a pseudoconsole that runs `command`, with its job, and the streams of its master.
    fn open(
        command: CommandBuilder,
    ) -> (
        Box<dyn MasterPty + Send>,
        Box<dyn Child + Send + Sync>,
        Group,
        MasterReader,
        MasterWriter,
    ) {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("the pseudoconsole opens");
        let child = pair.slave.spawn_command(command).expect("the child starts");
        let group = Group::of_child(child.as_ref())
            .expect("the job is made")
            .expect("Windows makes a job");
        let (reader, writer) = master_stream(pair.master.as_ref()).expect("the master streams");
        (pair.master, child, group, reader, writer)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_last_output_of_a_child_is_read_after_its_end() {
        let _lock = native_pty_test_lock();
        let mut command = CommandBuilder::new(command_interpreter());
        command.args(["/d", "/c", "echo last-output-marker"]);
        let (master, mut child, _group, mut reader, _writer) = open(command);
        let pid = child.process_id().expect("the child has a pid");
        tokio::task::spawn_blocking(move || wait_for_exit(pid))
            .await
            .expect("the wait runs")
            .expect("the child ends");
        child.wait().expect("the child is reaped");
        let mut master = Some(master);
        reader.end_of_output(|| master.take()).await;
        let mut output = Vec::new();
        let mut buffer = vec![0; 4096];
        loop {
            match reader.read_now(&mut buffer) {
                Ok(0) => break,
                Ok(size) => output.extend_from_slice(&buffer[..size]),
                Err(error) => panic!("the remaining output: {error}"),
            }
        }
        let text = String::from_utf8_lossy(&output);
        assert!(text.contains("last-output-marker"), "{text:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn written_input_reaches_the_child_and_its_echo_is_read() {
        let _lock = native_pty_test_lock();
        let (master, mut child, group, mut reader, mut writer) =
            open(CommandBuilder::new(command_interpreter()));
        let line = b"echo typed-input-marker\r\n";
        let written = writer.write(line).await.expect("the writer thread runs");
        assert_eq!(written.expect("one write").expect("the write"), line.len());
        let mut output = Vec::new();
        let mut buffer = vec![0; 4096];
        // The pseudoconsole draws its screen with control sequences, so the echo of the line and the output of the
        // command are two occurrences of the marker, with no fixed bytes between them.
        while String::from_utf8_lossy(&output)
            .matches("typed-input-marker")
            .count()
            < 2
        {
            let read =
                tokio::time::timeout(std::time::Duration::from_secs(20), reader.read(&mut buffer))
                    .await
                    .expect("output within 20 s")
                    .expect("the reader thread runs")
                    .expect("one read")
                    .expect("the read");
            assert_ne!(
                read,
                0,
                "the output ended: {:?}",
                String::from_utf8_lossy(&output)
            );
            output.extend_from_slice(&buffer[..read]);
        }
        assert_eq!(kill_group(Some(&group)), Ok(KillResult::Sent));
        child.wait().expect("the child is reaped");
        assert_eq!(kill_group(Some(&group)), Ok(KillResult::NoSuchProcess));
        let (pid, result) =
            signal_child(child.as_ref(), ChildSignal::Kill).expect("the end of an ended child");
        assert_eq!(pid, child.process_id().expect("the pid") as i32);
        assert_eq!(result, KillResult::NoSuchProcess);
        close_master(Some(master)).expect("the master closes");
        drop(reader);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_end_of_the_child_ends_the_programs_of_its_job() {
        let _lock = native_pty_test_lock();
        let mut command = CommandBuilder::new(command_interpreter());
        command.args(["/d", "/c", "ping -n 60 127.0.0.1 > nul"]);
        let (master, mut child, group, reader, _writer) = open(command);
        // The command interpreter starts ping after it joined the job, some time after its own start.
        let start = std::time::Instant::now();
        while group.active_processes().expect("the job") < 2 {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(10),
                "ping did not start in the job"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (_, result) =
            signal_child(child.as_ref(), ChildSignal::Kill).expect("the child is ended");
        assert_eq!(result, KillResult::Sent);
        child.wait().expect("the child is reaped");
        assert_eq!(kill_group(Some(&group)), Ok(KillResult::Sent));
        let start = std::time::Instant::now();
        while group.active_processes().expect("the job") > 0 {
            assert!(
                start.elapsed() < std::time::Duration::from_secs(10),
                "the programs of the job still run"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        drop(reader);
        close_master(Some(master)).expect("the master closes");
    }
}
