//! The event writer of the service (core docs/spec/logging.md#writers).
//!
//! A producer pushes an event to a queue bounded by count and by bytes without waiting. One writer thread assigns `seq`,
//! serializes the JSON line, writes batches, rotates the file and records the events that the queue refused as
//! `log.dropped`. The file is `<log-dir>/vt-<boot>.jsonl`; every event has the layer `sidecar` and a name that starts
//! with `sidecar.vt.`.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::json;
use serde_json::value::{RawValue, to_raw_value};

use crate::platform::file_watch::{Change, watch_file};
use crate::policy::{Class, Gate, Policy, is_being_written, parse_policy};

/// The schema number of the lines that this writer writes, which is the number of the core event contract: a reader
/// refuses a file of another number.
pub const SCHEMA: u64 = 3;

/// The role of this process in the name of its file and in `log.open`.
pub const ROLE: &str = "vt";

/// The layer of every event of this process.
const LAYER: &str = "sidecar";

/// The prefix of every event name of this process, except the events of the writer (`log.*`).
const PREFIX: &str = "sidecar.vt.";

/// The catalog of the events of this service, which names the class of each event
/// (core docs/spec/logging.md#classes-and-policy).
const CATALOG: &str = include_str!("../../vt-alacritty/events.json");

/// The name of the policy file in the parent folder of the log folder (core docs/spec/logging.md#policy-file).
pub const POLICY_FILE: &str = "log-policy.json";

/// The class that the catalog declares for the event `event`; none for an event that it does not declare.
fn class_of(event: &str) -> Option<Class> {
    static CLASSES: std::sync::OnceLock<std::collections::HashMap<String, Class>> =
        std::sync::OnceLock::new();
    CLASSES
        .get_or_init(|| {
            let catalog: serde_json::Value =
                serde_json::from_str(CATALOG).expect("the catalog of the service is JSON");
            catalog["events"]
                .as_object()
                .expect("the catalog declares events")
                .iter()
                .map(|(name, declaration)| {
                    let class = declaration["class"].as_str().and_then(Class::from_name);
                    let Some(class) = class else {
                        panic!("the catalog declares no class for {name}");
                    };
                    (name.clone(), class)
                })
                .collect()
        })
        .get(event)
        .copied()
}

/// The size in bytes of the JSON text of the fields of an event above which the writer stores only their head.
pub const FIELDS_BOUND: usize = 1_048_576;

/// The bytes of the head that an event over the bound keeps.
pub const HEAD_BYTES: usize = 4096;

/// The first `bound` bytes of `text`, cut on a character boundary.
pub fn head(text: &str, bound: usize) -> &str {
    let mut end = bound.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The level of an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl Level {
    /// The levels from the most severe to the most verbose.
    pub const ALL: [Level; 5] = [
        Level::Error,
        Level::Warn,
        Level::Info,
        Level::Debug,
        Level::Trace,
    ];

    /// 1 for `error` to 5 for `trace`; the policy file's `off` is 0.
    pub fn rank(self) -> u8 {
        self as u8 + 1
    }

    pub fn from_name(name: &str) -> Option<Level> {
        Level::ALL.into_iter().find(|level| level.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warn => "warn",
            Level::Info => "info",
            Level::Debug => "debug",
            Level::Trace => "trace",
        }
    }
}

/// The objects an event concerns, written at the top level of the line. A request that continued inputs carries their
/// correlation identifiers in `cids`.
#[derive(Clone, Copy, Default)]
pub struct Subject<'a> {
    pub surface: Option<&'a str>,
    pub session: Option<&'a str>,
    pub cids: &'a [String],
}

impl<'a> Subject<'a> {
    /// An event that concerns no object.
    pub const NONE: Subject<'static> = Subject {
        surface: None,
        session: None,
        cids: &[],
    };

    /// The subject of a session and the inputs that caused the event.
    pub fn session(session: &'a str, cids: &'a [String]) -> Self {
        Self {
            surface: None,
            session: Some(session),
            cids,
        }
    }

    /// The subject of a surface.
    pub fn surface(surface: &'a str) -> Self {
        Self {
            surface: Some(surface),
            session: None,
            cids: &[],
        }
    }
}

/// How a writer is started.
pub struct Options {
    /// The log folder.
    pub directory: PathBuf,
    /// The identifier of this run.
    pub boot: String,
    /// The bound of the queue in events.
    pub queue_events: usize,
    /// The bound of the queue in bytes of serialized fields.
    pub queue_bytes: usize,
    /// The maximum interval between batch flushes while events continue arriving.
    pub batch_interval: Duration,
    /// The size at which the writer starts a new file; the file that was full becomes generation 1.
    pub rotate_bytes: u64,
    /// The number of earlier files that are kept (`.1` is the newest); the oldest one is removed.
    pub generations: usize,
    /// The policy file that the writer reads when it starts and watches (core docs/spec/logging.md#policy-file); none
    /// leaves the default policy in force.
    pub policy_file: Option<PathBuf>,
    /// The folder that receives the engine input trace of a diagnostic build (`engine_trace`); none records no trace.
    pub trace_dir: Option<PathBuf>,
}

impl Options {
    /// The bounds of the service: events and bytes of serialized fields waiting for the batch interval, rotation at
    /// 100 MB with 5 earlier files.
    pub fn service(directory: PathBuf, boot: String) -> Self {
        Self {
            directory,
            boot,
            queue_events: 8192,
            queue_bytes: 16 << 20,
            batch_interval: Duration::from_millis(100),
            rotate_bytes: 100 << 20,
            generations: 5,
            policy_file: None,
            trace_dir: None,
        }
    }
}

/// The identifier of this run, shared by the files of the run: the start time in seconds and the process identifier.
pub fn process_boot() -> &'static str {
    static BOOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    BOOT.get_or_init(|| {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock is before the Unix epoch")
            .as_secs();
        format!("{seconds}-{}", std::process::id())
    })
}

fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock is before the Unix epoch")
        .as_micros() as u64
}

/// The system-wide monotonic clock in nanoseconds, comparable across the processes of one boot (core
/// docs/spec/logging.md): `CLOCK_UPTIME_RAW` on macOS, which `mach_absolute_time` also reads, and `CLOCK_MONOTONIC` on
/// Linux.
fn mono_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid timespec that lives through the call.
    #[cfg(target_os = "macos")]
    let clock = libc::CLOCK_UPTIME_RAW;
    #[cfg(target_os = "linux")]
    let clock = libc::CLOCK_MONOTONIC;
    let status = unsafe { libc::clock_gettime(clock, &mut time) };
    assert_eq!(status, 0, "the monotonic clock cannot be read");
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

/// One event waiting for the writer. `seq` is assigned when the writer serializes it.
struct Pending {
    ts_us: u64,
    mono_ns: u64,
    level: Level,
    event: String,
    /// The class of the catalog; none for an event that the catalog does not declare.
    class: Option<Class>,
    surface: Option<String>,
    session: Option<String>,
    cids: Vec<String>,
    /// The fields as JSON text, serialized once by the producer.
    fields: Box<RawValue>,
    /// The size of the text of the fields before the cut, for an event over `FIELDS_BOUND`.
    truncated: Option<u64>,
    bytes: usize,
}

impl Pending {
    /// An event of the writer itself, which concerns no object. The events `log.*` are of the class `lifecycle`.
    fn of_writer(level: Level, event: &str, fields: Box<RawValue>) -> Self {
        Self {
            ts_us: now_us(),
            mono_ns: mono_ns(),
            level,
            event: event.to_string(),
            class: class_of(event).or(Some(Class::Lifecycle)),
            surface: None,
            session: None,
            cids: Vec::new(),
            fields,
            truncated: None,
            bytes: 0,
        }
    }
}

/// What the queue carries: an event, or a request of the owner. Three slots of the queue are reserved for requests, so a
/// flush, a stop or a wake is never refused because events filled the queue.
enum Message {
    Event(Pending),
    /// Write everything that is queued, then answer.
    Flush(SyncSender<()>),
    /// Write everything that is queued, then end.
    Stop,
    /// A producer counted a refused event while the writer slept: start a batch interval, at whose end the counts are
    /// written.
    Wake,
    /// The file system reported a change of the policy file: read it and put the policy in force.
    PolicyChanged,
    /// The file system events of the policy file failed with this error.
    PolicyWatchFailed(String),
    /// The watch of the policy file is armed on this folder.
    PolicyWatchStarted(String),
    /// The kernel reported a change of the folder or the file of the policy: the vnode and the names of its flags.
    PolicyWatchEvent {
        vnode: String,
        flags: Vec<String>,
    },
}

/// The slots of the queue that only requests use: a flush, a stop and a wake.
const RESERVED_FOR_REQUESTS: usize = 3;

/// How a producer wakes a writer that sleeps. The writer sleeps when it holds nothing to write, and an event or a request
/// wakes it through the queue; a refused event is only a count, so the producer that counts it sends `Message::Wake`.
struct WriterWake {
    sender: SyncSender<Message>,
    /// Whether the writer sleeps without a batch interval.
    asleep: AtomicBool,
    /// Whether a `Message::Wake` waits in the queue, which holds at most one in its reserved slot.
    queued: AtomicBool,
    /// The number of times the writer returned from a wait for its queue.
    wakes: AtomicU64,
}

impl WriterWake {
    fn new(sender: SyncSender<Message>) -> Self {
        Self {
            sender,
            asleep: AtomicBool::new(false),
            queued: AtomicBool::new(false),
            wakes: AtomicU64::new(0),
        }
    }

    /// Wakes the writer if it sleeps; a producer calls it after it counted. A writer that runs writes the count at the
    /// end of its interval, so it costs that writer no wakeup.
    fn counted(&self) {
        // The producer counts and then reads `asleep`; the writer stores `asleep` and then reads the counts. The fences
        // order both, so either the writer sees the count or the producer sees the writer asleep.
        fence(Ordering::SeqCst);
        if !self.asleep.load(Ordering::SeqCst) || !self.asleep.swap(false, Ordering::SeqCst) {
            return;
        }
        if !self.queued.swap(true, Ordering::SeqCst) && self.sender.try_send(Message::Wake).is_err()
        {
            // silent: a full queue holds messages, which wake the writer, and a closed queue has no writer to wake.
            self.queued.store(false, Ordering::SeqCst);
        }
    }
}

/// Why an event never reached the file. The writer records each reason as its own `log.dropped`.
#[derive(Clone, Copy)]
enum Reason {
    QueueFull,
    OutsideNamespace,
    Unserializable,
}

impl Reason {
    const ALL: [Reason; 3] = [
        Reason::QueueFull,
        Reason::OutsideNamespace,
        Reason::Unserializable,
    ];

    fn text(self) -> &'static str {
        match self {
            Reason::QueueFull => "the queue was full",
            Reason::OutsideNamespace => "an event name outside the namespace of the service",
            Reason::Unserializable => "fields that cannot be serialized",
        }
    }
}

/// The events and bytes that producers refused since the writer last recorded them, for each reason.
struct Loss {
    counts: [(AtomicU64, AtomicU64); 3],
}

impl Loss {
    fn new() -> Self {
        Self {
            counts: std::array::from_fn(|_| (AtomicU64::new(0), AtomicU64::new(0))),
        }
    }

    fn add(&self, reason: Reason, events: u64, bytes: u64) {
        let (event_count, byte_count) = &self.counts[reason as usize];
        event_count.fetch_add(events, Ordering::Relaxed);
        byte_count.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Whether a producer counted a loss that the writer has not taken.
    fn any(&self) -> bool {
        self.counts
            .iter()
            .any(|(events, _)| events.load(Ordering::Relaxed) > 0)
    }

    /// Takes the counts of one reason.
    fn take(&self, reason: Reason) -> (u64, u64) {
        let (event_count, byte_count) = &self.counts[reason as usize];
        (
            event_count.swap(0, Ordering::Relaxed),
            byte_count.swap(0, Ordering::Relaxed),
        )
    }
}

pub struct EventLog {
    sender: SyncSender<Message>,
    queued_events: Arc<AtomicUsize>,
    queue_events: usize,
    queued_bytes: Arc<AtomicUsize>,
    queue_bytes: usize,
    loss: Arc<Loss>,
    gate: Arc<Gate>,
    path: PathBuf,
    boot: String,
    trace_dir: Option<PathBuf>,
    /// The stop of the watch of the policy file; it runs before the writer ends.
    policy_watch: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    wake: Arc<WriterWake>,
    /// Test-only: the number of times drop joined the writer thread.
    #[cfg(feature = "fault-injection")]
    joins: Arc<AtomicUsize>,
}

/// The writer that the connections, the surfaces and the sessions of the service share.
pub type Events = Arc<EventLog>;

impl EventLog {
    /// Starts the writer of the service in `directory` with the bounds of the service and the boot of this process. The
    /// policy file is `log-policy.json` in the parent folder of `directory`. `trace_dir` is the engine trace folder of a
    /// diagnostic build; the entry point of the process reads it once.
    pub fn start_service(directory: &Path, trace_dir: Option<PathBuf>) -> Result<Events, String> {
        if !directory.is_absolute() {
            return Err(format!(
                "{}: the log directory must be an absolute path",
                directory.display()
            ));
        }
        let parent = directory.parent().ok_or_else(|| {
            format!(
                "{}: the log directory has no parent folder for {POLICY_FILE}",
                directory.display()
            )
        })?;
        let mut options = Options::service(directory.to_path_buf(), process_boot().to_string());
        options.policy_file = Some(parent.join(POLICY_FILE));
        options.trace_dir = trace_dir;
        EventLog::start(options).map(Arc::new)
    }

    /// Creates the folder (mode 0700) and the file (mode 0600) with its `log.open` line, and starts the writer thread.
    pub fn start(options: Options) -> Result<EventLog, String> {
        if options.rotate_bytes == 0 {
            return Err("event writer: rotate_bytes must be positive".into());
        }
        if options.generations == 0 {
            return Err("event writer: generations must be positive".into());
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&options.directory)
            .map_err(|e| format!("{}: {e}", options.directory.display()))?;
        // A folder that existed before keeps its mode; the log folder of the contract is private.
        std::fs::set_permissions(&options.directory, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("{}: {e}", options.directory.display()))?;
        let path = options
            .directory
            .join(format!("{ROLE}-{}.jsonl", options.boot));
        let debug_path = options
            .directory
            .join(format!("{ROLE}-{}.debug.jsonl", options.boot));
        let (sender, receiver) = sync_channel(options.queue_events + RESERVED_FOR_REQUESTS);
        let queued_events = Arc::new(AtomicUsize::new(0));
        let queued_bytes = Arc::new(AtomicUsize::new(0));
        let loss = Arc::new(Loss::new());
        // The watch starts before the first read, so a change between the two reaches the writer as a notification.
        let policy_watch = match &options.policy_file {
            Some(file) => Some(watch_policy_file(file, &sender)?),
            None => None,
        };
        let policy = PolicyState::start(options.policy_file.clone());
        let gate = Arc::clone(&policy.gate);
        let open = Pending::of_writer(
            Level::Info,
            "log.open",
            to_raw_value(&json!({
                "schema": SCHEMA,
                "pid": std::process::id(),
                "role": ROLE,
                "boot": options.boot,
                "version": env!("CARGO_PKG_VERSION"),
            }))
            .map_err(|e| format!("log.open: {e}"))?,
        );
        let mut output = Output::new(
            path.clone(),
            debug_path.clone(),
            options.rotate_bytes,
            options.generations,
            &open,
            policy,
        );
        output
            .start()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let wake = Arc::new(WriterWake::new(sender.clone()));
        let writer = {
            let wake = Arc::clone(&wake);
            let queued_bytes = Arc::clone(&queued_bytes);
            let queued_events = Arc::clone(&queued_events);
            let loss = Arc::clone(&loss);
            let interval = options.batch_interval;
            std::thread::Builder::new()
                .name("event-log-writer".into())
                .spawn(move || {
                    write_loop(
                        output,
                        receiver,
                        queued_bytes,
                        queued_events,
                        loss,
                        interval,
                        wake,
                    )
                })
                .map_err(|e| format!("event writer thread: {e}"))?
        };
        Ok(EventLog {
            sender,
            queued_events,
            queue_events: options.queue_events,
            queued_bytes,
            queue_bytes: options.queue_bytes,
            loss,
            gate,
            path,
            boot: options.boot.clone(),
            trace_dir: options.trace_dir.clone(),
            policy_watch: Mutex::new(policy_watch),
            writer: Mutex::new(Some(writer)),
            wake,
            #[cfg(feature = "fault-injection")]
            joins: Arc::new(AtomicUsize::new(0)),
        })
    }

    /// Whether the policy stores the events of `class` at `level`: one atomic read, so a producer checks it before it
    /// builds fields. A refusal is counted, and the writer states the count as `log.gated`.
    pub fn gate(&self, class: Class, level: Level) -> bool {
        let allowed = self.gate.allows(class, level);
        if !allowed {
            self.wake.counted();
        }
        allowed
    }

    /// Whether the policy stores the events of `class` at `level`, without counting a refusal.
    pub fn enabled(&self, class: Class, level: Level) -> bool {
        self.gate.enabled(class, level)
    }

    /// The number of times the writer thread returned from a wait for its queue: a message, the end of a batch interval
    /// or the close of the queue.
    pub fn writer_wakes(&self) -> u64 {
        self.wake.wakes.load(Ordering::Relaxed)
    }

    /// The file this writer writes.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The identifier of the run in the name of the file, which is the replay segment of its frame records (core
    /// docs/spec/replay.md#segments).
    pub fn boot(&self) -> &str {
        &self.boot
    }

    /// The engine trace folder that the writer was started with; none records no trace.
    pub fn trace_dir(&self) -> Option<&Path> {
        self.trace_dir.as_deref()
    }

    /// Queues an event that concerns no object. See [`EventLog::emit_for`].
    pub fn emit<T: Serialize>(&self, level: Level, event: &str, fields: &T) -> bool {
        // events: forwarded
        self.emit_for(level, event, Subject::NONE, fields)
    }

    /// Queues an event. Returns false when the policy does not store the class of the event at its level (the refusal is
    /// counted as a gated event), and false, with the loss counted, when the queue has no room or the name does not start
    /// with `sidecar.vt.`. It never waits. The fields are serialized once, and only after the queue is known to have room
    /// for another event.
    pub fn emit_for<T: Serialize>(
        &self,
        level: Level,
        event: &str,
        subject: Subject<'_>,
        fields: &T,
    ) -> bool {
        if !event.starts_with(PREFIX) {
            self.count_loss(Reason::OutsideNamespace, event.len());
            self.record_error(
                "event writer",
                format!("the event {event:?} does not start with {PREFIX:?}"),
            );
            return false;
        }
        let class = class_of(event);
        if let Some(class) = class
            && !self.gate(class, level)
        {
            return false;
        }
        if self.queued_events.load(Ordering::Relaxed) >= self.queue_events {
            self.count_loss(Reason::QueueFull, event.len());
            return false;
        }
        let fields = match to_raw_value(fields) {
            Ok(fields) => fields,
            Err(error) => {
                // A value that cannot be serialized is a defect of the caller: it is counted in place of the event.
                self.count_loss(Reason::Unserializable, event.len());
                self.record_error(
                    "event writer",
                    format!("the fields of {event} cannot be serialized: {error}"),
                );
                return false;
            }
        };
        // Fields over the bound are stored by their head, and the event states the size they had.
        let size = fields.get().len();
        let (fields, truncated) = if size > FIELDS_BOUND {
            let cut = to_raw_value(&json!({"head": head(fields.get(), HEAD_BYTES)}))
                .expect("a json value serializes");
            (cut, Some(size as u64))
        } else {
            (fields, None)
        };
        self.enqueue(Pending {
            ts_us: now_us(),
            mono_ns: mono_ns(),
            level,
            event: event.to_string(),
            class,
            surface: subject.surface.map(str::to_string),
            session: subject.session.map(str::to_string),
            cids: subject.cids.to_vec(),
            fields,
            truncated,
            bytes: 0,
        })
    }

    /// Counts one refused event of `bytes` for `reason`, which the writer records as `log.dropped`.
    fn count_loss(&self, reason: Reason, bytes: usize) {
        self.loss.add(reason, 1, bytes as u64);
        self.wake.counted();
    }

    fn enqueue(&self, mut pending: Pending) -> bool {
        let bytes = pending.fields.get().len()
            + pending.event.len()
            + pending.cids.iter().map(String::len).sum::<usize>();
        if self.queued_bytes.load(Ordering::Relaxed) + bytes > self.queue_bytes {
            self.count_loss(Reason::QueueFull, bytes);
            return false;
        }
        pending.bytes = bytes;
        self.queued_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.queued_events.fetch_add(1, Ordering::Relaxed);
        match self.sender.try_send(Message::Event(pending)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.queued_bytes.fetch_sub(bytes, Ordering::Relaxed);
                self.queued_events.fetch_sub(1, Ordering::Relaxed);
                self.count_loss(Reason::QueueFull, bytes);
                false
            }
        }
    }

    /// Records what the service reports to its operator as an error: the event `sidecar.vt.record.error` with the
    /// place (`where`) and the text.
    pub fn record_error(&self, place: &str, text: impl std::fmt::Display) {
        self.emit(
            Level::Error,
            "sidecar.vt.record.error",
            &json!({"where": place, "text": text.to_string()}),
        );
    }

    /// Records what the service reports to its operator as information: the event `sidecar.vt.record.info`.
    pub fn record_info(&self, place: &str, text: impl std::fmt::Display) {
        self.emit(
            Level::Info,
            "sidecar.vt.record.info",
            &json!({"where": place, "text": text.to_string()}),
        );
    }

    /// Writes everything that is queued and waits until it is on disk.
    pub fn flush(&self) -> Result<(), String> {
        request_flush(&self.sender)
    }
}

/// Asks the writer behind `sender` to write everything that is queued and waits for its answer. The writer answers after
/// its write, and a writer that ends drops the request unanswered, so the wait ends by one of these two events and has no
/// time limit.
fn request_flush(sender: &SyncSender<Message>) -> Result<(), String> {
    let (done, wait) = sync_channel(1);
    // A request has a reserved slot, so this send is not refused by a full queue of events.
    sender
        .try_send(Message::Flush(done))
        .map_err(|e| format!("the event writer did not take the flush request: {e}"))?;
    wait.recv()
        .map_err(|_| "the event writer ended before it answered the flush".to_string())
}

#[cfg(feature = "fault-injection")]
#[path = "../tests/support/event_fault_test.rs"]
mod fault_test;

impl Drop for EventLog {
    fn drop(&mut self) {
        // The watch ends first, so no notification is sent to a queue that is being closed.
        // default: a poisoned lock still holds the stop of the watch, so the stop runs; the poisoning is reported on the standard error.
        let mut policy_watch = self.policy_watch.lock().unwrap_or_else(|poisoned| {
            eprintln!("event writer: the policy watch lock was poisoned; its stop runs");
            poisoned.into_inner()
        });
        if let Some(stop) = policy_watch.take() {
            stop();
        }
        // The stop waits for room in the queue: the writer takes events while it runs. A writer that ended can no longer
        // record its own end, so the standard error of the process is the only place left for these two reports.
        if let Err(error) = self.sender.send(Message::Stop) {
            eprintln!("event writer: the stop request was not taken: {error}");
        }
        // default: a poisoned lock still holds the handle of the writer, so the writer is joined; the poisoning is reported on the standard error.
        let mut writer = self.writer.lock().unwrap_or_else(|poisoned| {
            eprintln!("event writer: the writer lock was poisoned; the writer is joined");
            poisoned.into_inner()
        });
        if let Some(handle) = writer.take() {
            #[cfg(feature = "fault-injection")]
            self.joins.fetch_add(1, Ordering::SeqCst);
            if handle.join().is_err() {
                eprintln!("event writer: the writer thread panicked");
            }
        }
    }
}

/// The line of one event, with the `seq` that the writer gives it.
fn line(seq: u64, pending: &Pending) -> String {
    let text = |value: &str| serde_json::to_string(value).expect("a string serializes");
    // The fields are already JSON text, so the line is assembled without parsing them again.
    let mut line = format!(
        "{{\"ts_us\":{},\"mono_ns\":{},\"seq\":{},\"level\":\"{}\"",
        pending.ts_us,
        pending.mono_ns,
        seq,
        pending.level.name(),
    );
    if let Some(class) = pending.class {
        line.push_str(&format!(",\"class\":\"{}\"", class.name()));
    }
    line.push_str(&format!(
        ",\"layer\":\"{LAYER}\",\"event\":{}",
        text(&pending.event)
    ));
    if let Some(surface) = &pending.surface {
        line.push_str(&format!(",\"surface\":{}", text(surface)));
    }
    if let Some(session) = &pending.session {
        line.push_str(&format!(",\"session\":{}", text(session)));
    }
    if !pending.cids.is_empty() {
        line.push_str(&format!(
            ",\"cids\":{}",
            serde_json::to_string(&pending.cids).expect("strings serialize")
        ));
    }
    if pending.class.is_none() {
        line.push_str(",\"undeclared\":true");
    }
    line.push_str(&format!(",\"fields\":{}", pending.fields.get()));
    if let Some(size) = pending.truncated {
        line.push_str(&format!(",\"truncated\":{size}"));
    }
    line.push('}');
    line
}

/// A range of `seq` whose lines a failed write lost.
struct Lost {
    from_seq: u64,
    to_seq: u64,
    bytes: u64,
    reason: String,
}

/// What the policy file holds now.
enum PolicyFile {
    /// There is no file: the default policy is in force.
    Absent,
    /// The file is empty or holds white space: its writer is still writing it.
    Waiting,
    Policy(Policy),
}

/// Reads the policy file. A refusal is the error text of the contract, which names the file and what was found.
fn read_policy_file(file: &Path) -> Result<PolicyFile, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PolicyFile::Absent);
        }
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    if is_being_written(&text) {
        return Ok(PolicyFile::Waiting);
    }
    parse_policy(&file.display().to_string(), &text).map(PolicyFile::Policy)
}

/// Starts the watch of the policy file: the folder and the file are watched through the kqueue of the kernel, so the
/// creation, the rename onto and the removal of the file change the folder, and a write in place changes the file. Each
/// notification of the watch puts a request to read the file in the queue of the writer, and a failure of the watch is
/// sent to the writer as a record. No timer reads the file. The returned function ends the watch.
fn watch_policy_file(
    file: &Path,
    sender: &SyncSender<Message>,
) -> Result<Box<dyn FnOnce() + Send>, String> {
    let folder = file
        .parent()
        .ok_or_else(|| format!("{}: the policy file has no folder", file.display()))?;
    let changed_sender = sender.clone();
    let failed_sender = sender.clone();
    let stop = watch_file(
        file,
        Arc::new(move |changes: &[Change]| {
            for change in changes {
                // silent: the send fails only after the writer ended, when there is no file to record the notification in.
                let _ = changed_sender.send(Message::PolicyWatchEvent {
                    vnode: change.vnode.to_string(),
                    flags: change.flags.iter().map(|flag| flag.to_string()).collect(),
                });
            }
            // silent: the send fails only after the writer ended, when there is no file to record the notification in.
            let _ = changed_sender.send(Message::PolicyChanged);
        }),
        Arc::new(move |text: String| {
            // silent: the send fails only after the writer ended, when there is no file to record the failure in.
            let _ = failed_sender.send(Message::PolicyWatchFailed(text));
        }),
    )
    .map_err(|error| format!("{}: watch the policy file: {error}", file.display()))?;
    sender
        .send(Message::PolicyWatchStarted(folder.display().to_string()))
        .map_err(|_| {
            format!(
                "{}: watch the policy file: the event writer ended",
                file.display()
            )
        })?;
    Ok(stop)
}

/// The policy of the writer: the file it reads, the policy in force and the gate that the producers ask.
struct PolicyState {
    file: Option<PathBuf>,
    gate: Arc<Gate>,
    current: Policy,
    /// How the first policy was found, which `log.policy` states when the writer starts.
    start: Applied,
}

/// The policy that the writer applied when it started, and the refusal of a file that could not be applied.
struct Applied {
    source: &'static str,
    refused: Option<String>,
}

impl PolicyState {
    /// Puts the policy of the file in force, or the default policy when there is no file or it cannot be applied.
    fn start(file: Option<PathBuf>) -> PolicyState {
        let (current, source, refused) = match file.as_deref().map(read_policy_file) {
            Some(Ok(PolicyFile::Policy(policy))) => (policy, "file", None),
            Some(Err(error)) => (Policy::default(), "default", Some(error)),
            _ => (Policy::default(), "default", None),
        };
        PolicyState {
            file,
            gate: Arc::new(Gate::new(&current)),
            current,
            start: Applied { source, refused },
        }
    }
}

/// The file of the writer with its batch, its size and the sequence number of the last line.
/// One file of the writer: the main file of the levels error, warn and info, or the debug file of the levels debug and
/// trace. The debug file is `None` until the first line of its channel is written, so a run that stores no such level
/// leaves no empty file.
struct LogFile {
    path: PathBuf,
    file: Option<File>,
    /// The bytes of the file, written or waiting in the batch.
    size: u64,
    /// The bytes of the file that reached it as whole lines.
    file_len: u64,
    /// The size at which a rotation that failed is tried again.
    retry_rotation_at: u64,
    /// The lines that wait for the next write, with the `seq` of the first and their number.
    batch: String,
    batch_first_seq: u64,
    batch_lines: u64,
    /// The lines that failed writes lost; `log.dropped` states them when writing works again.
    lost: Option<Lost>,
}

impl LogFile {
    fn new(path: PathBuf, file: Option<File>) -> LogFile {
        LogFile {
            path,
            file,
            size: 0,
            file_len: 0,
            retry_rotation_at: 0,
            batch: String::new(),
            batch_first_seq: 0,
            batch_lines: 0,
            lost: None,
        }
    }
}

/// The channel of a level: 0 holds error, warn and info in the main file, 1 holds debug and trace in the debug file.
fn channel_of(level: Level) -> usize {
    match level {
        Level::Debug | Level::Trace => 1,
        Level::Error | Level::Warn | Level::Info => 0,
    }
}

/// The two files of the writer with the sequence number of the last line, which runs across both.
struct Output {
    policy: PolicyState,
    files: [LogFile; 2],
    rotate_bytes: u64,
    generations: usize,
    /// The fields of `log.open`, written again at the start of every file.
    open_fields: String,
    seq: u64,
}

impl Output {
    #[allow(clippy::too_many_arguments)]
    fn new(
        path: PathBuf,
        debug_path: PathBuf,
        rotate_bytes: u64,
        generations: usize,
        open: &Pending,
        policy: PolicyState,
    ) -> Output {
        Output {
            policy,
            files: [LogFile::new(path, None), LogFile::new(debug_path, None)],
            rotate_bytes,
            generations,
            open_fields: open.fields.get().to_string(),
            seq: 0,
        }
    }

    /// Creates the main file with its `log.open` line.
    fn start(&mut self) -> std::io::Result<()> {
        self.open_file(0)
    }

    /// Creates the file of a channel with the `log.open` line of the next `seq` on disk, so a reader that finds the file
    /// finds its first line (read_run_lines reads the debug file as soon as it exists).
    fn open_file(&mut self, channel: usize) -> std::io::Result<()> {
        let text = format!("{}\n", line(self.seq + 1, &self.open_event()));
        let file = create_log_file(&self.files[channel].path, &text)?;
        self.seq += 1;
        let entry = &mut self.files[channel];
        entry.file = Some(file);
        entry.size = text.len() as u64;
        entry.file_len = entry.size;
        Ok(())
    }

    /// Adds the line of an event with the next `seq` to the batch of a file.
    fn append(&mut self, channel: usize, pending: &Pending) {
        self.seq += 1;
        let text = format!("{}\n", line(self.seq, pending));
        let file = &mut self.files[channel];
        if file.batch_lines == 0 {
            file.batch_first_seq = self.seq;
        }
        file.batch_lines += 1;
        file.size += text.len() as u64;
        file.batch.push_str(&text);
    }

    /// Records a failure of the writer itself as an error record of the file.
    fn record_failure(&mut self, text: String) {
        self.record_error("event writer", text);
    }

    fn record_error(&mut self, place: &str, text: String) {
        let record = Pending::of_writer(
            Level::Error,
            "sidecar.vt.record.error",
            to_raw_value(&json!({"where": place, "text": text})).expect("a json value serializes"),
        );
        self.push(&record);
    }

    /// States the policy that the writer found when it started, and the refusal of its file.
    fn start_policy(&mut self) {
        if let Some(error) = self.policy.start.refused.take() {
            self.record_error("log policy", error);
        }
        self.state_policy(self.policy.start.source);
    }

    /// Stores the event `log.policy` for the policy in force.
    fn state_policy(&mut self, source: &str) {
        let event = Pending::of_writer(
            Level::Info,
            "log.policy",
            to_raw_value(&json!({"source": source, "classes": self.policy.current.classes()}))
                .expect("a json value serializes"),
        );
        self.push(&event);
    }

    /// The file system reported a change of the policy file: the file is read and its policy put in force. A refused file
    /// is an error record and the policy in force stays, an empty file is waited on, a removed file puts the default in
    /// force, and the same policy again stores nothing.
    fn policy_changed(&mut self) {
        let Some(file) = self.policy.file.clone() else {
            return;
        };
        let (policy, source) = match read_policy_file(&file) {
            Ok(PolicyFile::Waiting) => return,
            Ok(PolicyFile::Absent) => (Policy::default(), "default"),
            Ok(PolicyFile::Policy(policy)) => (policy, "file"),
            Err(error) => {
                self.record_error("log policy", error);
                return;
            }
        };
        if policy == self.policy.current {
            return;
        }
        self.policy.current = policy;
        self.policy.gate.set(&policy);
        self.state_policy(source);
    }

    /// Stores the event `sidecar.vt.policy.watch_started` when the watch of the policy file is armed on `folder`.
    fn policy_watch_started(&mut self, folder: &str) {
        if !self.policy.gate.allows(Class::Lifecycle, Level::Info) {
            return;
        }
        let event = Pending::of_writer(
            Level::Info,
            "sidecar.vt.policy.watch_started",
            to_raw_value(&json!({"folder": folder})).expect("a json value serializes"),
        );
        self.push(&event);
    }

    /// Stores the event `sidecar.vt.policy.watch_event` for one change that the kernel reported for the policy watch.
    fn policy_watch_event(&mut self, vnode: &str, flags: &[String]) {
        if !self.policy.gate.allows(Class::Lifecycle, Level::Info) {
            return;
        }
        let event = Pending::of_writer(
            Level::Info,
            "sidecar.vt.policy.watch_event",
            to_raw_value(&json!({"vnode": vnode, "flags": flags}))
                .expect("a json value serializes"),
        );
        self.push(&event);
    }

    /// Stores one `log.gated` for each class and level whose events the policy refused since the last report.
    fn gated(&mut self) {
        for (class, level, count) in self.policy.gate.take_refused() {
            let event = Pending::of_writer(
                Level::Info,
                "log.gated",
                to_raw_value(
                    &json!({"class": class.name(), "level": level.name(), "count": count}),
                )
                .expect("a json value serializes"),
            );
            self.push(&event);
        }
    }

    /// The `log.open` that starts every file, with the fields of the run.
    fn open_event(&self) -> Pending {
        Pending::of_writer(
            Level::Info,
            "log.open",
            RawValue::from_string(self.open_fields.clone())
                .expect("the fields of log.open are JSON"),
        )
    }

    /// Adds an event to the file of its channel. A file that the line would take past the bound is closed first; the new
    /// file opens with `log.open` and the record of the rotation, so every file of the contract starts with `log.open` and
    /// `seq` continues. A rotation that fails is tried again after another `rotate_bytes` of lines.
    fn push(&mut self, pending: &Pending) {
        let channel = channel_of(pending.level);
        if self.files[channel].file.is_none() {
            match self.open_file(channel) {
                Ok(()) => {}
                Err(error) => {
                    // The event is not written; its seq stays taken, so the audit shows the gap next to this report.
                    self.seq += 1;
                    eprintln!(
                        "event writer: {} cannot be written: {}: {error}",
                        pending.event,
                        self.files[channel].path.display()
                    );
                    return;
                }
            }
        }
        let next = line(self.seq + 1, pending).len() as u64 + 1;
        if self.files[channel].size > 0
            && self.files[channel].size + next > self.rotate_bytes
            && self.files[channel].size >= self.files[channel].retry_rotation_at
        {
            self.write_batch(channel);
            let full = self.files[channel].size;
            match self.rotate(channel) {
                Ok(removed) => {
                    self.files[channel].retry_rotation_at = 0;
                    let rotated = Pending::of_writer(
                        Level::Info,
                        "log.rotated",
                        to_raw_value(&json!({
                            "bytes": full,
                            "kept": self.generations,
                            "removed": removed,
                        }))
                        .expect("a json value serializes"),
                    );
                    self.append(channel, &rotated);
                }
                Err(error) => {
                    self.files[channel].retry_rotation_at =
                        self.files[channel].size + self.rotate_bytes;
                    self.record_failure(error);
                }
            }
        }
        self.append(channel, pending);
    }

    /// Stores one `log.dropped` after the range of `seq` that the refused events would have had. The refused events had no
    /// `seq`; their numbers are skipped (core docs/spec/logging.md#event).
    fn dropped(&mut self, events: u64, bytes: u64, reason: &str) {
        if events == 0 {
            return;
        }
        let from = self.seq + 1;
        self.seq += events;
        let pending = Pending::of_writer(
            Level::Warn,
            "log.dropped",
            to_raw_value(&json!({
                "from_seq": from,
                "to_seq": self.seq,
                "count": events,
                "bytes": bytes,
                "reason": reason,
                // The queue holds the events of both channels, so its loss names the channel other.
                "channel": "other",
            }))
            .expect("a json value serializes"),
        );
        self.push(&pending);
    }

    /// Writes the batch. A write that fails loses the lines of the batch: the file returns to its last whole line, and the
    /// range of `seq` is stated by `log.dropped` after the next write that succeeds.
    fn flush(&mut self) {
        for channel in 0..2 {
            if !self.write_batch(channel) {
                continue;
            }
            let Some(lost) = self.files[channel].lost.take() else {
                continue;
            };
            let pending = Pending::of_writer(
                Level::Warn,
                "log.dropped",
                to_raw_value(&json!({
                    "from_seq": lost.from_seq,
                    "to_seq": lost.to_seq,
                    "count": lost.to_seq - lost.from_seq + 1,
                    "bytes": lost.bytes,
                    "reason": lost.reason,
                    // The batch held the lines of one file, so its loss names that file.
                    "channel": if channel == 0 { "other" } else { "debug" },
                }))
                .expect("a json value serializes"),
            );
            self.append(0, &pending);
            self.write_batch(0);
        }
    }

    /// Writes the batch of one file; false when the write failed and the batch was counted as lost.
    fn write_batch(&mut self, channel: usize) -> bool {
        if self.files[channel].batch.is_empty() {
            return true;
        }
        let Some(file) = self.files[channel].file.as_mut() else {
            return true;
        };
        match file.write_all(self.files[channel].batch.as_bytes()) {
            Ok(()) => {
                let file = &mut self.files[channel];
                file.file_len += file.batch.len() as u64;
                file.batch.clear();
                file.batch_lines = 0;
                true
            }
            Err(error) => {
                let mut reason = format!("the write failed: {error}");
                // A partial write leaves a torn line; the file goes back to its last whole line.
                if let Err(truncate) = file.set_len(self.files[channel].file_len) {
                    reason.push_str(&format!("; the partial line stays in the file: {truncate}"));
                }
                let file = &mut self.files[channel];
                let lost = Lost {
                    from_seq: file
                        .lost
                        .as_ref()
                        .map_or(file.batch_first_seq, |lost| lost.from_seq),
                    to_seq: self.seq,
                    bytes: file.lost.as_ref().map_or(0, |lost| lost.bytes)
                        + file.batch.len() as u64,
                    reason,
                };
                file.lost = Some(lost);
                file.size = file.file_len;
                file.batch.clear();
                file.batch_lines = 0;
                false
            }
        }
    }

    /// Moves the full file of a channel to generation 1 and the older generations one step up, removes the generation
    /// beyond the kept ones, and opens a new file. Returns the name of the removed generation, if there was one, or the
    /// step that failed; a failed step leaves the writer with the file it has.
    fn rotate(&mut self, channel: usize) -> Result<Option<String>, String> {
        let path = self.files[channel].path.clone();
        let generation = |n: usize| {
            let mut name = path.clone().into_os_string();
            name.push(format!(".{n}"));
            PathBuf::from(name)
        };
        let oldest = generation(self.generations);
        let removed = match std::fs::remove_file(&oldest) {
            Ok(()) => oldest
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!(
                    "rotation could not remove {}: {error}",
                    oldest.display()
                ));
            }
        };
        for n in (1..self.generations).rev() {
            match std::fs::rename(generation(n), generation(n + 1)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "rotation could not move {}: {error}",
                        generation(n).display()
                    ));
                }
            }
        }
        std::fs::rename(&path, generation(1))
            .map_err(|error| format!("rotation could not move {}: {error}", path.display()))?;
        // The new file is opened before the old one is released, so a failure leaves the writer with a file to write.
        let full = self.files[channel].file.take();
        if let Err(error) = self.open_file(channel) {
            self.files[channel].file = full;
            return Err(format!(
                "rotation could not open {}: {error}",
                path.display()
            ));
        }
        if let Some(file) = full
            && let Err(error) = file.sync_all()
        {
            self.record_failure(format!("rotation could not sync the full file: {error}"));
        }
        Ok(removed)
    }
}

/// Creates the file of `path` with its first line `first` on disk and opens it to append. The line is written to a new
/// file of the same folder, which is then linked to `path` without replacing a file there, so no reader finds the file
/// without its first line. A file that is already at `path` gets the line appended, as a writer that opens an existing
/// file to append writes it.
fn create_log_file(path: &Path, first: &str) -> std::io::Result<File> {
    let folder = path
        .parent()
        .ok_or_else(|| std::io::Error::other(format!("{} has no folder", path.display())))?;
    let mut staged = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o600))
        .tempfile_in(folder)?;
    staged.write_all(first.as_bytes())?;
    match staged.persist_noclobber(path) {
        Ok(_) => open_log_file(path),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let mut file = open_log_file(path)?;
            file.write_all(first.as_bytes())?;
            Ok(file)
        }
        Err(error) => Err(error.error),
    }
}

/// Opens a file of the writer close-on-exec.
fn open_log_file(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC)
        .open(path)
}

/// Takes the messages of the queue and writes them in batches. A batch interval starts when the writer wakes for a message
/// and ends with the write of everything it holds; after the write the writer sleeps until the next message, because a
/// wakeup of each interval would be the cost of an idle service. A producer that counts a refused event while the writer
/// sleeps wakes it with `Message::Wake`.
fn write_loop(
    mut out: Output,
    receiver: Receiver<Message>,
    queued_bytes: Arc<AtomicUsize>,
    queued_events: Arc<AtomicUsize>,
    loss: Arc<Loss>,
    interval: Duration,
    wake: Arc<WriterWake>,
) {
    out.start_policy();
    let record_loss = |out: &mut Output| {
        for reason in Reason::ALL {
            let (events, bytes) = loss.take(reason);
            out.dropped(events, bytes, reason.text());
        }
        out.gated();
    };
    let take = |out: &mut Output, pending: &Pending| {
        queued_bytes.fetch_sub(pending.bytes, Ordering::Relaxed);
        queued_events.fetch_sub(1, Ordering::Relaxed);
        out.push(pending);
    };
    // Called after a write, which left nothing pending: the end of the next interval, or none while the writer sleeps.
    let sleep = |out: &Output| -> Option<Instant> {
        wake.asleep.store(true, Ordering::SeqCst);
        // The writer stores `asleep` and then reads the counts; a producer counts and then reads `asleep`.
        fence(Ordering::SeqCst);
        if loss.any() || out.policy.gate.counted() {
            wake.asleep.store(false, Ordering::SeqCst);
            return Some(Instant::now() + interval);
        }
        None
    };
    // The events of the start are written at the end of the first interval.
    let mut due = Some(Instant::now() + interval);
    loop {
        // A busy receiver may never time out, so the deadline is checked before each wait.
        if due.is_some_and(|at| Instant::now() >= at) {
            record_loss(&mut out);
            out.flush();
            due = sleep(&out);
        }
        let received = match due {
            // timer after first message: the batch interval gathers the events that follow the first one into one write and bounds the age of a pending batch.
            Some(at) => receiver.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        wake.wakes.fetch_add(1, Ordering::Relaxed);
        let message = match received {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                record_loss(&mut out);
                out.flush();
                return;
            }
        };
        if due.is_none() {
            // A message woke the writer: the interval of the batch starts now.
            wake.asleep.store(false, Ordering::SeqCst);
            due = Some(Instant::now() + interval);
        }
        match message {
            Message::Event(pending) => {
                let urgent = pending.level == Level::Error;
                take(&mut out, &pending);
                if urgent {
                    record_loss(&mut out);
                    out.flush();
                    due = sleep(&out);
                }
            }
            Message::Wake => wake.queued.store(false, Ordering::SeqCst),
            Message::Flush(done) => {
                // FIFO reception has already consumed every event preceding this marker.
                record_loss(&mut out);
                out.flush();
                if done.send(()).is_err() {
                    out.record_failure("the flush was answered after its waiter ended".into());
                    out.flush();
                }
                due = sleep(&out);
            }
            Message::Stop => {
                record_loss(&mut out);
                out.flush();
                return;
            }
            Message::PolicyChanged => out.policy_changed(),
            Message::PolicyWatchFailed(text) => out.record_error("log policy", text),
            Message::PolicyWatchStarted(folder) => out.policy_watch_started(&folder),
            Message::PolicyWatchEvent { vnode, flags } => out.policy_watch_event(&vnode, &flags),
        }
    }
}

/// Reads the lines of an event file. A file whose first line is not `log.open` of the schema of this writer is rejected with
/// an error that names the file and what it found; no earlier schema is read.
/// Reads the lines of both files of a writer of one run in the order of their `seq`: the main file and the debug file,
/// which exists once the first line of its channel was written.
pub fn read_run_lines(main: &Path) -> Result<Vec<serde_json::Value>, String> {
    let mut lines = read_run_file(main)?;
    let debug = main.with_extension("debug.jsonl");
    if debug.exists() {
        lines.extend(read_run_file(&debug)?);
        lines.sort_by_key(|(seq, _)| *seq);
    }
    Ok(lines.into_iter().map(|(_, line)| line).collect())
}

/// Reads a file of a run with the seq of each line. A line without a seq is refused with its file and line, because the
/// order of the run is the order of seq.
fn read_run_file(path: &Path) -> Result<Vec<(u64, serde_json::Value)>, String> {
    read_lines(path)?
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let seq = line["seq"]
                .as_u64()
                .ok_or_else(|| format!("{}:{}: the line has no seq", path.display(), index + 1))?;
            Ok((seq, line))
        })
        .collect()
}

pub fn read_lines(path: &Path) -> Result<Vec<serde_json::Value>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let value: serde_json::Value = serde_json::from_str(line).map_err(|error| {
            format!(
                "{}:{}: not a JSON object: {error}",
                path.display(),
                index + 1
            )
        })?;
        lines.push(value);
    }
    let first = lines
        .first()
        .ok_or_else(|| format!("{}: the file is empty", path.display()))?;
    if first["event"] != "log.open" {
        return Err(format!(
            "{}: the first line is {}, not log.open",
            path.display(),
            first["event"]
        ));
    }
    if first["fields"]["schema"] != SCHEMA {
        return Err(format!(
            "{}: schema {} is not {SCHEMA}",
            path.display(),
            first["fields"]["schema"]
        ));
    }
    Ok(lines)
}

/// The bytes in lowercase hexadecimal, built in one allocation with a table of the sixteen digits.
pub fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = Vec::with_capacity(data.len() * 2);
    for byte in data {
        text.push(DIGITS[usize::from(byte >> 4)]);
        text.push(DIGITS[usize::from(byte & 0x0f)]);
    }
    String::from_utf8(text).expect("hexadecimal digits are ASCII")
}

/// A writer in a folder of its own for the tests of this crate; the folder is removed when the value is dropped.
#[cfg(test)]
pub mod test_support {
    use super::*;

    pub struct TestEvents {
        handle: Events,
        _directory: tempfile::TempDir,
    }

    impl Default for TestEvents {
        fn default() -> Self {
            Self::new()
        }
    }

    impl TestEvents {
        /// A writer that stores every level of every class, so each event that a test emits is stored. The default policy
        /// stores only errors (docs/spec/logging.md#policy), which the tests of the writer's own events do not use.
        pub fn new() -> Self {
            let every_level = Class::ALL
                .into_iter()
                .fold(Policy::default(), |policy, class| {
                    policy.with(class, Some(Level::Trace))
                });
            Self::with_policy(every_level)
        }

        /// A writer that reads `policy` from the policy file in the parent of its log folder.
        pub fn with_policy(policy: Policy) -> Self {
            let directory = tempfile::tempdir().expect("create the folder of the events");
            let file = directory.path().join(POLICY_FILE);
            std::fs::write(
                &file,
                json!({"schema": 1, "classes": policy.classes()}).to_string(),
            )
            .expect("write the policy file");
            let mut options = Options::service(directory.path().join("logs"), "test".to_string());
            options.policy_file = Some(file);
            options.batch_interval = Duration::from_millis(20);
            let handle = Arc::new(EventLog::start(options).expect("start the writer"));
            Self {
                handle,
                _directory: directory,
            }
        }

        pub fn handle(&self) -> Events {
            self.handle.clone()
        }

        /// The events written so far, after the writer put everything it holds on disk.
        pub fn lines(&self) -> Vec<serde_json::Value> {
            self.handle.flush().expect("flush the writer");
            read_lines(self.handle.path()).expect("read the file of the events")
        }
    }
}

#[cfg(test)]
#[path = "../tests/events/flush_boundary_test.rs"]
mod flush_boundary_test;

#[cfg(test)]
#[path = "../tests/events/file_start_test.rs"]
mod file_start_test;

#[cfg(test)]
#[path = "../tests/events/writer_wake_test.rs"]
mod writer_wake_test;
