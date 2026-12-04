//! Reads the processes of a terminal and the controlling terminal of a process from the process table of Linux
//! (`/proc/<pid>/stat`, read through the crate procfs).

use procfs::ProcError;
use procfs::process::Process;

/// One process whose controlling terminal is the terminal of a session, with its group, its parent and its state (core
/// docs/spec/process-list.md#members).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalMember {
    pub member: crate::process_list::Member,
    pub parent: i32,
}

/// Reads the processes whose controlling terminal is the device `device` (`tty_nr` of `/proc/<pid>/stat`). A process
/// that ended during the read is not in the result; another failed read fails the list, because the group and the state
/// of that process cannot be stated (core docs/spec/process-list.md#failures).
pub fn terminal(device: u32) -> Result<Vec<TerminalMember>, String> {
    use crate::process_list::{Member, MemberState};
    let listing = format!("the processes of terminal {device}");
    let processes =
        procfs::process::all_processes().map_err(|error| format!("list {listing}: {error}"))?;
    let mut members = Vec::new();
    for process in processes {
        let process = match process {
            Ok(process) => process,
            // silent: a process that ended between the listing and its open is not a member.
            Err(ProcError::NotFound(_)) => continue,
            Err(error) => return Err(format!("list {listing}: {error}")),
        };
        let stat = match process.stat() {
            Ok(stat) => stat,
            // silent: a process that ended after the listing is not a member.
            Err(ProcError::NotFound(_)) => continue,
            Err(error) => {
                return Err(format!(
                    "read process {} of terminal {device}: {error}",
                    process.pid
                ));
            }
        };
        if stat.tty_nr as u32 != device {
            continue;
        }
        // Z is a zombie and X a process that is being removed; T is stopped by a signal and t stopped by a tracer.
        let state = match stat.state {
            'Z' | 'X' => MemberState::Ended,
            'T' | 't' => MemberState::Stopped,
            _ => MemberState::Running,
        };
        members.push(TerminalMember {
            member: Member {
                pid: stat.pid,
                group: stat.pgrp,
                state,
            },
            parent: stat.ppid,
        });
    }
    Ok(members)
}

/// The device of the controlling terminal of the process `pid`, `tty_nr` of `/proc/<pid>/stat` (core
/// docs/spec/process-list.md#members). A process without a controlling terminal, whose `tty_nr` is 0, is an error.
pub fn controlling_terminal(pid: i32) -> Result<u32, String> {
    let stat = Process::new(pid)
        .and_then(|process| process.stat())
        .map_err(|error| format!("process {pid}: {error}"))?;
    if stat.tty_nr == 0 {
        return Err(format!("process {pid} has no controlling terminal"));
    }
    Ok(stat.tty_nr as u32)
}
