// The session of a surface without image, such as the background session of a hidden tab after a reload of its window, reports
// the program state value of its program (docs/spec/vt-core.md#background-program-state), judged on the real engine, a real PTY
// and the output that claude wrote to the PTY of a tab from its start through one turn (`tests/fixtures/program-status-claude.json`),
// whose OSC 7501 reports give the program status. The program of the session writes that output in its order and waits in the
// foreground of the terminal, so the session runs as the session of a tab whose program rests at its prompt. Every wait ends on
// an output line of the sidecar and counts no reads or time; the limit of .config/nextest.toml bounds a hung test.
// Unix only: the program of each session is a /bin/sh script, which Windows does not run (S331).
#![cfg(unix)]
#[allow(dead_code)]
#[path = "../src/engine.rs"]
mod engine;
#[path = "../../vt-core/tests/support/host_output_test.rs"]
mod host_output;

use engine::AlacrittyEngine;
use serde_json::{Value, json};
use soksak_sidecar_vt_core::Engine;
use soksak_sidecar_vt_core::events::{EventLog, Events, Options};
use soksak_sidecar_vt_core::protocol::{
    PersistentOwner, PersistentRegistry, SessionPort, serve_with_registry,
};
use soksak_sidecar_vt_core::pty::PtyService;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

const CLAUDE: &str = include_str!("fixtures/program-status-claude.json");

/// The program of the session: the output of claude in its order, then a wait in the foreground of the terminal.
const RESTING: &str = r#"cat "$1"; exec sleep 600"#;

/// The connection of the application to the service, as its host.
struct Hosted {
    to_serve: DuplexStream,
    lines: Lines<BufReader<DuplexStream>>,
    _task: tokio::task::JoinHandle<std::io::Result<()>>,
    _logs: tempfile::TempDir,
    _folder: tempfile::TempDir,
    recording: std::path::PathBuf,
    ticks: u64,
}

impl Hosted {
    fn start() -> Hosted {
        let logs = tempfile::tempdir().expect("create the folder of the events");
        let events: Events = Arc::new(
            EventLog::start(Options::service(
                logs.path().to_path_buf(),
                format!("background-program-{}", std::process::id()),
            ))
            .expect("start the writer of the events"),
        );
        let recording: Value = serde_json::from_str(CLAUDE).expect("the fixture is JSON");
        let output: String = recording["steps"]
            .as_array()
            .expect("the fixture has steps")
            .iter()
            .map(|step| step["output"].as_str().expect("each step has output"))
            .collect();
        assert!(
            output.contains("\x1b]7501;state=done:app=claude-code\x07"),
            "the recording ends its turn with a report of the program"
        );
        let folder = tempfile::tempdir().expect("create the folder of the recording");
        let path = folder.path().join("claude");
        std::fs::write(&path, output).expect("write the recording");

        let (to_serve, serve_in) = tokio::io::duplex(1 << 20);
        let (serve_out, from_serve) = host_output::pair(16 * 1024 * 1024);
        let engine_factory = Arc::new(|| Box::new(AlacrittyEngine::new()) as Box<dyn Engine>);
        let pty = Arc::new(PtyService::new(events.clone()));
        let factory = Arc::new(move || {
            Arc::new(soksak_sidecar_vt_core::LocalSessionPort::new_with_owner(
                pty.clone(),
                String::new(),
            )) as Arc<dyn SessionPort>
        });
        let owner = PersistentOwner {
            close: Arc::new(|| Ok(())),
            registry: PersistentRegistry::new(),
            owner: "background-program-owner".to_string(),
            log: events,
        };
        let task = tokio::spawn(serve_with_registry(
            engine_factory,
            serve_in,
            serve_out,
            factory,
            owner,
        ));
        Hosted {
            to_serve,
            lines: BufReader::new(from_serve).lines(),
            _task: task,
            _logs: logs,
            _folder: folder,
            recording: path,
            ticks: 0,
        }
    }

    async fn send(&mut self, body: Value) {
        let line = json!({"surface": "s1", "root": "/tmp", "body": body});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the request line was not written");
    }

    /// The open of the page of the tab with its image region, or of the background session of the hidden tab without one, as the
    /// workbench sends the declared operation of the terminal plugin.
    async fn open(&mut self, image: bool) {
        let recording = self
            .recording
            .to_str()
            .expect("the path is UTF-8")
            .to_string();
        let mut body = json!({"operation": "open", "program": "/bin/sh", "directory": "/tmp",
            "args": ["-c", RESTING, "sh", recording]});
        if image {
            body["image"] = json!("view");
        } else {
            // The workbench sends the value of the shell setting with the mapped tab parameters of the declaration, as the terminal
            // plugin declares them (docs/spec/vt-core.md#background-program-state).
            body["shell"] = json!("login");
        }
        self.send(body).await;
    }

    /// Sends a request that waits for its reply with the correlation identifiers `cids`.
    async fn ask(&mut self, body: Value, cids: &[&str]) {
        let line = json!({"surface": "s1", "root": "/tmp", "cids": cids, "body": body});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the request line was not written");
    }

    /// Reads lines until a line of the surface whose body is the event `event`, and returns that whole line.
    async fn line_of(&mut self, event: &str) -> Value {
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .expect("failed to read a sidecar line")
                .expect("the sidecar closed its output");
            let value: Value = serde_json::from_str(&line).expect("the sidecar line is not JSON");
            if value["body"]["error"].is_string() {
                panic!("the sidecar answered an error: {line}");
            }
            if value["body"]["event"] == event {
                return value;
            }
        }
    }

    /// Reads lines of the surface until one satisfies `matches` and returns the bodies of the lines read, the matching one
    /// last. It answers each frame request with a tick and each drawn frame with `consumed`. An error fails the test.
    async fn until(&mut self, matches: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut read = Vec::new();
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .expect("failed to read a sidecar line")
                .expect("the sidecar closed its output");
            let value: Value = serde_json::from_str(&line).expect("the sidecar line is not JSON");
            let image = &value["body"]["image"];
            if let Some(want) = image.get("want") {
                self.ticks += 1;
                let tick = json!({"tick": {"name": want["name"], "generation": want["generation"], "sequence": self.ticks, "refreshRate": 120}});
                self.send(json!({"image": tick})).await;
                continue;
            }
            if image["sequence"].is_u64() && image["token"].is_object() {
                let consumed = json!({"consumed": {"name": image["name"], "generation": image["generation"], "raster": image["raster"], "sequence": image["sequence"]}});
                self.send(json!({"image": consumed})).await;
                continue;
            }
            let body = value["body"].clone();
            if body.get("error").is_some() || value.get("error").is_some() {
                panic!("the sidecar answered an error: {line}");
            }
            let done = matches(&body);
            read.push(body);
            if done {
                return read;
            }
        }
    }
}

/// Whether the body is the program state of claude at rest at its prompt with the process id of the foreground program.
fn claude_rests(body: &Value) -> bool {
    body["event"] == "program.state"
        && body["program"]["state"] == "idle"
        && body["program"]["app"] == "claude-code"
        && body["program"]["pid"].as_u64().is_some_and(|pid| pid > 0)
}

/// Whether a program state value has the form of core docs/spec/program-state.md#value.
fn program_value(program: &Value) -> bool {
    program.is_null()
        || (program.as_object().is_some_and(|object| object.len() == 3)
            && ["idle", "working", "blocked"].contains(&program["state"].as_str().unwrap_or(""))
            && (program["pid"].is_null() || program["pid"].as_u64().is_some_and(|pid| pid > 0))
            && (program["app"].is_null()
                || program["app"].as_str().is_some_and(|app| !app.is_empty())))
}

/// The background session of a hidden tab sends the program state value of its program, and a later open without image, as the
/// background open after a reload of the window, sends the current value again at once.
#[tokio::test]
async fn a_surface_without_image_sends_the_program_state_of_its_session() {
    let mut hosted = Hosted::start();

    hosted.open(false).await;
    let read = hosted.until(claude_rests).await;
    for body in read.iter().filter(|body| body["event"] == "program.state") {
        assert!(
            program_value(&body["program"]),
            "each program state is a program value: {body}"
        );
    }
    assert!(
        !read.iter().any(|body| body["event"] == "program.status"),
        "a surface without image sends no program status event: {read:?}"
    );
    let rested = read.last().expect("the state was read")["program"].clone();

    hosted.open(false).await;
    let reopened = hosted.until(|body| body["event"] == "program.state").await;
    assert_eq!(
        reopened.last().expect("the state was read")["program"],
        rested,
        "the open without image of the running session sends its current program state: {reopened:?}"
    );
}

/// The background session of a hidden tab sends the activity of its session after its program state, the level that the terminal
/// page derives for a mounted tab: claude that rests at its prompt after its turn is idle. A later open without image sends it again.
#[tokio::test]
async fn a_surface_without_image_sends_the_activity_of_its_session() {
    let mut hosted = Hosted::start();

    hosted.open(false).await;
    let mut read = hosted.until(claude_rests).await;
    // The reply of a read follows each event that the surface sent before it on the same channel.
    hosted
        .ask(json!({"operation": "screen.read"}), &["read-1"])
        .await;
    read.extend(hosted.until(|body| body["event"] == "screen").await);
    let activities: Vec<&Value> = read
        .iter()
        .filter(|body| body["event"] == "activity")
        .map(|body| &body["activity"])
        .collect();
    assert!(
        activities.iter().all(|activity| activity.is_null()
            || ["attention", "running", "failed", "idle"]
                .contains(&activity.as_str().unwrap_or(""))),
        "each activity is a level or null: {activities:?}"
    );
    assert_eq!(
        activities.last().copied(),
        Some(&json!("idle")),
        "claude at rest gives idle: {read:?}"
    );
    let rested = read.iter().rposition(claude_rests).expect("claude rests");
    assert!(
        read[rested..]
            .iter()
            .any(|body| body["event"] == "activity"),
        "the activity follows the program state: {read:?}"
    );

    hosted.open(false).await;
    let reopened = hosted.until(|body| body["event"] == "activity").await;
    assert_eq!(
        reopened.last().expect("the activity was read")["activity"],
        json!("idle"),
        "the open without image of the running session sends its current activity: {reopened:?}"
    );
    assert!(
        reopened.iter().any(|body| body["event"] == "program.state"),
        "the program state comes first: {reopened:?}"
    );
}

/// A surface whose page opened it with its image region takes the program status events and receives no program state.
#[tokio::test]
async fn a_surface_with_image_receives_no_program_state() {
    let mut hosted = Hosted::start();

    hosted.open(true).await;
    hosted
        .send(json!({"image": {"configure": {"name": "view", "generation": 1, "raster": 1, "width": 760, "height": 600, "scale": 1.0}}}))
        .await;
    let read = hosted
        .until(|body| {
            body["event"] == "program.status"
                && body["records"].as_array().is_some_and(|records| {
                    records
                        .iter()
                        .any(|record| record["state"] == "done" && record["app"] == "claude-code")
                })
        })
        .await;
    assert!(
        !read.iter().any(|body| body["event"] == "program.state"),
        "a surface with image receives no program state: {read:?}"
    );
    assert!(
        !read.iter().any(|body| body["event"] == "activity"),
        "a surface with image receives no activity: {read:?}"
    );
}

/// core.tab.read reads the screen of the background session of a hidden tab with screen.read and waits for the reply that carries the
/// correlation identifiers of its request, so the full screen message of the reply carries them.
#[tokio::test]
async fn the_screen_read_of_a_surface_without_image_answers_its_request() {
    let mut hosted = Hosted::start();

    hosted.open(false).await;
    hosted.until(claude_rests).await;
    hosted
        .ask(json!({"operation": "screen.read"}), &["read-1"])
        .await;
    let screen = hosted.line_of("screen").await;
    assert_eq!(
        screen["cids"],
        json!(["read-1"]),
        "the screen of the read names its request: {screen}"
    );
    assert_eq!(
        screen["body"]["base"],
        json!(true),
        "the reply of a screen read is the full form: {screen}"
    );
}
