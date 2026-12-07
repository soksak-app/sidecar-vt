// The state of the alternate screen reaches the page while its region draws no frame (docs/spec/vt-core.md#alternate-state).
// The fixtures `tests/fixtures/alternate-switch-claude.json` and `tests/fixtures/alternate-switch-codex.json` hold the output
// that claude and codex wrote to a real PTY while each entered the alternate screen and left it at its exit. A program of the
// session writes the steps up to the entry and the mark `ENTERED`, waits for a line of input, and writes the other steps and the
// mark `LEFT`; the real engine and a real PTY run it. The test is the host of the image region: it answers each frame request
// with a tick and each drawn frame with `consumed`. Every wait ends on an output line of the sidecar and counts no reads or time:
// the test reads the full screen at the start and after each `screen.changed` until the screen shows the mark, and the answer of
// a read follows every event of the output before it; the limit of .config/nextest.toml bounds a hung test.
// Unix only: the program of each session is a /bin/sh script (cat, printf, read, sleep), which Windows does not run (S331).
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
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};

const CLAUDE: &str = include_str!("fixtures/alternate-switch-claude.json");
const CODEX: &str = include_str!("fixtures/alternate-switch-codex.json");

/// The program of the session: the first part, the mark `ENTERED`, a line of input, the second part and the mark `LEFT`. Each
/// mark is written at the first cell of the screen, because the grid of the test can be narrower than the PTY of the recording.
const PROGRAM: &str = r#"cat "$1"; printf '\033[1;1HENTERED'; read line; cat "$2"; printf '\033[1;1HLEFT'; exec sleep 60"#;

struct Hosted {
    to_serve: DuplexStream,
    lines: Lines<BufReader<DuplexStream>>,
    _task: tokio::task::JoinHandle<std::io::Result<()>>,
    _logs: tempfile::TempDir,
    ticks: u64,
    /// The image envelopes of the drawn frames.
    frames: Vec<Value>,
}

impl Hosted {
    fn start() -> Hosted {
        let logs = tempfile::tempdir().expect("create the folder of the events");
        let events: Events = Arc::new(
            EventLog::start(Options::service(
                logs.path().to_path_buf(),
                format!("alternate-state-{}", std::process::id()),
            ))
            .expect("start the writer of the events"),
        );
        let (to_serve, serve_in) = tokio::io::duplex(1 << 20);
        let (serve_out, from_serve) = host_output::pair(16 * 1024 * 1024);
        let engine_factory = Arc::new(|| Box::new(AlacrittyEngine::new()) as Box<dyn Engine>);
        let port_events = events.clone();
        let factory = Arc::new(move || {
            Arc::new(soksak_sidecar_vt_core::LocalSessionPort::new_with_owner(
                Arc::new(soksak_sidecar_vt_core::pty::PtyService::new(
                    port_events.clone(),
                )),
                String::new(),
            )) as Arc<dyn SessionPort>
        });
        let owner = PersistentOwner {
            close: Arc::new(|| Ok(())),
            registry: PersistentRegistry::new(),
            owner: "alternate-state-owner".to_string(),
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
            ticks: 0,
            frames: Vec::new(),
        }
    }

    async fn send(&mut self, body: Value) {
        let line = json!({"surface": "s1", "root": "/tmp", "body": body});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the request line was not written");
    }

    /// Reads lines of the surface until one satisfies `matches` and returns the bodies of the lines read, the matching one
    /// last. It answers each frame request with a tick and each drawn frame with `consumed`, and keeps each drawn frame.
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
            if value["body"]["error"].is_string() {
                panic!("the sidecar answered an error: {line}");
            }
            if value["surface"] != "s1" {
                continue;
            }
            let body = value["body"].clone();
            let done = matches(&body);
            read.push(body);
            if done {
                return read;
            }
        }
    }

    /// Reads the full screen, and again after each `screen.changed`, until a row shows `mark`, and returns the bodies of the
    /// lines read. The answer of a read follows every event of the output before it.
    async fn through_mark(&mut self, mark: &str) -> Vec<Value> {
        let mut read = Vec::new();
        loop {
            self.send(json!({"operation": "screen.read"})).await;
            let lines = self
                .until(|body| body["event"] == "screen" && body["base"] == true)
                .await;
            let screen = lines.last().expect("the full form was read").clone();
            read.extend(lines);
            let text: String = screen["cells"]
                .as_array()
                .expect("the full form has cells")
                .iter()
                .map(|cell| cell["grapheme"].as_str().unwrap_or(" "))
                .collect();
            if text.contains(mark) {
                return read;
            }
            read.extend(self.until(|body| body["event"] == "screen.changed").await);
        }
    }
}

/// The steps of a fixture, split after the first step from the entry into the alternate screen on that no synchronized update
/// (mode 2026) is open, so that the engine applies the first part before the mark that follows it.
fn parts(recording: &str) -> (Vec<u8>, Vec<u8>) {
    let recording: Value = serde_json::from_str(recording).expect("the fixture is JSON");
    let steps: Vec<&str> = recording["steps"]
        .as_array()
        .expect("the fixture has steps")
        .iter()
        .map(|step| step["output"].as_str().expect("each step has output"))
        .collect();
    let entry = steps
        .iter()
        .position(|output| output.contains("\x1b[?1049h"))
        .expect("the recording enters the alternate screen");
    let mut open = 0i64;
    let mut split = None;
    for (index, output) in steps.iter().enumerate() {
        open += output.matches("\x1b[?2026h").count() as i64;
        open -= output.matches("\x1b[?2026l").count() as i64;
        if index >= entry && open == 0 {
            split = Some(index);
            break;
        }
    }
    let split = split.expect("a synchronized update closes after the entry");
    assert!(
        steps[split + 1..]
            .iter()
            .any(|output| output.contains("\x1b[?1049l")),
        "the recording leaves the alternate screen after the first part"
    );
    (
        steps[..=split].concat().into_bytes(),
        steps[split + 1..].concat().into_bytes(),
    )
}

/// The last `alternate` event among `bodies`, as `(active, history, dropped)`.
fn last_alternate(bodies: &[Value]) -> Option<(bool, u64, u64)> {
    bodies
        .iter()
        .rev()
        .find(|body| body["event"] == "alternate")
        .map(|body| {
            (
                body["active"].as_bool().expect("active is a boolean"),
                body["history"].as_u64().expect("history is a count"),
                body["dropped"].as_u64().expect("dropped is a count"),
            )
        })
}

/// Opens the program of the recording with the image `image` or without one, and with the region of the image not drawing.
async fn switch_without_drawing(recording: &str, image: bool) {
    let (entry, rest) = parts(recording);
    let folder = tempfile::tempdir().expect("create the folder of the parts");
    let first = folder.path().join("entry");
    let second = folder.path().join("rest");
    std::fs::write(&first, entry).expect("write the first part");
    std::fs::write(&second, rest).expect("write the second part");
    let mut hosted = Hosted::start();
    let mut open = json!({"operation": "open", "program": "/bin/sh", "directory": "/tmp",
        "args": ["-c", PROGRAM, "sh", first.to_str().unwrap(), second.to_str().unwrap()]});
    if image {
        open["image"] = json!("view");
    }
    hosted.send(open.clone()).await;
    hosted
        .send(json!({"operation": "screen.watch", "enabled": true}))
        .await;
    if image {
        // The window of the region is covered before the image is configured, so the region draws no frame.
        hosted
            .send(
                json!({"image": {"drawing": {"name": "view", "generation": 1, "drawing": false}}}),
            )
            .await;
        hosted
            .send(json!({"image": {"configure": {"name": "view", "generation": 1, "raster": 1, "width": 1000, "height": 600, "scale": 1.0}}}))
            .await;
    }

    let entered = hosted.through_mark("ENTERED").await;
    assert_eq!(
        last_alternate(&entered).map(|(active, _, _)| active),
        Some(true),
        "the page learns that the program entered the alternate screen; the lines were {entered:?}"
    );
    // A page that starts again on the surface while the program draws on the alternate screen sends its open again and holds
    // the primary screen: the sidecar sends the current state.
    hosted.send(open).await;
    let reopened = hosted.until(|body| body["event"] == "alternate").await;
    assert_eq!(
        last_alternate(&reopened),
        last_alternate(&entered),
        "the page that opens again receives the state; the lines were {reopened:?}"
    );
    hosted
        .send(json!({"operation": "input", "actions": [{"type": "insert", "text": "\r", "replacementRange": null, "attributed": false}],
            "preedit": {"text": "", "markedRange": null, "selectedRange": null, "replacementRange": null, "attributed": false}}))
        .await;
    let left = hosted.through_mark("LEFT").await;
    assert_eq!(
        last_alternate(&left).map(|(active, _, _)| active),
        Some(false),
        "the page learns that the program left the alternate screen; the lines were {left:?}"
    );
    assert!(
        hosted.frames.is_empty(),
        "the region drew no frame: {:?}",
        hosted.frames
    );
}

#[tokio::test]
async fn a_region_that_draws_no_frame_learns_that_claude_enters_and_leaves_the_alternate_screen() {
    switch_without_drawing(CLAUDE, true).await;
}

#[tokio::test]
async fn a_region_that_draws_no_frame_learns_that_codex_enters_and_leaves_the_alternate_screen() {
    switch_without_drawing(CODEX, true).await;
}

#[tokio::test]
async fn a_surface_without_image_learns_that_claude_enters_and_leaves_the_alternate_screen() {
    switch_without_drawing(CLAUDE, false).await;
}

#[tokio::test]
async fn a_surface_without_image_learns_that_codex_enters_and_leaves_the_alternate_screen() {
    switch_without_drawing(CODEX, false).await;
}
