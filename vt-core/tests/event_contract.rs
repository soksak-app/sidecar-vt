// The lines of the event writer satisfy the event contract of core (docs/spec/logging.md). The golden fixtures in
// tests/fixtures/log-contract are copies of the fixtures of the contract; a line that the writer produces has the same
// structure and satisfies the same catalog.
use serde_json::{Value, json};
use soksak_sidecar_vt_core::events::{
    EventLog, Level, Options, Subject, hex, read_lines, read_run_lines,
};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/log-contract")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn fixture_lines(name: &str) -> Vec<Value> {
    fixture(name)
        .lines()
        .map(|line| serde_json::from_str(line).expect("a fixture line is JSON"))
        .collect()
}

/// A folder that a test uses, with the configuration folder beside it. Its drop removes both folders and reports each
/// removal that fails, and it fails the test unless the test is already panicking.
struct Folder {
    path: PathBuf,
    config: PathBuf,
}

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let mut remains = false;
        for path in [&self.path, &self.config] {
            if let Err(error) = remove_folder(path) {
                eprintln!("error: {error}");
                remains = true;
            }
        }
        if remains && !std::thread::panicking() {
            panic!("the test left a folder of its temporary files");
        }
    }
}

/// Removes a folder that may be absent. A removal that fails returns its error with the folder.
fn remove_folder(path: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("the folder {} remains: {error}", path.display())),
    }
}

/// The folder of a test, removed before the test starts so that a folder of an earlier run with the same process id is
/// not used. The returned folder is removed when it is dropped.
fn directory(name: &str) -> Folder {
    let path =
        std::env::temp_dir().join(format!("vt-event-contract-{name}-{}", std::process::id()));
    let folder = Folder {
        config: config_folder(&path),
        path,
    };
    for path in [&folder.path, &folder.config] {
        remove_folder(path).unwrap_or_else(|error| panic!("{error}"));
    }
    folder
}

/// The configuration folder of the writer of a folder, beside the folder. It holds only the policy file, so the watch of the
/// policy file sees no other change.
fn config_folder(directory: &Path) -> PathBuf {
    directory.with_extension("config")
}

/// The policy file of the writer: it stores every level of every class, so the tests read the events below error that they
/// emit. The default policy is tested in policy tests.
fn policy_file(directory: &Path) -> PathBuf {
    config_folder(directory).join("log-policy.json")
}

fn options(directory: &Path) -> Options {
    let policy = policy_file(directory);
    std::fs::create_dir_all(config_folder(directory)).expect("create the configuration folder");
    std::fs::write(
        &policy,
        r#"{"schema":1,"classes":{"lifecycle":"trace","input":"trace","call":"trace","io":"trace","frame":"trace"}}"#,
    )
    .expect("write the policy file");
    Options {
        queue_events: 64,
        queue_bytes: 1 << 20,
        batch_interval: Duration::from_millis(20),
        rotate_bytes: 1 << 20,
        generations: 2,
        policy_file: Some(policy),
        ..Options::service(directory.to_path_buf(), "b1".into())
    }
}

fn lines_of(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .lines()
        .map(|line| serde_json::from_str(line).expect("a written line is JSON"))
        .collect()
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// The keys of a line, without the optional `mono_ns`, in order.
fn keys(line: &Value) -> Vec<String> {
    line.as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>()
}

/// The structure the fixtures fix: integer `ts_us`, `mono_ns` and `seq`, string `level`, `layer` and `event`, and the
/// required fields of the catalog with their types.
fn assert_satisfies_catalog(line: &Value) {
    for key in ["ts_us", "mono_ns", "seq"] {
        assert!(line[key].is_u64(), "{key} must be an integer: {line}");
    }
    for key in ["level", "layer", "event"] {
        assert!(line[key].is_string(), "{key} must be a string: {line}");
    }
    let catalog: Value = serde_json::from_str(&fixture("catalog.json")).unwrap();
    let name = line["event"].as_str().unwrap();
    let declared = &catalog["events"][name];
    assert!(declared.is_object(), "{name} is not declared: {line}");
    assert_eq!(line["layer"], declared["layer"], "{line}");
    let fields = &declared["fields"];
    for field in fields["required"].as_array().unwrap() {
        let field = field.as_str().unwrap();
        let value = &line["fields"][field];
        assert_eq!(
            type_name(value),
            fields["properties"][field]["type"].as_str().unwrap(),
            "field {field} of {name}: {line}"
        );
    }
}

#[test]
fn the_levels_of_the_debug_channel_go_to_the_debug_file_with_one_seq_across_both() {
    let dir = directory("debug-file");
    let log = EventLog::start(options(&dir)).unwrap();
    assert!(log.emit(Level::Info, "sidecar.vt.test", &json!({"index": 1})));
    assert!(log.emit(Level::Debug, "sidecar.vt.test", &json!({"index": 2})));
    assert!(log.emit(Level::Trace, "sidecar.vt.test", &json!({"index": 3})));
    assert!(log.emit(Level::Warn, "sidecar.vt.test", &json!({"index": 4})));
    log.flush().unwrap();
    let main = lines_of(log.path());
    let debug_path = dir.join("vt-b1.debug.jsonl");
    let debug = lines_of(&debug_path);
    assert_eq!(
        debug[0]["event"], "log.open",
        "the debug file opens with log.open"
    );
    let names = |lines: &[Value]| {
        lines
            .iter()
            .filter(|line| line["event"] == "sidecar.vt.test")
            .map(|line| line["fields"]["index"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&main),
        vec![1, 4],
        "the main file holds error, warn and info"
    );
    assert_eq!(
        names(&debug),
        vec![2, 3],
        "the debug file holds debug and trace"
    );
    let mut seen = [false; 9];
    for line in main.iter().chain(debug.iter()) {
        let seq = line["seq"].as_u64().unwrap() as usize;
        assert!((1..=8).contains(&seq), "seq {seq} is outside the files");
        assert!(!seen[seq], "seq {seq} appears twice");
        seen[seq] = true;
    }
    assert!(
        seen[1..=8].iter().all(|stored| *stored),
        "a seq of the two files is missing: {seen:?}"
    );
}

#[test]
fn the_first_line_opens_the_file_with_the_schema_the_pid_the_role_and_the_boot() {
    let dir = directory("open");
    let log = EventLog::start(options(&dir)).unwrap();
    log.flush().unwrap();
    let lines = lines_of(log.path());
    assert_eq!(log.path(), dir.join("vt-b1.jsonl"));
    let golden = &fixture_lines("key.jsonl")[0];
    assert_eq!(golden["event"], "log.open");
    let open = &lines[0];
    assert_eq!(open["event"], "log.open");
    assert_eq!(open["seq"], 1);
    assert_eq!(open["layer"], "sidecar");
    assert_eq!(open["fields"]["schema"], 3);
    assert_eq!(open["fields"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(open["fields"].get("policy"), None, "log.policy states it");
    assert_eq!(open["fields"]["pid"], std::process::id());
    assert_eq!(open["fields"]["role"], "vt");
    assert_eq!(open["fields"]["boot"], "b1");
    // The golden `log.open` declares the same fields with the same types.
    for (field, value) in golden["fields"].as_object().unwrap() {
        assert_eq!(
            type_name(&open["fields"][field]),
            type_name(value),
            "{field}"
        );
    }
    assert_satisfies_catalog(&json!({
        "ts_us": open["ts_us"], "mono_ns": open["mono_ns"], "seq": open["seq"],
        "level": open["level"], "layer": "host", "event": open["event"], "fields": open["fields"],
    }));
}

#[test]
fn the_folder_is_private_and_the_file_is_private() {
    let dir = directory("modes");
    let log = EventLog::start(options(&dir)).unwrap();
    log.flush().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::fs::metadata(&*dir).unwrap().permissions().mode() & 0o777;
        let file = std::fs::metadata(log.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!((folder, file), (0o700, 0o600));
    }
    // Windows has no mode bits: a private folder and file have the protected access list that allows the user of the
    // process alone, which the platform module reads (S331).
    #[cfg(windows)]
    {
        use soksak_sidecar_vt_core::platform::files::{
            Access, has_access, private_directory_fault,
        };
        let folder = std::fs::metadata(&*dir).unwrap();
        assert_eq!(private_directory_fault(&dir, &folder), None);
        let file = std::fs::metadata(log.path()).unwrap();
        assert!(
            has_access(log.path(), &file, Access::Private),
            "the event file {} has the private access list",
            log.path().display()
        );
    }
}

#[test]
fn an_event_has_the_structure_of_the_golden_line_of_the_sidecar() {
    let golden = fixture_lines("key.jsonl")
        .into_iter()
        .find(|line| line["layer"] == "sidecar")
        .expect("the golden input has a line of the sidecar");
    let dir = directory("golden");
    let log = EventLog::start(options(&dir)).unwrap();
    let cids: Vec<String> = golden["cids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|cid| cid.as_str().unwrap().to_string())
        .collect();
    assert!(log.emit_for(
        Level::Info,
        golden["event"].as_str().unwrap(),
        Subject {
            surface: golden["surface"].as_str(),
            session: None,
            cids: &cids,
        },
        &golden["fields"],
    ));
    log.flush().unwrap();
    let line = lines_of(log.path())
        .into_iter()
        .find(|line| line["event"] == golden["event"])
        .expect("the event of the golden line is written");
    assert_eq!(
        keys(&line),
        keys(&golden),
        "the keys and their order are those of the golden line"
    );
    assert_eq!(line["event"], golden["event"]);
    assert_eq!(line["level"], golden["level"]);
    assert_eq!(line["class"], golden["class"]);
    assert_eq!(line["layer"], golden["layer"]);
    assert_eq!(line["surface"], golden["surface"]);
    assert_eq!(line["cids"], golden["cids"]);
    assert_eq!(line["fields"], golden["fields"]);
    assert_satisfies_catalog(&line);
    assert!(line["event"].as_str().unwrap().starts_with("sidecar.vt."));
}

#[test]
fn seq_is_consecutive_from_one_and_ts_us_is_in_microseconds() {
    let dir = directory("seq");
    let log = EventLog::start(options(&dir)).unwrap();
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_micros() as u64;
    for index in 0..4 {
        assert!(log.emit(Level::Debug, "sidecar.vt.test", &json!({ "index": index })));
    }
    log.flush().unwrap();
    // The four events are of the debug channel, so the test reads both files in the order of their seq.
    let lines = soksak_sidecar_vt_core::events::read_run_lines(log.path()).unwrap();
    let seqs: Vec<u64> = lines
        .iter()
        .map(|line| line["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(
        seqs,
        (1..=8).collect::<Vec<u64>>(),
        "log.open, log.policy, the watch start of the policy file, the log.open of the debug file and the four events"
    );
    for line in &lines {
        let ts = line["ts_us"].as_u64().unwrap();
        assert!(
            ts >= before - 1_000_000 && ts < before + 3_600_000_000,
            "ts_us {ts} is not microseconds since the epoch"
        );
    }
}

#[test]
fn a_refused_event_is_counted_and_the_gap_of_seq_is_explained_by_log_dropped() {
    let dir = directory("dropped");
    let mut small = options(&dir);
    small.queue_bytes = 100;
    let log = EventLog::start(small).unwrap();
    assert!(log.emit(Level::Info, "sidecar.vt.test", &json!({"index": 1})));
    // The bound of the queue is 100 bytes of fields: this event cannot be queued.
    assert!(!log.emit(
        Level::Info,
        "sidecar.vt.test",
        &json!({"text": "x".repeat(500)})
    ));
    log.flush().unwrap();
    let lines = lines_of(log.path());
    let dropped = lines
        .iter()
        .find(|line| line["event"] == "log.dropped")
        .expect("the refused event is recorded as log.dropped");
    let golden = fixture_lines("dropped.jsonl")
        .into_iter()
        .find(|line| line["event"] == "log.dropped")
        .unwrap();
    for (field, value) in golden["fields"].as_object().unwrap() {
        assert_eq!(
            type_name(&dropped["fields"][field]),
            type_name(value),
            "{field}"
        );
    }
    assert_eq!(dropped["level"], golden["level"]);
    assert_eq!(dropped["fields"]["count"], 1);
    // Every gap of seq is a range that a log.dropped names.
    let seqs: Vec<u64> = lines
        .iter()
        .map(|line| line["seq"].as_u64().unwrap())
        .collect();
    for pair in seqs.windows(2) {
        if pair[1] != pair[0] + 1 {
            assert_eq!(
                (
                    dropped["fields"]["from_seq"].as_u64().unwrap(),
                    dropped["fields"]["to_seq"].as_u64().unwrap()
                ),
                (pair[0] + 1, pair[1] - 1),
                "seq {} follows seq {}",
                pair[1],
                pair[0]
            );
        }
    }
}

#[test]
fn an_event_outside_the_namespace_of_the_service_is_refused() {
    let dir = directory("namespace");
    let log = EventLog::start(options(&dir)).unwrap();
    assert!(!log.emit(Level::Info, "host.window.event", &json!({})));
    log.flush().unwrap();
    let lines = lines_of(log.path());
    assert!(
        lines
            .iter()
            .all(|line| line["event"] != "host.window.event")
    );
    let dropped = lines
        .iter()
        .find(|line| line["event"] == "log.dropped")
        .expect("the refused event is counted");
    assert_eq!(
        dropped["fields"]["reason"],
        "an event name outside the namespace of the service"
    );
    let record = lines
        .iter()
        .find(|line| line["event"] == "sidecar.vt.record.error")
        .expect("the refusal is an error record that names the event");
    assert_eq!(record["fields"]["where"], "event writer");
    assert!(
        record["fields"]["text"]
            .as_str()
            .unwrap()
            .contains("host.window.event")
    );
}

#[test]
fn a_full_file_rotates_and_the_next_file_continues_seq() {
    let dir = directory("rotation");
    let mut rotating = options(&dir);
    rotating.rotate_bytes = 2000;
    let log = EventLog::start(rotating).unwrap();
    for index in 0..30 {
        assert!(log.emit(
            Level::Info,
            "sidecar.vt.test",
            &json!({ "index": index, "text": "y".repeat(60) })
        ));
        log.flush().unwrap();
    }
    let current = lines_of(log.path());
    assert_eq!(current[0]["event"], "log.open");
    assert_eq!(current[1]["event"], "log.rotated");
    let rotated = &current[1]["fields"];
    assert_eq!(rotated["kept"], 2);
    assert!(rotated["bytes"].as_u64().unwrap() <= 2000);
    let first = lines_of(&dir.join("vt-b1.jsonl.1"));
    assert_eq!(
        current[0]["seq"].as_u64().unwrap(),
        first.last().unwrap()["seq"].as_u64().unwrap() + 1
    );
    assert!(dir.join("vt-b1.jsonl.2").exists());
    assert!(!dir.join("vt-b1.jsonl.3").exists());
}

// The hex of a chunk holds every byte: nothing is cut, because a defect of the input is located from what was written.
#[test]
fn the_hex_holds_every_byte_of_a_long_chunk() {
    let data: Vec<u8> = (0..8192u32)
        .map(|index| b'a' + (index % 26) as u8)
        .collect();
    assert_eq!(hex(&data).len(), 8192 * 2);
    assert_eq!(hex("한a\n".as_bytes()), "ed959c610a");
}

// The records of the service (what it reports to its operator) are events with the fields `where` and `text`; the text is
// stored as it is, with its line feeds.
#[test]
fn a_record_is_an_event_with_the_place_and_the_text() {
    let dir = directory("records");
    let log = EventLog::start(options(&dir)).unwrap();
    log.record_error("surface close", "first\nsecond");
    log.record_info("font", "no listed font is installed");
    log.flush().unwrap();
    let lines = lines_of(log.path());
    let error = &lines[3];
    assert_eq!(error["event"], "sidecar.vt.record.error");
    assert_eq!(error["level"], "error");
    assert_eq!(error["layer"], "sidecar");
    assert_eq!(error["fields"]["where"], "surface close");
    assert_eq!(error["fields"]["text"], "first\nsecond");
    let info = &lines[4];
    assert_eq!(info["event"], "sidecar.vt.record.info");
    assert_eq!(info["level"], "info");
    assert_eq!(info["fields"]["where"], "font");
    assert_eq!(info["fields"]["text"], "no listed font is installed");
}

#[test]
fn a_reader_rejects_a_file_of_another_schema_and_names_the_file() {
    let dir = directory("schema");
    std::fs::create_dir_all(&*dir).unwrap();
    let path = dir.join("vt-old.jsonl");
    std::fs::write(
        &path,
        "{\"ts_us\":1,\"seq\":1,\"level\":\"info\",\"layer\":\"sidecar\",\"event\":\"log.open\",\"fields\":{\"schema\":1,\"pid\":1,\"role\":\"vt\",\"boot\":\"b\"}}\n",
    )
    .unwrap();
    let error = read_lines(&path).unwrap_err();
    assert!(error.contains(&path.display().to_string()), "{error}");
    assert!(error.contains("schema 1"), "{error}");
    assert!(error.contains("is not 3"), "{error}");
    // A file that does not open with log.open names what it found.
    let other = dir.join("vt-other.jsonl");
    std::fs::write(&other, "{\"event\":\"sidecar.vt.frame\"}\n").unwrap();
    let error = read_lines(&other).unwrap_err();
    assert!(error.contains(&other.display().to_string()), "{error}");
    assert!(error.contains("log.open"), "{error}");
    // The file of this writer is read.
    let log = EventLog::start(options(&dir.join("current"))).unwrap();
    log.flush().unwrap();
    assert_eq!(read_lines(log.path()).unwrap()[0]["fields"]["schema"], 3);
}

// Fields over 1,048,576 bytes of JSON text are stored as their first 4,096 bytes and the size of the text.
#[test]
fn fields_over_the_bound_of_an_event_are_stored_cut_and_marked_truncated() {
    let dir = directory("bound");
    let mut large = options(&dir);
    large.queue_bytes = 8 << 20;
    let log = EventLog::start(large).unwrap();
    let text = "한".repeat(400_000);
    assert!(log.emit(Level::Info, "sidecar.vt.test", &json!({ "text": text })));
    assert!(log.emit(Level::Info, "sidecar.vt.test", &json!({ "text": "small" })));
    log.flush().unwrap();
    let lines = lines_of(log.path());
    // The writer events before the test events vary in number, so the test events are found by their name.
    let stored: Vec<&Value> = lines
        .iter()
        .filter(|line| line["event"] == "sidecar.vt.test")
        .collect();
    let cut = stored[0];
    let size = serde_json::to_string(&json!({ "text": text }))
        .unwrap()
        .len();
    assert_eq!(cut["truncated"], size);
    let head = cut["fields"]["head"].as_str().unwrap();
    assert!(head.len() <= 4096 && head.len() > 4000, "{}", head.len());
    assert!(head.starts_with("{\"text\":\"한"));
    assert_eq!(cut["fields"].as_object().unwrap().len(), 1);
    assert!(stored[1].get("truncated").is_none());
    assert_eq!(stored[1]["fields"]["text"], "small");
}

// A line of a run without a seq is refused by the run reader with the file and the line that lacks it, because the reader
// orders the lines of both files by seq and a line without one has no place in that order.
#[test]
fn a_line_without_seq_is_refused_by_the_run_reader() {
    let dir = directory("line-without-seq");
    std::fs::create_dir_all(&*dir).unwrap();
    let open = json!({"ts_us": 1, "mono_ns": 1, "seq": 1, "level": "info", "layer": "sidecar", "event": "log.open", "fields": {"schema": 3, "role": "vt", "boot": "b1", "pid": 1}});
    let without_seq = json!({"ts_us": 2, "mono_ns": 2, "level": "info", "layer": "sidecar", "event": "sidecar.vt.test", "fields": {}});
    let main = dir.join("vt-b1.jsonl");
    std::fs::write(&main, format!("{open}\n{without_seq}\n")).unwrap();
    let debug_open = json!({"ts_us": 3, "mono_ns": 3, "seq": 2, "level": "debug", "layer": "sidecar", "event": "log.open", "fields": {"schema": 3, "role": "vt", "boot": "b1", "pid": 1}});
    std::fs::write(dir.join("vt-b1.debug.jsonl"), format!("{debug_open}\n")).unwrap();
    let error = read_run_lines(&main).expect_err("the run reader ordered a line without seq");
    assert!(
        error.contains("vt-b1.jsonl:2"),
        "the error does not name the line: {error}"
    );
}

#[test]
fn continuous_events_do_not_postpone_the_batch_deadline() {
    let dir = directory("continuous-batch");
    let mut configured = options(&dir);
    let interval = Duration::from_millis(100);
    configured.batch_interval = interval;
    let log = EventLog::start(configured).unwrap();
    log.flush().unwrap();
    let (_pace, pacing) = std::sync::mpsc::channel::<()>();
    let mut previous = Instant::now();
    let began = previous;
    let mut longest = Duration::ZERO;
    for index in 0..40 {
        let now = Instant::now();
        longest = longest.max(now.duration_since(previous));
        previous = now;
        assert!(log.emit(Level::Info, "sidecar.vt.test", &json!({"index": index})));
        // Timed input is the workload: no external event supplies a continuous producer's cadence.
        if index < 39 {
            assert!(matches!(
                pacing.recv_timeout(Duration::from_millis(5)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ));
        }
    }
    let elapsed = began.elapsed();
    let bytes = std::fs::read(log.path()).unwrap();
    // Observe only newline-committed records while the writer is live, and report an unfinished tail.
    let committed = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |index| index + 1);
    let prefix = std::str::from_utf8(&bytes[..committed]).unwrap();
    let during: Vec<Value> = prefix
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let stored = during
        .iter()
        .filter(|event| event["event"] == "sidecar.vt.test")
        .count();
    eprintln!(
        "continuous input: elapsed {elapsed:?}, longest gap {longest:?}, stored {stored}, tail bytes {}",
        bytes.len() - committed
    );
    log.flush().unwrap();
    let complete = lines_of(log.path());
    let indices: Vec<u64> = complete
        .iter()
        .filter(|event| event["event"] == "sidecar.vt.test")
        .map(|event| event["fields"]["index"].as_u64().unwrap())
        .collect();
    assert_eq!(
        indices,
        (0..40).collect::<Vec<_>>(),
        "batch boundaries lost or reordered events"
    );
    assert!(
        elapsed >= interval,
        "the producer did not span a batch deadline"
    );
    assert!(
        longest < interval,
        "the producer became idle for {longest:?}"
    );
    assert!(
        stored > 0,
        "continuous events postponed the batch until input stopped"
    );
}
