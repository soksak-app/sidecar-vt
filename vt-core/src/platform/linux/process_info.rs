//! Reads the executable path, the arguments, the working directory and the start time of a process from the process
//! table of Linux through the crate procfs (core docs/spec/process-list.md#process).

use crate::process_list::Process;

/// The process `pid` of the group `group` with its start time, the path of its executable, its arguments and its
/// working directory. A read that the system refuses, such as `/proc/<pid>/exe` of a process of another user, leaves
/// `command`, `arguments`, `cwd` and `started` empty and names the read and its reason in `error`.
pub fn process(group: i32, pid: i32) -> Process {
    let read = || -> Result<(u64, String, Vec<String>, String), String> {
        let process = procfs::process::Process::new(pid)
            .map_err(|error| format!("read process {pid}: {error}"))?;
        Ok((
            start(pid)?,
            text(
                process.exe(),
                &format!("read the executable of process {pid}"),
            )?,
            arguments(&process)?,
            text(
                process.cwd(),
                &format!("read the working directory of process {pid}"),
            )?,
        ))
    };
    match read() {
        Ok((started, command, arguments, cwd)) => Process {
            group,
            pid,
            command: Some(command),
            arguments: Some(arguments),
            cwd: Some(cwd),
            started: Some(started),
            error: None,
        },
        Err(error) => Process {
            group,
            pid,
            command: None,
            arguments: None,
            cwd: None,
            started: None,
            error: Some(error),
        },
    }
}

/// The start time in milliseconds since the Unix epoch: `btime` of `/proc/stat` times 1000 plus the start ticks of
/// `/proc/<pid>/stat` times 1000 divided by the clock ticks per second, the value that every reader of core computes (core
/// docs/spec/sidecars.md#process-identity).
pub fn start(pid: i32) -> Result<u64, String> {
    let failure = |error: procfs::ProcError| format!("read the start of process {pid}: {error}");
    let ticks = procfs::process::Process::new(pid)
        .and_then(|process| process.stat())
        .map_err(failure)?
        .starttime;
    let boot = procfs::boot_time_secs().map_err(failure)?;
    Ok(boot * 1000 + ticks * 1000 / procfs::ticks_per_second())
}

/// The arguments after the program name, from `/proc/<pid>/cmdline`.
fn arguments(process: &procfs::process::Process) -> Result<Vec<String>, String> {
    let mut arguments = process
        .cmdline()
        .map_err(|error| format!("read the arguments of process {}: {error}", process.pid))?;
    if !arguments.is_empty() {
        arguments.remove(0);
    }
    Ok(arguments)
}

/// The text of a path that the process table answers; a path that is not UTF-8 is an error.
fn text(path: procfs::ProcResult<std::path::PathBuf>, read: &str) -> Result<String, String> {
    path.map_err(|error| format!("{read}: {error}"))?
        .into_os_string()
        .into_string()
        .map_err(|path| format!("{read}: {path:?} is not UTF-8"))
}
