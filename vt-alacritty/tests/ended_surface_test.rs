// A surface whose session ended keeps its last screen until its close (docs/spec/vt-core.md#ended-surface), judged on the real
// engine, a real PTY and the output that claude wrote to a real PTY from its start to its exit
// (`tests/fixtures/alternate-switch-claude.json`). The program of the session writes that output and the mark `ENDED` at the
// first cell of the screen and exits, so the session ends as the session of a tab whose program exited. The test is the host
// of the image region: it answers each frame request with a tick and each drawn frame with `consumed`. Every wait ends on an
// output line of the sidecar and counts no reads or time; the limit of .config/nextest.toml bounds a hung test.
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

const CLAUDE: &str = include_str!("fixtures/alternate-switch-claude.json");

/// The program of the ended session: the output of claude through its exit, then the mark `ENDED`, then its own exit.
const ENDING: &str = r#"cat "$1"; printf '\033[1;1HENDED'"#;

/// The program of the session that a restart starts.
const SECOND: &str = r#"printf '\033[1;1HSECOND'; exec sleep 60"#;

/// The connection of one application to the service, as its host.
struct Hosted {
    to_serve: DuplexStream,
    lines: Lines<BufReader<DuplexStream>>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    ticks: u64,
    /// The image envelopes of the drawn frames.
    frames: Vec<Value>,
}

/// The service: the registry that outlives the connections, the PTY service of its sessions and its events.
struct Service {
    registry: Arc<PersistentRegistry>,
    pty: Arc<PtyService>,
    events: Events,
    _logs: tempfile::TempDir,
    /// The file of the output of claude.
    recording: std::path::PathBuf,
    _folder: tempfile::TempDir,
}

impl Service {
    fn start() -> Service {
        let logs = tempfile::tempdir().expect("create the folder of the events");
        let events: Events = Arc::new(
            EventLog::start(Options::service(
                logs.path().to_path_buf(),
                format!("ended-surface-{}", std::process::id()),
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
            output.contains("\x1b[?1049l"),
            "the recording leaves the alternate screen at its exit"
        );
        let folder = tempfile::tempdir().expect("create the folder of the recording");
        let path = folder.path().join("claude");
        std::fs::write(&path, output).expect("write the recording");
        Service {
            registry: PersistentRegistry::new(),
            pty: Arc::new(PtyService::new(events.clone())),
            events,
            _logs: logs,
            recording: path,
            _folder: folder,
        }
    }

    /// Connects an application, as the host does at each start of the application.
    fn connect(&self) -> Hosted {
        let (to_serve, serve_in) = tokio::io::duplex(1 << 20);
        let (serve_out, from_serve) = host_output::pair(16 * 1024 * 1024);
        let engine_factory = Arc::new(|| Box::new(AlacrittyEngine::new()) as Box<dyn Engine>);
        let pty = self.pty.clone();
        let factory = Arc::new(move || {
            Arc::new(soksak_sidecar_vt_core::LocalSessionPort::new_with_owner(
                pty.clone(),
                String::new(),
            )) as Arc<dyn SessionPort>
        });
        let owner = PersistentOwner {
            close: Arc::new(|| Ok(())),
            registry: self.registry.clone(),
            owner: "ended-surface-owner".to_string(),
            log: self.events.clone(),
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
            task,
            ticks: 0,
            frames: Vec::new(),
        }
    }

    /// The open of the program that writes the output of claude and exits.
    fn ending_open(&self) -> Value {
        json!({"operation": "open", "program": "/bin/sh", "directory": "/tmp", "image": "view",
            "args": ["-c", ENDING, "sh", self.recording.to_str().expect("the path is UTF-8")]})
    }
}

impl Hosted {
    async fn send(&mut self, body: Value) {
        let line = json!({"surface": "s1", "root": "/tmp", "body": body});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the request line was not written");
    }

    async fn configure(&mut self, generation: u64, raster: u64, width: u64, height: u64) {
        self.send(json!({"image": {"configure": {"name": "view", "generation": generation, "raster": raster,
            "width": width, "height": height, "scale": 1.0}}}))
            .await;
    }

    async fn drawing(&mut self, generation: u64, drawing: bool) {
        self.send(json!({"image": {"drawing": {"name": "view", "generation": generation, "drawing": drawing}}}))
            .await;
    }

    async fn type_text(&mut self, text: &str) {
        self.send(json!({"operation": "input", "actions": [{"type": "insert", "text": text, "replacementRange": null, "attributed": false}],
            "preedit": {"text": "", "markedRange": null, "selectedRange": null, "replacementRange": null, "attributed": false}}))
            .await;
    }

    /// Reads lines of the surface until one satisfies `matches` and returns the bodies of the lines read, the matching one
    /// last. It answers each frame request with a tick and each drawn frame with `consumed`, and keeps each drawn frame. An
    /// error that `matches` does not accept fails the test.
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
                self.frames.push(image.clone());
                let consumed = json!({"consumed": {"name": image["name"], "generation": image["generation"], "raster": image["raster"], "sequence": image["sequence"]}});
                self.send(json!({"image": consumed})).await;
                continue;
            }
            let body = value["body"].clone();
            let done = matches(&body);
            if !done && (body.get("error").is_some() || value.get("error").is_some()) {
                panic!("the sidecar answered an error: {line}");
            }
            read.push(body);
            if done {
                return read;
            }
        }
    }

    /// Reads the full form of the screen and returns its text, row after row.
    async fn screen_text(&mut self) -> String {
        self.send(json!({"operation": "screen.read"})).await;
        let read = self
            .until(|body| body["event"] == "screen" && body["base"] == true)
            .await;
        read.last().expect("the full form was read")["cells"]
            .as_array()
            .expect("the full form has cells")
            .iter()
            .map(|cell| match cell["grapheme"].as_str() {
                Some("") | None => " ",
                Some(text) => text,
            })
            .collect()
    }

    /// Reads the screen again after each `screen.changed` until it shows `mark`.
    async fn through_mark(&mut self, mark: &str) {
        loop {
            if self.screen_text().await.contains(mark) {
                return;
            }
            self.until(|body| body["event"] == "screen.changed").await;
        }
    }

    /// Waits for a drawn frame of `generation` and `raster` and returns the lines read until it.
    async fn frame_of(&mut self, generation: u64, raster: u64) -> Vec<Value> {
        let mut read = Vec::new();
        loop {
            if self
                .frames
                .iter()
                .any(|frame| frame["generation"] == generation && frame["raster"] == raster)
            {
                return read;
            }
            let drawn = self.frames.len();
            // A frame ends no wait of `until`, so the wait is for any line after which a frame may have arrived.
            read.extend(
                self.until(|body| {
                    body["event"] == "view" || body["event"] == "state" || body["event"] == "exit"
                })
                .await,
            );
            if self.frames.len() == drawn {
                continue;
            }
        }
    }
}

/// Starts the program that writes the output of claude and exits, and waits for its exit and for the screen with its mark.
async fn ended(service: &Service, hosted: &mut Hosted) {
    hosted.send(service.ending_open()).await;
    hosted
        .send(json!({"operation": "screen.watch", "enabled": true}))
        .await;
    hosted.configure(1, 1, 1000, 600).await;
    hosted.until(|body| body["event"] == "exit").await;
    let text = hosted.screen_text().await;
    assert!(
        text.contains("ENDED"),
        "the screen of the ended session shows its mark: {text:?}"
    );
}

fn state_of(read: &[Value]) -> Option<&Value> {
    read.iter().rev().find(|body| body["event"] == "state")
}

/// A tab whose program exited is hidden, shown again and resized: each configure draws the last screen of its session, and an
/// input is refused as the input of an ended session.
#[tokio::test]
async fn an_ended_surface_draws_its_last_screen_after_hide_show_and_resize() {
    let service = Service::start();
    let mut hosted = service.connect();
    ended(&service, &mut hosted).await;
    assert_eq!(
        service.pty.session_count(),
        1,
        "the PTY entry of the ended session stays until the surface closes"
    );

    hosted.drawing(1, false).await;
    hosted.drawing(2, true).await;
    hosted.configure(2, 1, 1000, 600).await;
    let shown = hosted.frame_of(2, 1).await;
    let state = state_of(&shown).expect("the configure of the ended surface sends its state");
    assert_eq!(
        state["ended"], true,
        "the state names the ended session: {state}"
    );
    let shown_cols = state["cols"].as_u64().expect("the state has cols");
    assert!(
        hosted.screen_text().await.contains("ENDED"),
        "the shown tab draws the last screen"
    );

    hosted.configure(2, 2, 640, 360).await;
    let resized = hosted.frame_of(2, 2).await;
    let state = state_of(&resized).expect("the resize of the ended surface sends its state");
    assert_eq!(state["ended"], true, "{state}");
    assert!(
        state["cols"].as_u64().expect("the state has cols") < shown_cols,
        "the resize narrows the grid: {state}"
    );
    assert!(
        hosted.screen_text().await.contains("ENDED"),
        "the resized tab draws the last screen"
    );

    hosted.type_text("x").await;
    let refused = hosted
        .until(|body| body["error"] == "sessionEnded")
        .await
        .pop()
        .expect("the input was answered");
    assert_eq!(
        refused["request"]["operation"], "input",
        "the refusal carries its request: {refused}"
    );
    assert!(
        refused["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains("s1")),
        "{refused}"
    );
}

/// The open that a page sends at its start does not start a session in an ended surface: it answers the end, and a configure
/// after it draws the last screen. An open with `restart` starts the new session in the same surface, on a new screen, and a
/// second one while that session runs is refused.
#[tokio::test]
async fn a_restart_open_starts_a_new_session_in_the_ended_surface() {
    let service = Service::start();
    let mut hosted = service.connect();
    ended(&service, &mut hosted).await;

    hosted.send(service.ending_open()).await;
    let reopened = hosted.until(|body| body["event"] == "exit").await;
    assert!(
        state_of(&reopened).is_none(),
        "the open of a page starts no session: {reopened:?}"
    );
    assert_eq!(service.pty.session_count(), 1);

    hosted
        .send(json!({"operation": "open", "program": "/bin/sh", "directory": "/tmp", "image": "view", "restart": true,
            "args": ["-c", SECOND]}))
        .await;
    let restarted = hosted.until(|body| body["event"] == "state").await;
    let state = state_of(&restarted).expect("the restart sends the state of its session");
    assert_eq!(state["ended"], false, "{state}");
    hosted.through_mark("SECOND").await;
    let text = hosted.screen_text().await;
    assert!(
        !text.contains("ENDED"),
        "the new session starts on a new screen: {text:?}"
    );
    assert_eq!(
        service.pty.session_count(),
        1,
        "the restart closed the PTY entry of the ended session"
    );

    hosted
        .send(json!({"operation": "open", "program": "/bin/sh", "directory": "/tmp", "image": "view", "restart": true,
            "args": ["-c", SECOND]}))
        .await;
    let refused = hosted
        .until(|body| body["error"] == "sessionRunning")
        .await
        .pop()
        .expect("the second restart was answered");
    assert!(refused["reason"].is_string(), "{refused}");

    hosted.send(json!({"operation": "close"})).await;
    hosted.until(|body| body == &json!({})).await;
    assert_eq!(service.pty.session_count(), 0);
}

/// The application restarts while the service runs: the surface of the ended session reports its end to the new connection,
/// draws its last screen at the configure of the new application, restarts, and closes.
#[tokio::test]
async fn an_ended_surface_shows_its_screen_and_restarts_after_an_application_restart() {
    let service = Service::start();
    let mut first = service.connect();
    ended(&service, &mut first).await;
    drop(first.to_serve);
    first
        .task
        .await
        .expect("the first connection task ended")
        .expect("the first connection ended without an error");

    let mut hosted = service.connect();
    hosted.send(service.ending_open()).await;
    hosted.until(|body| body["event"] == "exit").await;
    hosted
        .send(json!({"operation": "screen.watch", "enabled": true}))
        .await;
    hosted.configure(3, 1, 1000, 600).await;
    let shown = hosted.frame_of(3, 1).await;
    assert_eq!(
        state_of(&shown).expect("the configure sends the state")["ended"],
        true
    );
    assert!(
        hosted.screen_text().await.contains("ENDED"),
        "the surface draws the last screen of its session for the new application"
    );

    hosted
        .send(json!({"operation": "open", "program": "/bin/sh", "directory": "/tmp", "image": "view", "restart": true,
            "args": ["-c", SECOND]}))
        .await;
    hosted.until(|body| body["event"] == "state").await;
    hosted.through_mark("SECOND").await;

    hosted.send(json!({"operation": "close"})).await;
    hosted.until(|body| body == &json!({})).await;
    assert_eq!(service.pty.session_count(), 0);
}

/// The close of an ended surface after an application restart closes the PTY entry of its session.
#[tokio::test]
async fn the_close_of_an_ended_surface_after_an_application_restart_closes_its_session() {
    let service = Service::start();
    let mut first = service.connect();
    ended(&service, &mut first).await;
    drop(first.to_serve);
    first
        .task
        .await
        .expect("the first connection task ended")
        .expect("the first connection ended without an error");

    let mut hosted = service.connect();
    hosted.send(json!({"operation": "close"})).await;
    hosted.until(|body| body == &json!({})).await;
    assert_eq!(service.pty.session_count(), 0);
}
