// The open of a page that starts again on a surface whose session runs while its region is hidden answers with the session
// (docs/spec/vt-core.md#terminal-sidecar-vt-core), judged on the real engine, a real PTY and the output that claude wrote to the
// PTY of a tab from its start through one turn (`tests/fixtures/program-status-claude.json`), whose OSC 7501 reports give the
// program status. The program of the session writes that output in its order and waits, so the session runs as the session of a
// tab whose program rests at its prompt. The test is the host of the image region and sends the requests in the order that the
// host sent them for a tab under a shown overlay at a reload of its window: the hidden drawing state, the detach of the image of
// the ended view, the hidden drawing state of the new view and the open of the new page. Every wait ends on an output line of
// the sidecar and counts no reads or time; the limit of .config/nextest.toml bounds a hung test.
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
                format!("hidden-reopen-{}", std::process::id()),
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
            owner: "hidden-reopen-owner".to_string(),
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

    /// The open of the page of the tab, the same at its first start and at each start after a reload.
    async fn open(&mut self) {
        let recording = self
            .recording
            .to_str()
            .expect("the path is UTF-8")
            .to_string();
        self.send(
            json!({"operation": "open", "program": "/bin/sh", "directory": "/tmp", "image": "view",
            "args": ["-c", RESTING, "sh", recording]}),
        )
        .await;
    }

    async fn drawing(&mut self, generation: u64, hidden: bool) {
        self.send(json!({"image": {"drawing": {"name": "view", "generation": generation, "drawing": false, "hidden": hidden}}}))
            .await;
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

fn reports_done(body: &Value) -> bool {
    body["event"] == "program.status"
        && body["records"]
            .as_array()
            .is_some_and(|records| records.iter().any(|record| record["state"] == "done"))
}

/// Whether the body is a process list that names the foreground program of the session.
fn waits(body: &Value) -> bool {
    body["event"] == "processes"
        && body["foreground"]["pid"]
            .as_u64()
            .is_some_and(|pid| pid > 0)
}

/// A tab under a shown overlay whose window reloads: the page that starts again opens the surface whose session runs while its
/// region is hidden, so no configure follows. The open answers with the `session` event of the running session and the current
/// process list, so the page opens the session and reads the program status, which holds the report of the program.
#[tokio::test]
async fn the_open_of_a_hidden_surface_whose_session_runs_answers_its_session() {
    let mut hosted = Hosted::start();

    // The tab is shown: its page opens and the configure starts the session, which writes the output of claude.
    hosted.drawing(1, false).await;
    hosted.open().await;
    hosted
        .send(json!({"image": {"configure": {"name": "view", "generation": 1, "raster": 1, "width": 760, "height": 600, "scale": 1.0}}}))
        .await;
    let opened = hosted.until(|body| body["event"] == "state").await;
    let session = opened.last().expect("the state was read")["sessionId"]
        .as_str()
        .expect("the state names the session")
        .to_string();
    // The page holds the report of the turn and a process list with the foreground program of the session, in either order.
    let mut read = opened;
    while !(read.iter().any(reports_done) && read.iter().any(waits)) {
        read.extend(hosted.until(|body| reports_done(body) || waits(body)).await);
    }

    // The overlay is shown over the tab, then the window reloads: the host detaches the image of the ended view, and the new view
    // is hidden before its page opens.
    hosted.drawing(1, true).await;
    hosted
        .send(json!({"image": {"detach": {"name": "view", "generation": 1, "request": "image-detach-reload"}}}))
        .await;
    hosted
        .until(|body| body["image"]["detached"]["result"] == "detached")
        .await;
    hosted.drawing(2, true).await;
    hosted.open().await;
    hosted
        .send(json!({"operation": "program.status.read"}))
        .await;
    let reopened = hosted
        .until(|body| body["event"] == "program.status.current")
        .await;

    let answered = reopened
        .iter()
        .find(|body| body["event"] == "session" || body["event"] == "state");
    assert_eq!(
        answered.map(|body| (body["event"].clone(), body["sessionId"].clone())),
        Some((json!("session"), json!(session))),
        "the open of the hidden surface answers with its running session: {reopened:?}"
    );
    let processes = reopened
        .iter()
        .find(|body| body["event"] == "processes")
        .unwrap_or_else(|| {
            panic!("the open sends the process list to the page that holds none: {reopened:?}")
        });
    assert!(
        processes["foreground"]["command"]
            .as_str()
            .is_some_and(|command| command.ends_with("sleep")),
        "the foreground program of the session is its wait: {processes}"
    );
    let current = reopened.last().expect("the read reply was read");
    assert!(
        current["records"].as_array().is_some_and(|records| records
            .iter()
            .any(|record| record["state"] == "done" && record["app"] == "claude-code")),
        "the program status of the session holds the report of claude: {current}"
    );
}
