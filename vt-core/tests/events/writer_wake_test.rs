use super::test_support::TestEvents;
use super::*;

/// The batch interval of the writers of these tests.
const INTERVAL: Duration = Duration::from_millis(20);

/// A writer in a folder of its own with `policy` in force and a queue of `queue_bytes`.
fn writer(policy: Policy, queue_bytes: usize) -> (EventLog, tempfile::TempDir) {
    let directory = tempfile::tempdir().expect("create the folder of the events");
    let file = directory.path().join(POLICY_FILE);
    std::fs::write(
        &file,
        json!({"schema": 1, "classes": policy.classes()}).to_string(),
    )
    .expect("write the policy file");
    let mut options = Options::service(directory.path().join("logs"), "test".to_string());
    options.policy_file = Some(file);
    options.batch_interval = INTERVAL;
    options.queue_bytes = queue_bytes;
    (
        EventLog::start(options).expect("start the writer"),
        directory,
    )
}

/// The events of the file as the writer left them, without a flush.
fn written(log: &EventLog) -> Vec<serde_json::Value> {
    read_lines(log.path()).expect("read the file of the events")
}

/// Waits at most five seconds for an event named `event` whose fields hold `field` with `value` in the file, without a
/// flush: the writer has to write it by itself.
fn wait_for_event(log: &EventLog, event: &str, field: &str, value: &str) -> serde_json::Value {
    let limit = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(line) = written(log)
            .into_iter()
            .find(|line| line["event"] == event && line["fields"][field] == value)
        {
            return line;
        }
        assert!(
            Instant::now() < limit,
            "the writer did not write {event} within five seconds; the file holds {:?}",
            written(log)
                .iter()
                .map(|line| line["event"].clone())
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// After a flush the writer holds nothing; ten batch intervals later it has not woken once.
#[test]
fn an_idle_writer_does_not_wake() {
    let events = TestEvents::new();
    let log = events.handle();
    // The flush writes the events of the start, the policy and the start of its watch, so nothing is pending after it.
    log.flush(Duration::from_secs(10))
        .expect("flush the writer");
    let before = log.writer_wakes();
    std::thread::sleep(INTERVAL * 10);
    assert_eq!(
        log.writer_wakes() - before,
        0,
        "an idle writer woke during ten batch intervals"
    );
}

/// A count at the gate wakes a writer that sleeps, and its `log.gated` reaches the file without a flush.
#[test]
fn a_count_at_the_gate_wakes_a_sleeping_writer() {
    let (log, _directory) = writer(Policy::default(), 16 << 20);
    log.flush(Duration::from_secs(10))
        .expect("flush the writer");
    std::thread::sleep(INTERVAL * 5);
    assert!(
        !log.gate(Class::Io, Level::Debug),
        "the default policy refuses io debug"
    );
    let gated = wait_for_event(&log, "log.gated", "class", "io");
    assert_eq!(gated["fields"]["class"], "io");
    assert_eq!(gated["fields"]["level"], "debug");
    assert_eq!(gated["fields"]["count"], 1);
}

/// An event that the queue refuses wakes a writer that sleeps, and its `log.dropped` reaches the file without a flush.
#[test]
fn a_loss_wakes_a_sleeping_writer() {
    let every_level = Class::ALL
        .into_iter()
        .fold(Policy::default(), |policy, class| {
            policy.with(class, Some(Level::Trace))
        });
    let (log, _directory) = writer(every_level, 64);
    log.flush(Duration::from_secs(10))
        .expect("flush the writer");
    std::thread::sleep(INTERVAL * 5);
    assert!(
        !log.emit(
            Level::Info,
            "sidecar.vt.record.info",
            &json!({"text": "x".repeat(128)})
        ),
        "the queue of 64 bytes refuses fields of 128 bytes"
    );
    let dropped = wait_for_event(&log, "log.dropped", "reason", "the queue was full");
    assert_eq!(dropped["fields"]["reason"], "the queue was full");
    assert_eq!(dropped["fields"]["count"], 1);
}
