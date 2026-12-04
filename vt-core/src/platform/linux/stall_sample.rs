//! The dump of a stall of the service on Linux. A process reads the user stacks of its threads only through ptrace,
//! which no thread of the stalled process can run on the others, so the dump writes what the process table states of each
//! thread: its name, its state, the kernel function it waits in and the system call it is in.

use std::fmt::Write as _;
use std::path::Path;

/// Writes the name, the state, the wait channel and the system call of each thread of this process into `path`.
pub fn sample_threads(path: &Path) -> Result<(), String> {
    let tasks = std::fs::read_dir("/proc/self/task")
        .map_err(|error| format!("read /proc/self/task: {error}"))?;
    let mut text = String::new();
    for task in tasks {
        let task = task.map_err(|error| format!("read /proc/self/task: {error}"))?;
        let folder = task.path();
        let read = |name: &str| -> Result<String, String> {
            std::fs::read_to_string(folder.join(name))
                .map(|value| value.trim().to_string())
                .map_err(|error| format!("read {}: {error}", folder.join(name).display()))
        };
        // silent: a thread that ended after the listing has no files left, and the dump lists the threads that exist.
        let stat = match read("stat") {
            Ok(stat) => stat,
            Err(_) if !folder.exists() => continue,
            Err(error) => return Err(error),
        };
        // The second field of stat is the name in parentheses and the third is the state.
        let state = stat
            .rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .ok_or_else(|| format!("{}: stat has no state: {stat}", folder.display()))?;
        writeln!(
            text,
            "thread {} name={} state={state} wchan={} syscall={}",
            task.file_name().to_string_lossy(),
            read("comm")?,
            read("wchan")?,
            read("syscall")?,
        )
        .map_err(|error| format!("format the dump: {error}"))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}
