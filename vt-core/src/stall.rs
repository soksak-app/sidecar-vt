//! The watch of the runtime of the service (core docs/spec/logging.md#stalls). A stall is the absence of events, which no
//! event of the stalled runtime can report, so a thread outside the runtime compares a heartbeat that a task of the
//! runtime writes with the clock: there is no event source for a runtime that does not run, which is why this watch uses
//! a timer while a worker of the runtime runs. A runtime whose workers all wait for an event cannot be stalled, and the
//! park hooks of the runtime tell when every worker waits and when one runs again, so through such a wait the watch blocks
//! without a timer and sends no heartbeat request; the start and the end of the wait count as heartbeats, so the time of
//! a wait is no lateness and a stall that ends in a wait ends at the start of that wait. A heartbeat later than STALL is
//! `sidecar.vt.runtime_stall`, the stacks of the threads of the process are written into a file of the logs folder and
//! recorded as `sidecar.vt.stall_dump`, and the next heartbeat is `sidecar.vt.runtime_resumed` with the length of the
//! stall.

use crate::events::{Events, Level};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The interval of the heartbeat and of the check.
const BEAT: Duration = Duration::from_millis(250);
/// A heartbeat this much later than the clock is a stall.
const STALL: Duration = Duration::from_secs(1);

/// The workers of a runtime that run, which the park hooks of the runtime count, the heartbeat of the runtime, and the
/// number of times the watch of the runtime woke.
#[derive(Clone)]
pub struct Activity(Arc<ActivityState>);

struct ActivityState {
    /// The workers that run: a worker starts running, and each park and unpark of it changes the count.
    running: AtomicUsize,
    /// Held to wait for a worker that runs, so an unpark that the watch did not see yet wakes it.
    idle: Mutex<()>,
    /// Notified when the first worker runs after every worker waited.
    woke: Condvar,
    /// The time from `start` of the last heartbeat, in milliseconds.
    beat: AtomicU64,
    start: Instant,
    /// The number of times the watch thread woke to read the heartbeat.
    wakes: AtomicU64,
}

impl ActivityState {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn heartbeat(&self) {
        self.beat.store(self.now(), Ordering::Release);
    }

    /// Returns once a worker runs, at once when one does, without a time limit.
    fn wait_running(&self) {
        // default: the lock guards no value, only the wait for a running worker, so a poisoned lock is taken as it is.
        let mut idle = self.idle.lock().unwrap_or_else(|error| error.into_inner());
        while self.running.load(Ordering::SeqCst) == 0 {
            idle = self
                .woke
                .wait(idle)
                // default: the lock guards no value, only the wait for a running worker, so a poisoned lock is taken as it is.
                .unwrap_or_else(|error| error.into_inner());
        }
    }
}

impl Activity {
    /// Installs the park hooks of a runtime of `workers` workers, which all start running, in `builder`.
    pub fn observe(builder: &mut tokio::runtime::Builder, workers: usize) -> Activity {
        let activity = Activity(Arc::new(ActivityState {
            running: AtomicUsize::new(workers),
            idle: Mutex::new(()),
            woke: Condvar::new(),
            beat: AtomicU64::new(0),
            start: Instant::now(),
            wakes: AtomicU64::new(0),
        }));
        let parked = activity.clone();
        builder.on_thread_park(move || {
            // The start of a wait of the last running worker is a heartbeat.
            if parked.0.running.fetch_sub(1, Ordering::SeqCst) == 1 {
                parked.0.heartbeat();
            }
        });
        let unparked = activity.clone();
        builder.on_thread_unpark(move || {
            if unparked.0.running.fetch_add(1, Ordering::SeqCst) == 0 {
                // The end of a wait of every worker is a heartbeat, and it wakes the watch.
                unparked.0.heartbeat();
                let _idle = unparked
                    .0
                    .idle
                    .lock()
                    // default: the lock guards no value, only the wait for a running worker, so a poisoned lock is taken as it is.
                    .unwrap_or_else(|error| error.into_inner());
                unparked.0.woke.notify_all();
            }
        });
        activity
    }

    /// The number of times the watch thread woke to read the heartbeat.
    pub fn watch_wakes(&self) -> u64 {
        self.0.wakes.load(Ordering::SeqCst)
    }
}

/// Watches `runtime`, whose park hooks `activity` installed: while a worker of the runtime runs, the watch asks a task of
/// the runtime for a heartbeat at each beat and records each stall, its dump and its end. `dump(path)` writes the stacks of
/// the threads of the process into `path`.
pub fn watch<D>(
    log: &Events,
    runtime: &tokio::runtime::Handle,
    activity: &Activity,
    dump: D,
) -> Result<(), String>
where
    D: Fn(&Path) -> Result<(), String> + Send + 'static,
{
    let activity = Arc::clone(&activity.0);
    let runtime = runtime.clone();
    let folder = log
        .path()
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("the event file {} has no folder", log.path().display()))?;
    let events = log.clone();
    crate::thread::start(log, "stall watch", move || {
        let mut stalled: Option<u64> = None;
        loop {
            // An open stall keeps the beat until a heartbeat states its end.
            if stalled.is_none() {
                activity.wait_running();
            }
            let written = Arc::clone(&activity);
            runtime.spawn(async move { written.heartbeat() });
            // timer clock runtime heartbeat: a runtime that does not run gives no event, so while a worker runs the watch
            // reads the heartbeat against the clock at each beat.
            std::thread::sleep(BEAT);
            activity.wakes.fetch_add(1, Ordering::SeqCst);
            let now = activity.now();
            let last = activity.beat.load(Ordering::Acquire);
            let late = now.saturating_sub(last);
            match stalled {
                None if late >= STALL.as_millis() as u64 => {
                    stalled = Some(last);
                    events.emit(
                        Level::Warn,
                        "sidecar.vt.runtime_stall",
                        &json!({ "late_ms": late }),
                    );
                    let path = dump_path(&folder);
                    match dump(&path) {
                        Ok(()) => events.emit(
                            Level::Warn,
                            "sidecar.vt.stall_dump",
                            &json!({ "path": path }),
                        ),
                        Err(error) => events.emit(
                            Level::Warn,
                            "sidecar.vt.stall_dump",
                            &json!({ "path": path, "error": error }),
                        ),
                    };
                }
                Some(from) if last > from => {
                    stalled = None;
                    events.emit(
                        Level::Info,
                        "sidecar.vt.runtime_resumed",
                        &json!({ "stalled_ms": last - from }),
                    );
                }
                _ => {}
            }
        }
    })?;
    Ok(())
}

/// The file of a dump: `stall-vt-<pid>-<ms>.txt` in the logs folder, the form of the dumps of the host.
fn dump_path(folder: &Path) -> PathBuf {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    folder.join(format!("stall-vt-{}-{ms}.txt", std::process::id()))
}

#[cfg(test)]
#[path = "../tests/support/stall_test.rs"]
mod tests;
