// Checks the owned-session operations of core docs/spec/persistent-services.md#owned-sessions through the persistent service,
// a real engine and a real PTY (S241-2, core F1062-4). Each request is an owned-session body (`open` with an object `session`,
// `resize` or `end`) on the owner surface; each reply is found by its correlation identifier, and a wait ends after a timeout,
// so a missing reply fails the assertion instead of blocking the test.
// On Windows only the refusals that start no program run: every other test opens a session with /bin/cat, a /bin/sh script
// or /bin/zsh, which Windows does not have, so the helpers of those tests are unused there (S331).
#![cfg_attr(windows, allow(dead_code))]
#[allow(dead_code)]
#[path = "../src/engine.rs"]
mod engine;
#[path = "../../vt-core/tests/support/host_output_test.rs"]
mod host_output;

use engine::AlacrittyEngine;
use serde_json::{Value, json};
use soksak_sidecar_vt_core::events::{EventLog, Events, Options};
use soksak_sidecar_vt_core::protocol::{
    DaemonEvent, PersistentOwner, PersistentRegistry, Processes, SessionPort, ShellRequest,
    serve_with_registry,
};
use soksak_sidecar_vt_core::{Engine, LocalSessionPort, pty, pty::PtyService};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines};
use tokio::sync::{Notify, mpsc};

/// The longest wait for one reply.
const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

/// A persistent service whose input and output are the two ends of the test.
struct Service {
    to_serve: DuplexStream,
    lines: Lines<BufReader<DuplexStream>>,
    _task: tokio::task::JoinHandle<std::io::Result<()>>,
    /// The folder of the events that the service owns, or None when the caller keeps it.
    _logs: Option<tempfile::TempDir>,
}

fn start_service(registry: Arc<PersistentRegistry>, owner: &str) -> Service {
    let logs = tempfile::tempdir().expect("create the folder of the events");
    let mut service = start_service_logging(registry, owner, logs.path());
    service._logs = Some(logs);
    service
}

/// Starts the service of `start_service` with its events in `folder`, which the caller keeps.
fn start_service_logging(
    registry: Arc<PersistentRegistry>,
    owner: &str,
    folder: &std::path::Path,
) -> Service {
    start_service_with(registry, owner, folder, None, None).0
}

/// Starts the service of `start_service` whose session ports hold the end of each session at `held` (`HeldEndPort`).
fn start_service_holding_ends(owner: &str, held: Arc<HeldEnds>) -> Service {
    let logs = tempfile::tempdir().expect("create the folder of the events");
    let mut service = start_service_with(
        PersistentRegistry::new(),
        owner,
        logs.path(),
        None,
        Some(held),
    )
    .0;
    service._logs = Some(logs);
    service
}

/// Starts the service of `start_service` with its events in `folder` under the policy file `policy`, or the default policy, and returns
/// the writer of its events, which the test flushes before it reads the files of `folder`. With `held`, each session port is a
/// `HeldEndPort`.
fn start_service_with(
    registry: Arc<PersistentRegistry>,
    owner: &str,
    folder: &std::path::Path,
    policy: Option<std::path::PathBuf>,
    held: Option<Arc<HeldEnds>>,
) -> (Service, Events) {
    let mut options = Options::service(
        folder.to_path_buf(),
        format!("owned-sessions-{}", std::process::id()),
    );
    options.policy_file = policy;
    let events: Events =
        Arc::new(EventLog::start(options).expect("start the writer of the events"));
    let (to_serve, serve_in) = tokio::io::duplex(1 << 20);
    let (serve_out, from_serve) = host_output::pair(16 * 1024 * 1024);
    let engine_factory = Arc::new(|| Box::new(AlacrittyEngine::new()) as Box<dyn Engine>);
    let writer = events.clone();
    let port_events = events.clone();
    let factory = Arc::new(move || {
        let port = LocalSessionPort::new_with_owner(
            Arc::new(PtyService::new(port_events.clone())),
            String::new(),
        );
        match &held {
            Some(held) => Arc::new(HeldEndPort {
                port,
                held: Arc::clone(held),
            }) as Arc<dyn SessionPort>,
            None => Arc::new(port) as Arc<dyn SessionPort>,
        }
    });
    let owner = PersistentOwner {
        close: Arc::new(|| Ok(())),
        registry,
        owner: owner.to_string(),
        log: events,
    };
    let task = tokio::spawn(serve_with_registry(
        engine_factory,
        serve_in,
        serve_out,
        factory,
        owner,
    ));
    (
        Service {
            to_serve,
            lines: BufReader::new(from_serve).lines(),
            _task: task,
            _logs: None,
        },
        writer,
    )
}

impl Service {
    /// Sends one owned-session body from `surface` with the correlation identifier `cid`.
    async fn send(&mut self, surface: &str, cid: &str, body: Value) {
        let line = json!({"surface": surface, "root": "/project", "cids": [cid], "body": body});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the request line was not written");
    }

    /// Reads lines until the reply of `cid` arrives and returns its `body`.
    async fn reply(&mut self, cid: &str) -> Value {
        loop {
            let line = tokio::time::timeout(REPLY_TIMEOUT, self.lines.next_line())
                .await
                .unwrap_or_else(|_| panic!("no reply to {cid} within {REPLY_TIMEOUT:?}"))
                .expect("read a line of the service")
                .expect("the service closed its output");
            let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
            let answers = value["cids"]
                .as_array()
                .is_some_and(|cids| cids.iter().any(|c| c == cid));
            if answers {
                return value["body"].clone();
            }
        }
    }
}

/// The end events that the session ports of a service hold: `reached` is notified when the end of a session reaches its port, which
/// holds the end until `release` is notified.
#[derive(Default)]
struct HeldEnds {
    reached: Notify,
    release: Notify,
}

/// The port of a real PTY whose events hold the end of the session at `held`. The PTY service sends that end after it reaped the
/// child and closed the master and the writer of the session, so while the port holds it, the session has ended and its task has
/// not received the end.
struct HeldEndPort {
    port: LocalSessionPort,
    held: Arc<HeldEnds>,
}

#[async_trait::async_trait]
impl SessionPort for HeldEndPort {
    async fn open(&self, request: &ShellRequest, cols: u16, rows: u16) -> Result<String, String> {
        self.port.open(request, cols, rows).await
    }
    async fn write(
        &self,
        session_id: &str,
        origin: pty::WriteOrigin,
        data: Arc<[u8]>,
    ) -> Result<pty::WriteCompletion, String> {
        self.port.write(session_id, origin, data).await
    }
    async fn resize(&self, session_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.port.resize(session_id, cols, rows).await
    }
    async fn close(&self, session_id: &str) -> Result<(), String> {
        self.port.close(session_id).await
    }
    async fn get_events(&self) -> mpsc::Receiver<DaemonEvent> {
        let mut events = self.port.get_events().await;
        let (forward, held_events) = pty::output_channel();
        let held = Arc::clone(&self.held);
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if matches!(event, DaemonEvent::Exit { .. }) {
                    held.reached.notify_one();
                    held.release.notified().await;
                }
                if forward.send(event).await.is_err() {
                    break;
                }
            }
        });
        held_events
    }
    fn processes(&self, session_id: &str) -> Result<Processes, String> {
        self.port.processes(session_id)
    }
    fn child_reaped(&self, session_id: &str) -> Result<bool, String> {
        self.port.child_reaped(session_id)
    }
}

fn open_body(creation: &str, size: Value, params: Value) -> Value {
    json!({"operation": "open", "session": {"creation": creation}, "size": size, "params": params, "plugin": "terminal"})
}

/// A program that waits on its terminal input, so a session stays open until its `end` or the end of the service.
fn cat_params() -> Value {
    json!({"program": "/bin/cat"})
}

fn size(width: f64, height: f64, scale: f64) -> Value {
    json!({"width": width, "height": height, "scale": scale})
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn open_answers_the_session_and_its_creation() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let body = service.reply("c1").await;
    let session = body["session"].as_str().expect("the reply names a session");
    assert!(
        !session.is_empty(),
        "the session identifier is empty: {body}"
    );
    assert_eq!(
        body["creation"], "k1",
        "the reply names another creation: {body}"
    );
    assert!(body.get("error").is_none(), "the open was refused: {body}");
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_repeated_open_answers_the_same_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let first = service.reply("c1").await;
    let session = first["session"]
        .as_str()
        .expect("the first open names a session")
        .to_string();
    service
        .send(
            "o1",
            "c2",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let second = service.reply("c2").await;
    assert_eq!(
        first, second,
        "a repeated open of the same creation answers another reply"
    );
    assert_eq!(
        second["session"],
        session.as_str(),
        "the repeated open names another session"
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn resize_answers_the_size_of_the_request() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let session = service.reply("c1").await["session"].clone();
    service
        .send(
            "o1",
            "c2",
            json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
        )
        .await;
    let body = service.reply("c2").await;
    assert_eq!(
        body["session"], session,
        "the reply names another session: {body}"
    );
    assert_eq!(
        body["size"],
        size(600.0, 300.0, 2.0),
        "the reply does not echo the size: {body}"
    );
}

#[tokio::test]
async fn resize_refuses_an_unknown_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            json!({"operation": "resize", "session": "missing", "size": size(600.0, 300.0, 2.0)}),
        )
        .await;
    assert_eq!(
        service.reply("c1").await["error"],
        "session missing is not open"
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn resize_refuses_a_session_of_another_owner() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let session = service.reply("c1").await["session"].clone();
    let session = session
        .as_str()
        .expect("the session is a string")
        .to_string();
    service
        .send(
            "o2",
            "c2",
            json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
        )
        .await;
    assert_eq!(
        service.reply("c2").await["error"],
        format!("surface o2 does not own session {session}")
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn end_answers_ended_and_a_repeated_end_answers_the_same() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let session = service.reply("c1").await["session"].clone();
    service
        .send("o1", "c2", json!({"operation": "end", "session": session}))
        .await;
    assert_eq!(
        service.reply("c2").await,
        json!({"session": session, "ended": true})
    );
    service
        .send("o1", "c3", json!({"operation": "end", "session": session}))
        .await;
    assert_eq!(
        service.reply("c3").await,
        json!({"session": session, "ended": true})
    );
    service
        .send(
            "o1",
            "c4",
            json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
        )
        .await;
    let session = session
        .as_str()
        .expect("the session is a string")
        .to_string();
    assert_eq!(
        service.reply("c4").await["error"],
        format!("session {session} is not open")
    );
}

#[tokio::test]
async fn open_refuses_a_size_with_no_whole_cell() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(1.0, 1.0, 1.0), cat_params()),
        )
        .await;
    assert_eq!(
        service.reply("c1").await["error"],
        "size is smaller than one cell"
    );
}

#[tokio::test]
async fn open_refuses_a_size_that_is_not_positive() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 0.0), cat_params()),
        )
        .await;
    assert_eq!(
        service.reply("c1").await["error"],
        "size width, height and scale must be positive numbers"
    );
}

#[tokio::test]
async fn open_refuses_a_program_that_is_not_found() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body(
                "k1",
                size(400.0, 200.0, 2.0),
                json!({"program": "/no/such/program-owned-session"}),
            ),
        )
        .await;
    let error = service.reply("c1").await["error"]
        .as_str()
        .expect("the refusal is a text")
        .to_string();
    assert!(
        error.starts_with("open failed:") && error.contains("program not found"),
        "unexpected refusal: {error}"
    );
}

impl Service {
    /// Reads lines until one answers `keep`, and returns it; a line that is not answered within the timeout fails the test.
    async fn line_where(&mut self, what: &str, keep: impl Fn(&Value) -> bool) -> Value {
        loop {
            let line = tokio::time::timeout(REPLY_TIMEOUT, self.lines.next_line())
                .await
                .unwrap_or_else(|_| panic!("no {what} within {REPLY_TIMEOUT:?}"))
                .expect("read a line of the service")
                .expect("the service closed its output");
            let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
            if keep(&value) {
                return value;
            }
        }
    }

    /// Reads the visible rows of the tab surface as text.
    async fn screen_text(&mut self, surface: &str) -> String {
        self.send(surface, "screen", json!({"operation": "screen.read"}))
            .await;
        let line = self
            .line_where("the screen of the surface", |value| {
                value["surface"] == surface
                    && value["body"]["event"] == "screen"
                    && value["body"]["base"] == true
            })
            .await;
        let cols = line["body"]["cols"].as_u64().expect("the screen has cols") as usize;
        let cells = line["body"]["cells"]
            .as_array()
            .expect("the full form has cells");
        cells
            .chunks(cols.max(1))
            .map(|row| {
                row.iter()
                    .filter(|cell| cell["width"].as_u64() != Some(0))
                    .map(|cell| {
                        cell["grapheme"]
                            .as_str()
                            .filter(|text| !text.is_empty())
                            .unwrap_or(" ")
                            .to_string()
                    })
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Ends the view of a surface: the close envelope of core.
    async fn close_surface(&mut self, surface: &str) {
        let line = json!({"surface": surface, "root": "/project", "closed": true});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the close line was not written");
    }

    /// Opens an owned session of `owner` running `params` and returns its session id.
    async fn open_session(&mut self, owner: &str, cid: &str, params: Value) -> String {
        self.send(
            owner,
            cid,
            open_body("k-attach", size(400.0, 200.0, 2.0), params),
        )
        .await;
        let body = self.reply(cid).await;
        body["session"]
            .as_str()
            .expect("the open names a session")
            .to_string()
    }

    /// Asks the `sessions` operation of the connection, a line without `surface`, and returns its answer.
    async fn sessions_answer(&mut self) -> Value {
        let line = json!({"operation": "sessions", "request": "sessions-1", "root": "/project"});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the request line was not written");
        self.line_where("the answer of sessions", |value| {
            value["operation"] == "sessions"
        })
        .await
    }

    /// Attaches `surface` to `session`.
    async fn attach(&mut self, surface: &str, cid: &str, session: &str) -> Value {
        self.send(
            surface,
            cid,
            json!({"operation": "attach", "session": session}),
        )
        .await;
        self.reply(cid).await
    }
}

fn shell_params(script: &str) -> Value {
    json!({"program": "/bin/sh", "args": ["-c", script]})
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn attach_answers_the_session_as_attached() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    let body = service.attach("t1", "a1", &session).await;
    assert_eq!(body, json!({"session": session, "attached": true}));
}

#[tokio::test]
async fn attach_refuses_an_unknown_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let body = service.attach("t1", "a1", "missing").await;
    assert_eq!(body["error"], "session missing is not open");
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn attach_shows_the_output_the_session_had_before_the_attach() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", shell_params("printf READY; exec cat"))
        .await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    let mut screen = String::new();
    for _ in 0..50 {
        screen = service.screen_text("t1").await;
        if screen.contains("READY") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        screen.contains("READY"),
        "the attached surface shows no output: {screen:?}"
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_attached_surface_sends_its_input_to_the_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    service
        .send(
            "t1",
            "p1",
            json!({"operation": "paste", "text": "hello-owned"}),
        )
        .await;
    let paste = service.reply("p1").await;
    assert!(
        paste.get("error").is_none(),
        "the paste was refused: {paste}"
    );
    let mut screen = String::new();
    for _ in 0..50 {
        screen = service.screen_text("t1").await;
        if screen.contains("hello-owned") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        screen.contains("hello-owned"),
        "the input did not reach the session: {screen:?}"
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn ending_the_view_detaches_and_keeps_the_session_open() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    service.close_surface("t1").await;
    service
        .send(
            "o1",
            "c2",
            json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
        )
        .await;
    assert_eq!(service.reply("c2").await["session"], session.as_str());
    let attached = service.attach("t2", "a2", &session).await;
    assert_eq!(
        attached["attached"], true,
        "the attach after the close of t1 was refused: {attached}"
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_second_attach_is_refused_while_a_view_shows_the_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    assert_eq!(
        service.attach("t2", "a2", &session).await["error"],
        format!("session {session} is shown by surface t1")
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_repeated_attach_of_the_shown_session_answers_it_as_attached() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    assert_eq!(
        service.attach("t1", "a2", &session).await,
        json!({"session": session, "attached": true})
    );
}

impl Service {
    /// Reads lines until the process list of `surface` arrives and returns the pid of its foreground program.
    async fn foreground_pid(&mut self, surface: &str) -> u64 {
        let line = self
            .line_where("the process list of the surface", |value| {
                value["surface"] == surface && value["body"]["event"] == "processes"
            })
            .await;
        line["body"]["foreground"]["pid"]
            .as_u64()
            .unwrap_or_else(|| panic!("the process list names no foreground program: {line}"))
    }
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn each_attach_sends_the_process_list_of_the_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    // cat writes no output, so no output of the session sends the list.
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    let first = service.foreground_pid("t1").await;
    // A view that starts again on the kept surface attaches again and holds no list.
    assert_eq!(service.attach("t1", "a2", &session).await["attached"], true);
    assert_eq!(service.foreground_pid("t1").await, first);
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_attach_of_another_session_is_refused_while_the_surface_shows_one() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let first = service.open_session("o1", "c1", cat_params()).await;
    service
        .send(
            "o1",
            "c2",
            open_body("k-other", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let second = service.reply("c2").await["session"]
        .as_str()
        .expect("the second open names a session")
        .to_string();
    assert_ne!(first, second);
    assert_eq!(service.attach("t1", "a1", &first).await["attached"], true);
    assert_eq!(
        service.attach("t1", "a2", &second).await["error"],
        "surface already holds a session"
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn the_end_of_the_shell_ends_the_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", shell_params("printf DONE"))
        .await;
    let mut refusal = String::new();
    for attempt in 0..50 {
        let cid = format!("r{attempt}");
        service
            .send(
                "o1",
                &cid,
                json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
            )
            .await;
        let body = service.reply(&cid).await;
        if let Some(error) = body["error"].as_str() {
            refusal = error.to_string();
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(refusal, format!("session {session} is not open"));
}

/// A request that arrives after the PTY service reaped the child of a session and closed its master and writer, and before the end
/// event of the session reaches the task of the session, finds the session ended: each answer is `session <id> is not open`, and
/// the end event that follows still sends `session.ended`.
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_request_between_the_end_of_the_program_and_its_end_event_finds_the_session_not_open() {
    let held = Arc::new(HeldEnds::default());
    let mut service = start_service_holding_ends("o1", Arc::clone(&held));
    let session = service
        .open_session("o1", "c1", shell_params("printf DONE"))
        .await;
    tokio::time::timeout(REPLY_TIMEOUT, held.reached.notified())
        .await
        .expect("the end of the session did not reach its port");
    let requests = [
        (
            "o1",
            "r1",
            json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
        ),
        (
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "typed"}),
        ),
        (
            "o1",
            "p1",
            json!({"operation": "paste", "session": session, "text": "pasted"}),
        ),
        ("o1", "d1", json!({"operation": "read", "session": session})),
        (
            "t1",
            "a1",
            json!({"operation": "attach", "session": session}),
        ),
    ];
    let mut answers = Vec::new();
    for (surface, cid, body) in requests {
        service.send(surface, cid, body).await;
        answers.push((cid, service.reply(cid).await["error"].clone()));
    }
    let not_open = json!(format!("session {session} is not open"));
    assert_eq!(
        answers,
        ["r1", "i1", "p1", "d1", "a1"].map(|cid| (cid, not_open.clone()))
    );
    held.release.notify_one();
    let event = service
        .line_where("the session.ended event", |value| {
            value["body"]["event"] == "session.ended"
        })
        .await;
    assert_eq!(event["body"]["session"], session.as_str());
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn the_end_of_the_shell_sends_the_session_ended_event_to_the_owner() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", shell_params("printf DONE"))
        .await;
    let event = service
        .line_where("the session.ended event", |value| {
            value["body"]["event"] == "session.ended"
        })
        .await;
    assert_eq!(event["surface"], "o1");
    assert_eq!(event["body"]["session"], session.as_str());
    assert_eq!(event["body"]["reason"], "ended");
}

impl Service {
    /// Reads the screen of an owned session of `owner` and returns the reply body.
    async fn read_session(&mut self, owner: &str, cid: &str, session: &str) -> Value {
        self.send(owner, cid, json!({"operation": "read", "session": session}))
            .await;
        self.reply(cid).await
    }

    /// Reads the owned session until its rows contain `text`, and returns the last reply body.
    async fn read_until(&mut self, owner: &str, session: &str, text: &str) -> Value {
        let mut body = Value::Null;
        for attempt in 0..50 {
            let cid = format!("read{attempt}");
            body = self.read_session(owner, &cid, session).await;
            let shown = body["rows"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row.as_str().is_some_and(|row| row.contains(text)))
            });
            if shown {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        body
    }
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn read_answers_the_rows_and_the_cursor_of_the_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", shell_params("printf READY; exec cat"))
        .await;
    let body = service.read_until("o1", &session, "READY").await;
    let rows = body["rows"].as_array().expect("the reply has rows");
    assert_eq!(rows[0], "READY", "the first row is not the output: {body}");
    assert_eq!(body["cursor"], json!({"row": 0, "column": 5}));
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn read_refuses_a_session_of_another_owner() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    let body = service.read_session("o2", "r1", &session).await;
    assert_eq!(
        body["error"],
        format!("surface o2 does not own session {session}")
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn input_writes_the_text_to_the_session_of_its_owner() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "typed-owned"}),
        )
        .await;
    assert_eq!(service.reply("i1").await, json!({"session": session}));
    let body = service.read_until("o1", &session, "typed-owned").await;
    assert!(
        body["rows"].as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row.as_str().is_some_and(|row| row.contains("typed-owned")))),
        "the input did not reach the session: {body}"
    );
}

// Unix only: the shell of the session is /bin/zsh, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn input_judges_the_line_as_the_input_of_a_surface() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", json!({"shell": "/bin/zsh"}))
        .await;
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "rm -rf /\r"}),
        )
        .await;
    let body = service.reply("i1").await;
    assert_eq!(
        body["error"], "guardRefused",
        "the destructive line was not refused: {body}"
    );
}

impl Service {
    /// Sends `text` as the input of `session` and returns the reply.
    async fn input(&mut self, cid: &str, session: &str, text: &str) -> Value {
        self.send(
            "o1",
            cid,
            json!({"operation": "input", "session": session, "text": text}),
        )
        .await;
        self.reply(cid).await
    }
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_program_that_reads_keys_at_a_main_screen_prompt_accepts_an_arrow_then_a_return() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session(
            "o1",
            "c1",
            shell_params("printf 'TRUST? '; read -r answer; printf 'ANSWER%s' ED; exec cat"),
        )
        .await;
    service.read_until("o1", &session, "TRUST?").await;
    assert_eq!(
        service.input("i1", &session, "\u{1b}[B").await,
        json!({"session": session})
    );
    assert_eq!(
        service.input("i2", &session, "\r").await,
        json!({"session": session})
    );
    let body = service.read_until("o1", &session, "ANSWERED").await;
    assert!(
        body["rows"].as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row.as_str().is_some_and(|row| row.contains("ANSWERED")))),
        "the return did not reach the program: {body}"
    );
}

// Unix only: the shell of the session is /bin/zsh, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_command_that_runs_in_the_shell_accepts_an_arrow_then_a_return() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", json!({"shell": "/bin/zsh"}))
        .await;
    let command = "printf 'RUN%s' NING; read -r answer; printf 'ANSWER%s' ED\r";
    assert_eq!(
        service.input("i1", &session, command).await,
        json!({"session": session})
    );
    service.read_until("o1", &session, "RUNNING").await;
    assert_eq!(
        service.input("i2", &session, "\u{1b}[B").await,
        json!({"session": session})
    );
    assert_eq!(
        service.input("i3", &session, "\r").await,
        json!({"session": session})
    );
    let body = service.read_until("o1", &session, "ANSWERED").await;
    assert!(
        body["rows"].as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row.as_str().is_some_and(|row| row.contains("ANSWERED")))),
        "the return did not reach the program: {body}"
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_attached_surface_of_a_program_sends_an_arrow_then_a_return() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session(
            "o1",
            "c1",
            shell_params("printf 'TRUST? '; read -r answer; printf 'ANSWER%s' ED; exec cat"),
        )
        .await;
    service.read_until("o1", &session, "TRUST?").await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    let keys = |key: &str| {
        json!({"operation": "input", "actions": [{"type": "key", "key": key, "shift": false, "alt": false, "ctrl": false}],
            "preedit": {"text": "", "markedRange": null, "selectedRange": null, "replacementRange": null, "attributed": false}})
    };
    service.send("t1", "k1", keys("Down")).await;
    service.send("t1", "k2", keys("Enter")).await;
    let body = service.read_until("o1", &session, "ANSWERED").await;
    assert!(
        body["rows"].as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row.as_str().is_some_and(|row| row.contains("ANSWERED")))),
        "the return of the attached surface did not reach the program: {body}"
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn paste_writes_the_text_to_the_session_of_its_owner() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    service
        .send(
            "o1",
            "p1",
            json!({"operation": "paste", "session": session, "text": "pasted-owned"}),
        )
        .await;
    assert_eq!(service.reply("p1").await, json!({"session": session}));
    let body = service.read_until("o1", &session, "pasted-owned").await;
    assert!(
        body["rows"].as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row.as_str().is_some_and(|row| row.contains("pasted-owned")))),
        "the paste did not reach the session: {body}"
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn the_program_state_of_an_owned_session_goes_to_its_owner() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let script = "printf '\\033]7501;state=working\\007'; sleep 1; printf '\\033]7501;state=blocked:kind=permission\\007'; sleep 1; printf '\\033]7501;state=blocked:kind=permission\\007'; exec cat";
    let session = service.open_session("o1", "c1", shell_params(script)).await;
    let first = service
        .line_where("the first session.program event", |value| {
            value["body"]["event"] == "session.program"
        })
        .await;
    assert_eq!(first["surface"], "o1");
    assert_eq!(
        first["body"],
        json!({"event": "session.program", "session": session, "state": "working"})
    );
    let second = service
        .line_where("the second session.program event", |value| {
            value["body"]["event"] == "session.program"
        })
        .await;
    assert_eq!(
        second["body"],
        json!({"event": "session.program", "session": session, "state": "blocked"})
    );
    // The repeated blocked report leaves the state unchanged, so no further event arrives during the wait.
    let repeated = tokio::time::timeout(
        Duration::from_secs(2),
        service.line_where("a repeated session.program event", |value| {
            value["body"]["event"] == "session.program"
        }),
    )
    .await;
    assert!(
        repeated.is_err(),
        "a repeated state sent an event: {repeated:?}"
    );
}

/// The owned session reports the program state value of the one rule of its records (core docs/spec/program-state.md#value): a
/// program that fails rests, so its error record gives idle, and records that give no state give null, which the sessions list.
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_owned_session_reports_idle_for_a_failure_and_null_without_a_state() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let script = "printf '\\033]7501;state=working\\007'; sleep 1; printf '\\033]7501;state=error\\007'; sleep 1; printf '\\033]7501;state=clear\\007'; exec cat";
    let session = service.open_session("o1", "c1", shell_params(script)).await;
    let mut states = Vec::new();
    for _ in 0..3 {
        let event = service
            .line_where("a session.program event", |value| {
                value["body"]["event"] == "session.program"
            })
            .await;
        assert_eq!(event["body"]["session"], json!(session), "{event}");
        states.push(event["body"]["state"].clone());
    }
    assert_eq!(states, vec![json!("working"), json!("idle"), Value::Null]);
    let answer = service.sessions("r1").await;
    let listed = answer["sessions"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["session"] == session))
        .unwrap_or_else(|| panic!("the session is not listed: {answer}"));
    assert_eq!(listed["program"], Value::Null, "{answer}");
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn sessions_lists_the_last_program_state_of_an_owned_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let script = "printf '\\033]7501;state=idle\\007'; exec cat";
    let session = service.open_session("o1", "c1", shell_params(script)).await;
    service
        .line_where("the session.program event", |value| {
            value["body"]["event"] == "session.program"
        })
        .await;
    let answer = service.sessions("r1").await;
    let listed = answer["sessions"]
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["session"] == session))
        .unwrap_or_else(|| panic!("the session is not listed: {answer}"));
    assert_eq!(listed["program"], "idle", "{answer}");
}

/// The hexadecimal bytes of the answer `ESC ] 7501 ; ? BEL` to the status query.
const QUERY_ANSWER_HEX: &str = "1b5d373530313b3f07";

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_owned_session_answers_the_status_query_before_the_device_attributes() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    // The program sends the query and the primary device attributes request in one write, as Claude Code does, and reports
    // only when the first bytes that it reads are the answer to the query.
    let script = format!(
        "stty raw -echo; printf '\\033]7501;?\\007\\033[c'; a=$(dd bs=1 count=9 2>/dev/null | od -An -tx1 | tr -d ' \\n'); \
         if [ \"$a\" = {QUERY_ANSWER_HEX} ]; then printf '\\033]7501;state=working\\007'; else printf 'ANSWER %s' \"$a\"; fi; exec cat >/dev/null"
    );
    let session = service
        .open_session("o1", "c1", shell_params(&script))
        .await;
    let event = service
        .line_where("the session.program event", |value| {
            value["body"]["event"] == "session.program"
        })
        .await;
    assert_eq!(
        event["body"],
        json!({"event": "session.program", "session": session, "state": "working"})
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_attached_surface_does_not_answer_the_queries_of_the_replay() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    // The program prints each byte that it reads as hexadecimal, so each answer that it receives is visible on the screen.
    let script = "stty raw -echo; printf '\\033]7501;?\\007'; while :; do b=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n'); printf '%s' \"$b\"; done";
    let session = service.open_session("o1", "c1", shell_params(script)).await;
    let before = service.read_until("o1", &session, QUERY_ANSWER_HEX).await;
    assert!(
        before.to_string().contains(QUERY_ANSWER_HEX),
        "the session answered no query before the attach: {before}"
    );
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = service
        .read_session("o1", "after", &session)
        .await
        .to_string();
    assert_eq!(
        after.matches(QUERY_ANSWER_HEX).count(),
        1,
        "the query was answered again after the attach: {after}"
    );
}

impl Service {
    /// Sends `{operation: "sessions", request}` and returns the answer that names the request.
    async fn sessions(&mut self, request: &str) -> Value {
        let line = json!({"operation": "sessions", "request": request});
        self.to_serve
            .write_all(format!("{line}\n").as_bytes())
            .await
            .expect("the sessions line was not written");
        loop {
            let line = tokio::time::timeout(REPLY_TIMEOUT, self.lines.next_line())
                .await
                .unwrap_or_else(|_| panic!("no sessions answer within {REPLY_TIMEOUT:?}"))
                .expect("read a line of the service")
                .expect("the service closed its output");
            let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
            if value["operation"] == "sessions" && value["request"] == request {
                return value;
            }
        }
    }
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn sessions_lists_each_open_owned_session_with_its_owner_root_creation_size_and_plugin() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let kept = service.reply("c1").await["session"].clone();
    service
        .send(
            "o2",
            "c2",
            open_body("k2", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let ended = service.reply("c2").await["session"].clone();
    service
        .send("o2", "c3", json!({"operation": "end", "session": ended}))
        .await;
    assert_eq!(service.reply("c3").await["ended"], true);
    assert_eq!(
        service.sessions("r1").await,
        json!({"operation": "sessions", "request": "r1", "ok": true, "sessions": [
            {"session": kept, "surface": "o1", "root": "/project", "creation": "k1", "size": size(400.0, 200.0, 2.0), "plugin": "terminal", "program": null, "params": {"program": "/bin/cat"}, "deferred": false, "started": true}
        ]})
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn sessions_lists_the_params_of_each_open_owned_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let object = json!({"program": "/bin/cat", "role": "manager-lead"});
    service
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), object.clone()),
        )
        .await;
    let with_object = service.reply("c1").await["session"].clone();
    service
        .send(
            "o1",
            "c2",
            open_body("k2", size(400.0, 200.0, 2.0), Value::Null),
        )
        .await;
    let with_null = service.reply("c2").await["session"].clone();
    let answer = service.sessions("r1").await;
    let listed = answer["sessions"]
        .as_array()
        .expect("the sessions answer lists an array");
    let params_of = |session: &Value| {
        listed
            .iter()
            .find(|entry| entry["session"] == *session)
            .map(|entry| entry["params"].clone())
    };
    assert_eq!(params_of(&with_object), Some(object));
    assert_eq!(params_of(&with_null), Some(Value::Null));
}

#[tokio::test]
async fn sessions_refuses_a_request_without_an_identifier() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .to_serve
        .write_all(b"{\"operation\":\"sessions\"}\n")
        .await
        .expect("the sessions line was not written");
    let line = tokio::time::timeout(REPLY_TIMEOUT, service.lines.next_line())
        .await
        .expect("no answer to the sessions line")
        .expect("read a line of the service")
        .expect("the service closed its output");
    let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
    assert_eq!(
        value,
        json!({"error": "invalidParams", "reason": "the owner request has no request id"})
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn two_service_processes_name_their_first_sessions_differently() {
    // Each registry is the state of one service process, so a session of a later process never takes the identifier of a
    // session of an earlier one that a stored layout may still name.
    let mut first = start_service(PersistentRegistry::new(), "o1");
    let mut second = start_service(PersistentRegistry::new(), "o1");
    first
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    second
        .send(
            "o1",
            "c1",
            open_body("k1", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let a = first.reply("c1").await["session"].clone();
    let b = second.reply("c1").await["session"].clone();
    assert!(
        a.is_string() && b.is_string(),
        "an open named no session: {a} {b}"
    );
    assert_ne!(a, b, "two service processes named the same session");
}

#[tokio::test]
async fn open_refuses_a_body_without_a_plugin() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    for (cid, plugin) in [
        ("c1", None),
        ("c2", Some(json!(""))),
        ("c3", Some(json!(7))),
    ] {
        let mut body = open_body("k1", size(400.0, 200.0, 2.0), cat_params());
        match plugin {
            Some(plugin) => body["plugin"] = plugin,
            None => {
                body.as_object_mut()
                    .expect("the open body is an object")
                    .remove("plugin");
            }
        }
        service.send("o1", cid, body).await;
        assert_eq!(
            service.reply(cid).await,
            json!({"error": "open session requires a non-empty plugin"}),
            "the open {cid} was not refused"
        );
    }
    assert_eq!(service.sessions("r1").await["sessions"], json!([]));
}

/// A program that prints the numbered lines 1 to 80 and then waits on its terminal input.
fn numbered_params() -> Value {
    shell_params("i=1; while [ $i -le 80 ]; do echo line$i; i=$((i+1)); done; exec cat")
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn read_with_from_and_count_answers_the_retained_rows() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", numbered_params()).await;
    service.read_until("o1", &session, "line80").await;
    service
        .send(
            "o1",
            "r1",
            json!({"operation": "read", "session": session, "from": 0, "count": 3}),
        )
        .await;
    assert_eq!(
        service.reply("r1").await,
        json!({"from": 0, "count": 3, "rows": ["line1", "line2", "line3"]})
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn read_refuses_an_invalid_range_with_an_explicit_error() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", numbered_params()).await;
    service.read_until("o1", &session, "line80").await;
    let range = "read requires an integer from and a count from 1 to 200";
    for (cid, members, error) in [
        (
            "r1",
            json!({"count": 2}),
            "read count requires from".to_string(),
        ),
        ("r2", json!({"from": 0}), range.to_string()),
        ("r3", json!({"from": 0, "count": 0}), range.to_string()),
        ("r4", json!({"from": 0, "count": 201}), range.to_string()),
        ("r5", json!({"from": -1, "count": 2}), range.to_string()),
    ] {
        let mut body = json!({"operation": "read", "session": session});
        for (key, value) in members.as_object().expect("the members are an object") {
            body[key] = value.clone();
        }
        service.send("o1", cid, body).await;
        assert_eq!(
            service.reply(cid).await,
            json!({"error": error}),
            "the read {cid} was not refused"
        );
    }
    service
        .send(
            "o1",
            "r6",
            json!({"operation": "read", "session": session, "from": 100000, "count": 2}),
        )
        .await;
    let body = service.reply("r6").await;
    let error = body["error"]
        .as_str()
        .unwrap_or_else(|| panic!("a range outside the rows was answered: {body}"));
    assert!(error.contains("outside"), "unexpected refusal: {error}");
    assert!(body.get("rows").is_none(), "a refusal carries rows: {body}");
}

/// A program that prints, at each line of its input, the columns of its terminal and a row of that many `x`.
fn width_params() -> Value {
    shell_params(
        "while read line; do cols=$(stty size | cut -d' ' -f2); echo cols$cols; i=0; row=; while [ $i -lt $cols ]; do row=${row}x; i=$((i+1)); done; echo $row; done",
    )
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_session_resized_through_a_surface_of_another_font_reads_the_rows_that_its_program_drew()
{
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", width_params()).await;
    // The surface draws an image with a font smaller than the default font, so its grid holds more columns than the grid of
    // the default font for the same size.
    service
        .send("t1", "g1", json!({"image": {"configure": {"name": "view", "generation": 1, "raster": 1, "width": 800, "height": 400, "scale": 2.0}}}))
        .await;
    service
        .send(
            "t1",
            "f1",
            json!({"operation": "font", "family": "Menlo", "size": 8}),
        )
        .await;
    let font = service.reply("f1").await;
    assert_eq!(font["event"], "font", "the font was refused: {font}");
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    service
        .send(
            "o1",
            "z1",
            json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
        )
        .await;
    assert_eq!(service.reply("z1").await["session"], session.as_str());
    let mut body = Value::Null;
    let mut drawn = None;
    for attempt in 0..50 {
        service
            .send(
                "o1",
                &format!("i{attempt}"),
                json!({"operation": "input", "session": session, "text": "\r"}),
            )
            .await;
        service.reply(&format!("i{attempt}")).await;
        body = service.read_until("o1", &session, "cols").await;
        let rows: Vec<String> = body["rows"]
            .as_array()
            .expect("the reply has rows")
            .iter()
            .map(|row| row.as_str().expect("a row is a text").to_string())
            .collect();
        // The width of the last report, once the resize reached the program (a report wider than the default grid).
        let last = rows.iter().rposition(|row| row.starts_with("cols"));
        if let Some(index) = last
            && let Ok(cols) = rows[index][4..].parse::<usize>()
            && index + 1 < rows.len()
            && !rows[index + 1].is_empty()
        {
            drawn = Some((
                cols,
                rows[index + 1].clone(),
                rows.get(index + 2).cloned().unwrap_or_default(),
            ));
            if cols > 60 {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (cols, row, next) = drawn.unwrap_or_else(|| panic!("the program drew no width: {body}"));
    assert!(
        cols > 60,
        "the resize did not reach the program at the grid of the surface: {body}"
    );
    assert_eq!(
        row,
        "x".repeat(cols),
        "the session wrapped the row of {cols} columns: {body}"
    );
    assert!(
        !next.starts_with('x'),
        "the session wrapped the row of {cols} columns: {body}"
    );
}

/// A surface that attaches to a session shows the screen that the engine of the session holds before the program writes
/// again, also when the session wrote more output than the session keeps as bytes since the screen was drawn: the program
/// draws a prompt on the alternate screen, writes more than 1 MiB of window titles, which change no cell, and draws END.
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_attached_surface_shows_the_screen_of_the_session_before_new_output() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session(
            "o1",
            "c1",
            shell_params("printf '\\033[?1049h\\033[2J\\033[5;3HPROMPT READY'; i=0; while [ $i -lt 40000 ]; do printf '\\033]0;title of the conversation %s\\007' $i; i=$((i+1)); done; printf '\\033[6;3HEND'; exec sleep 600"),
        )
        .await;
    let body = service.read_until("o1", &session, "PROMPT READY").await;
    assert!(
        body.to_string().contains("PROMPT READY"),
        "the session drew no prompt: {body}"
    );
    // The program draws END after the titles, so the session holds every title once its screen shows END.
    let body = service.read_until("o1", &session, "END").await;
    assert!(
        body.to_string().contains("END"),
        "the program did not finish its titles: {body}"
    );
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    let screen = service.screen_text("t1").await;
    assert!(
        screen.contains("PROMPT READY"),
        "the attached surface shows no rows of the session: {screen:?}"
    );
}

/// A read without a range answers `from`, the absolute line number of its first row, so a ranged read from `from` answers
/// the same rows.
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn read_without_a_range_answers_the_absolute_line_of_its_first_row() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", numbered_params()).await;
    let body = service.read_until("o1", &session, "line80").await;
    let from = body["from"]
        .as_u64()
        .unwrap_or_else(|| panic!("the read names no from: {body}"));
    let rows = body["rows"].as_array().expect("the reply has rows").clone();
    assert!(
        from > 0,
        "the first row of the screen is not below the history: {body}"
    );
    service
        .send(
            "o1",
            "r1",
            json!({"operation": "read", "session": session, "from": from, "count": 3}),
        )
        .await;
    let ranged = service.reply("r1").await;
    assert_eq!(
        ranged["rows"],
        json!(rows[..3]),
        "the rows at from differ: {ranged}"
    );
}

/// Ends the owned session that `surface` shows and waits for the exit event of the surface and the reply of the end.
async fn end_shown(service: &mut Service, surface: &str, session: &str) {
    service
        .send("o1", "e1", json!({"operation": "end", "session": session}))
        .await;
    let (mut answered, mut exited) = (false, false);
    while !(answered && exited) {
        let line = service
            .line_where("the reply of the end or the exit of the surface", |value| {
                value["cids"]
                    .as_array()
                    .is_some_and(|cids| cids.iter().any(|cid| cid == "e1"))
                    || (value["surface"] == surface && value["body"]["event"] == "exit")
            })
            .await;
        if line["body"]["event"] == "exit" {
            exited = true;
        } else {
            assert_eq!(line["body"]["ended"], true);
            answered = true;
        }
    }
}

/// A surface whose owned session ended keeps its actor and the screen of the session (docs/spec/vt-core.md#ended-surface): a
/// read answers that screen, an input is refused as the input of an ended session, the other surfaces of the connection stay,
/// and an attach of another open session shows that session in the same surface.
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_surface_whose_owned_session_ended_keeps_its_screen_and_attaches_another_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let ended = service
        .open_session("o1", "c1", shell_params("printf FIRST; exec cat"))
        .await;
    service
        .send(
            "o1",
            "c2",
            open_body("k-other", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let other = service.reply("c2").await["session"]
        .as_str()
        .expect("the second open names a session")
        .to_string();
    assert_eq!(service.attach("t1", "a1", &ended).await["attached"], true);
    assert_eq!(service.attach("t2", "a2", &other).await["attached"], true);
    let mut screen = String::new();
    for _ in 0..50 {
        screen = service.screen_text("t1").await;
        if screen.contains("FIRST") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(screen.contains("FIRST"), "t1 shows no output: {screen:?}");
    end_shown(&mut service, "t1", &ended).await;

    let screen = service.screen_text("t1").await;
    assert!(
        screen.contains("FIRST"),
        "the surface keeps the screen of its ended session: {screen:?}"
    );
    service
        .send(
            "t1",
            "i1",
            json!({"operation": "input", "actions": [{"type": "insert", "text": "x", "replacementRange": null, "attributed": false}],
                "preedit": {"text": "", "markedRange": null, "selectedRange": null, "replacementRange": null, "attributed": false}}),
        )
        .await;
    let refused = service.reply("i1").await;
    assert_eq!(refused["error"], "sessionEnded", "{refused}");
    assert_eq!(refused["request"]["operation"], "input", "{refused}");
    assert_eq!(
        service.attach("t1", "a3", &ended).await["error"],
        format!("session {ended} is not open"),
        "the ended session is attached no more"
    );
    let screen = service.screen_text("t2").await;
    assert!(screen.lines().count() > 0, "t2 answered no screen");

    service
        .send(
            "o1",
            "c3",
            open_body(
                "k-third",
                size(400.0, 200.0, 2.0),
                shell_params("printf THIRD; exec cat"),
            ),
        )
        .await;
    let third = service.reply("c3").await["session"]
        .as_str()
        .expect("the third open names a session")
        .to_string();
    assert_eq!(service.attach("t1", "a4", &third).await["attached"], true);
    let mut screen = String::new();
    for _ in 0..50 {
        screen = service.screen_text("t1").await;
        if screen.contains("THIRD") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        screen.contains("THIRD") && !screen.contains("FIRST"),
        "the surface shows the new session on a new screen: {screen:?}"
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_session_that_its_owner_ended_sends_no_session_ended_event() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let ended = service.open_session("o1", "c1", cat_params()).await;
    service
        .send("o1", "e1", json!({"operation": "end", "session": ended}))
        .await;
    assert_eq!(service.reply("e1").await["ended"], true);
    // A second session whose program ends by itself sends its session.ended after the end of the first had its effect.
    service
        .send(
            "o1",
            "c2",
            open_body(
                "k-done",
                size(400.0, 200.0, 2.0),
                shell_params("printf DONE"),
            ),
        )
        .await;
    let event = service
        .line_where("a session.ended event", |value| {
            value["body"]["event"] == "session.ended"
        })
        .await;
    assert_ne!(
        event["body"]["session"],
        ended.as_str(),
        "the session that its owner ended sent session.ended: {event}"
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn the_close_of_a_surface_whose_session_ended_answers_closed_without_an_error() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    service
        .send("o1", "e1", json!({"operation": "end", "session": session}))
        .await;
    // The actor of t1 ends after its session; its exit event states that end, before or after the reply of the end.
    let (mut answered, mut exited) = (false, false);
    while !(answered && exited) {
        let line = service
            .line_where("the reply of the end or the exit of t1", |value| {
                value["cids"]
                    .as_array()
                    .is_some_and(|cids| cids.iter().any(|cid| cid == "e1"))
                    || (value["surface"] == "t1" && value["body"]["event"] == "exit")
            })
            .await;
        if line["body"]["event"] == "exit" {
            exited = true;
        } else {
            assert_eq!(line["body"]["ended"], true);
            answered = true;
        }
    }
    service.close_surface("t1").await;
    let closed = service
        .line_where("the closed answer of t1", |value| {
            value["surface"] == "t1" && value["closed"] == true
        })
        .await;
    assert_eq!(closed, json!({"surface": "t1", "closed": true}));
}

// An input of a surface that shows an owned session is recorded with the surface, the terminal session that receives it, the owned
// session and the correlation identifier of the request, and the attach of the surface is recorded with the surface and the sessions,
// so a query names the session that each input of a view reached.
// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn the_attach_and_each_input_of_a_surface_record_the_session_that_they_reach() {
    let folder = tempfile::tempdir().expect("create the folder of the events");
    let policy = folder.path().join("log-policy.json");
    std::fs::write(
        &policy,
        json!({"schema": 1, "classes": {"lifecycle": "debug", "input": "debug", "call": "error", "io": "error", "frame": "error"}}).to_string(),
    )
    .expect("write the policy file");
    let logs = folder.path().join("logs");
    let (mut service, events) =
        start_service_with(PersistentRegistry::new(), "o1", &logs, Some(policy), None);
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    service
        .send(
            "t1",
            "i1",
            json!({"operation": "input", "actions": [{"type": "insert", "text": "x", "replacementRange": null, "attributed": false}],
                "preedit": {"text": "", "markedRange": null, "selectedRange": null, "replacementRange": null, "attributed": false}}),
        )
        .await;
    // The actor handles the requests of a surface in order, so the reply of a repeated attach follows the handling of the input.
    assert_eq!(service.attach("t1", "a2", &session).await["attached"], true);
    events.flush().expect("flush the events");
    let records: Vec<Value> = std::fs::read_dir(&logs)
        .expect("read the folder of the events")
        .flatten()
        .filter(|file| file.path().extension().is_some_and(|extension| extension == "jsonl"))
        .flat_map(|file| {
            std::fs::read_to_string(file.path())
                .expect("read a file of the events")
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).expect("an event line is JSON"))
                .collect::<Vec<_>>()
        })
        .filter(|event| event["event"] == "sidecar.vt.surface_attached" || event["event"] == "sidecar.vt.input_routed")
        .map(|event| json!({"event": event["event"], "surface": event["surface"], "session": event["session"], "cids": event["cids"], "fields": event["fields"]}))
        .collect();
    let attached = records
        .iter()
        .find(|record| record["event"] == "sidecar.vt.surface_attached")
        .expect("the attach was not recorded");
    assert_eq!(attached["surface"], "t1");
    assert_eq!(attached["fields"], json!({"owned": session}));
    let terminal = attached["session"]
        .as_str()
        .expect("the attach names the terminal session")
        .to_string();
    let routed: Vec<&Value> = records
        .iter()
        .filter(|record| record["event"] == "sidecar.vt.input_routed")
        .collect();
    assert_eq!(routed.len(), 1, "{records:?}");
    assert_eq!(routed[0]["surface"], "t1");
    assert_eq!(routed[0]["session"], terminal.as_str());
    assert_eq!(routed[0]["cids"], json!(["i1"]));
    assert_eq!(
        routed[0]["fields"],
        json!({"kind": "input", "owned": session})
    );
}

// The host sets the drawing state of a tab after the session of the tab ended, because the layout and the drawing of a tab are
// facts of the tab (S264): the actor of a surface whose session exited applies a drawing state as it does while the session runs,
// and answers it with no reply (docs/spec/vt-core.md#ended-surface).
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_drawing_state_of_a_surface_whose_session_exited_is_accepted_without_an_error() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", shell_params("read line; exit 0"))
        .await;
    service
        .send(
            "o1",
            "c2",
            open_body("k-other", size(400.0, 200.0, 2.0), cat_params()),
        )
        .await;
    let other = service.reply("c2").await["session"]
        .as_str()
        .expect("the second open names a session")
        .to_string();
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    assert_eq!(service.attach("t2", "a2", &other).await["attached"], true);
    // The program of the session reads one line and exits, so the session ends by itself.
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "x\r"}),
        )
        .await;
    service
        .line_where("the exit of t1", |value| {
            value["surface"] == "t1" && value["body"]["event"] == "exit"
        })
        .await;
    let drawing = json!({"surface": "t1", "root": "/project", "body": {"image": {"drawing": {"name": "view", "generation": 3, "drawing": false, "hidden": true}}}});
    service
        .to_serve
        .write_all(format!("{drawing}\n").as_bytes())
        .await
        .expect("the drawing line was not written");
    // The requests of the connection are handled in order, so every answer of the drawing precedes the reply of a later repeated attach.
    service
        .send("t2", "s1", json!({"operation": "attach", "session": other}))
        .await;
    let mut answers = Vec::new();
    loop {
        let line = tokio::time::timeout(REPLY_TIMEOUT, service.lines.next_line())
            .await
            .expect("no reply of s1")
            .expect("read a line of the service")
            .expect("the service closed its output");
        let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
        if value["cids"]
            .as_array()
            .is_some_and(|cids| cids.iter().any(|cid| cid == "s1"))
        {
            break;
        }
        if value["surface"] == "t1" && value["body"]["event"] != "session.ended" {
            answers.push(value);
        }
    }
    assert_eq!(
        answers,
        Vec::<Value>::new(),
        "the drawing state of the ended surface was answered"
    );
    let screen = service.screen_text("t1").await;
    assert!(
        screen.lines().count() > 0,
        "the ended surface answers its screen"
    );
}

// A surface is created by its first message, and a hidden tab sends its drawing state to a new actor before any configure
// (S264-1): a drawing state for a surface that the connection has never seen creates the surface, is answered with no
// reply, and leaves the other surfaces of the connection unchanged.
// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_drawing_state_of_a_surface_that_was_never_seen_creates_the_surface_without_a_reply() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let other = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(service.attach("t2", "a1", &other).await["attached"], true);
    let drawing = json!({"surface": "t9", "root": "/project", "body": {"image": {"drawing": {"name": "view", "generation": 1, "drawing": false, "hidden": true}}}});
    service
        .to_serve
        .write_all(format!("{drawing}\n").as_bytes())
        .await
        .expect("the drawing line was not written");
    // The requests of the connection are handled in order, so every answer of the drawing precedes the reply of a later repeated attach.
    service
        .send("t2", "a2", json!({"operation": "attach", "session": other}))
        .await;
    let mut answers = Vec::new();
    let reply = loop {
        let line = tokio::time::timeout(REPLY_TIMEOUT, service.lines.next_line())
            .await
            .expect("no reply of a2")
            .expect("read a line of the service")
            .expect("the service closed its output");
        let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
        if value["cids"]
            .as_array()
            .is_some_and(|cids| cids.iter().any(|cid| cid == "a2"))
        {
            break value;
        }
        if value["surface"] == "t9" {
            answers.push(value);
        }
    };
    assert_eq!(
        answers,
        Vec::<Value>::new(),
        "the drawing state of the new surface was answered"
    );
    assert_eq!(
        reply["body"]["attached"], true,
        "the other surface changed: {reply}"
    );
}

/// The body of a deferred owned open with `env` (core docs/spec/persistent-services.md#owned-session-messages).
fn deferred_body(creation: &str, params: Value, env: Value) -> Value {
    let mut body = open_body(creation, size(400.0, 200.0, 2.0), params);
    body["deferred"] = json!(true);
    body["env"] = env;
    body
}

/// A deferred open names a session and starts no process: the session is listed as deferred and not started, its read,
/// input, paste and attach are refused until its start, and the start runs the program with the variables of the open.
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_deferred_session_starts_its_program_with_the_env_of_its_open_at_its_start() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            deferred_body(
                "k1",
                shell_params("printf \"<$SOUL_TOKEN>\"; exec cat"),
                json!([{"name": "SOUL_TOKEN", "value": "kept-in-memory"}]),
            ),
        )
        .await;
    let opened = service.reply("c1").await;
    let session = opened["session"]
        .as_str()
        .unwrap_or_else(|| panic!("the deferred open names no session: {opened}"))
        .to_string();
    let listed = service.sessions("r1").await;
    let entry = listed["sessions"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|entry| entry["session"] == session.as_str())
        })
        .unwrap_or_else(|| panic!("the deferred session is not listed: {listed}"))
        .clone();
    assert_eq!(
        (entry["deferred"].clone(), entry["started"].clone()),
        (json!(true), json!(false)),
        "{entry}"
    );
    let not_started = json!({"error": format!("session {session} is not started")});
    assert_eq!(
        service.read_session("o1", "r2", &session).await,
        not_started
    );
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "x"}),
        )
        .await;
    assert_eq!(service.reply("i1").await, not_started);
    service
        .send(
            "o1",
            "p1",
            json!({"operation": "paste", "session": session, "text": "x"}),
        )
        .await;
    assert_eq!(service.reply("p1").await, not_started);
    assert_eq!(service.attach("t1", "a1", &session).await, not_started);

    service
        .send(
            "o2",
            "s0",
            json!({"operation": "start", "session": session}),
        )
        .await;
    assert_eq!(
        service.reply("s0").await,
        json!({"error": format!("surface o2 does not own session {session}")})
    );
    service
        .send(
            "o1",
            "s1",
            json!({"operation": "start", "session": session}),
        )
        .await;
    assert_eq!(service.reply("s1").await, json!({"session": session}));
    let read = service.read_until("o1", &session, "<kept-in-memory>").await;
    assert!(
        read.to_string().contains("<kept-in-memory>"),
        "the program did not receive the variable: {read}"
    );
    service
        .send(
            "o1",
            "s2",
            json!({"operation": "start", "session": session}),
        )
        .await;
    assert_eq!(
        service.reply("s2").await,
        json!({"error": "session already started"})
    );
    let listed = service.sessions("r3").await;
    let entry = listed["sessions"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|entry| entry["session"] == session.as_str())
        })
        .unwrap_or_else(|| panic!("the started session is not listed: {listed}"))
        .clone();
    assert_eq!(
        (entry["deferred"].clone(), entry["started"].clone()),
        (json!(true), json!(true)),
        "{entry}"
    );
}

/// A start of a session that its open did not defer is refused, and an end before the start ends the session without a process.
// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn start_refuses_a_session_that_was_not_deferred_and_end_discards_an_unstarted_one() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let running = service.open_session("o1", "c1", cat_params()).await;
    service
        .send(
            "o1",
            "s1",
            json!({"operation": "start", "session": running}),
        )
        .await;
    assert_eq!(
        service.reply("s1").await,
        json!({"error": "session is not deferred"})
    );
    service
        .send(
            "o1",
            "s2",
            json!({"operation": "start", "session": "owned-missing"}),
        )
        .await;
    assert_eq!(
        service.reply("s2").await,
        json!({"error": "session owned-missing is not open"})
    );
    service
        .send("o1", "c2", deferred_body("k2", cat_params(), json!([])))
        .await;
    let deferred = service.reply("c2").await["session"]
        .as_str()
        .expect("the deferred open names a session")
        .to_string();
    service
        .send("o1", "e1", json!({"operation": "end", "session": deferred}))
        .await;
    assert_eq!(
        service.reply("e1").await,
        json!({"session": deferred, "ended": true})
    );
    service
        .send(
            "o1",
            "s3",
            json!({"operation": "start", "session": deferred}),
        )
        .await;
    assert_eq!(
        service.reply("s3").await,
        json!({"error": format!("session {deferred} is not open")})
    );
    let listed = service.sessions("r1").await;
    assert!(
        !listed.to_string().contains(&deferred),
        "the ended deferred session is listed: {listed}"
    );
}

/// The env of an owned open is checked before any session opens; a refusal names the index and the member, never the value.
#[tokio::test]
async fn an_owned_open_refuses_an_invalid_env_without_naming_its_value() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    for (index, (env, error)) in [
        (
            json!("SECRET=1"),
            "open env must be an array of {name, value} objects",
        ),
        (
            json!([{"name": "A"}]),
            "open env[0] must be an object with the text members name and value",
        ),
        (
            json!([{"name": "A=B", "value": "secret-value"}]),
            "open env[0].name must be a non-empty text without '=' or NUL",
        ),
        (
            json!([{"name": "A", "value": "secret\u{0}value"}]),
            "open env[0].value must not contain NUL",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let cid = format!("c{index}");
        service
            .send(
                "o1",
                &cid,
                deferred_body(&format!("k{index}"), cat_params(), env),
            )
            .await;
        let reply = service.reply(&cid).await;
        assert_eq!(reply, json!({"error": error}), "env case {index}");
        assert!(!reply.to_string().contains("secret"), "{reply}");
    }
    assert_eq!(
        service.sessions("r1").await["sessions"],
        json!([]),
        "a refused open opened a session"
    );
}

/// A deferred session that started and whose program ended leaves the tab that shows it with the last screen of the session
/// (docs/spec/vt-core.md#ended-surface).
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_tab_of_a_started_deferred_session_keeps_its_last_screen_after_the_end() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    service
        .send(
            "o1",
            "c1",
            deferred_body(
                "k1",
                shell_params("printf \"$SOUL_MARK\"; read line"),
                json!([{"name": "SOUL_MARK", "value": "SOUL-SCREEN"}]),
            ),
        )
        .await;
    let session = service.reply("c1").await["session"]
        .as_str()
        .expect("the deferred open names a session")
        .to_string();
    service
        .send(
            "o1",
            "s1",
            json!({"operation": "start", "session": session}),
        )
        .await;
    assert_eq!(service.reply("s1").await, json!({"session": session}));
    service.read_until("o1", &session, "SOUL-SCREEN").await;
    assert_eq!(service.attach("t1", "a1", &session).await["attached"], true);
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "\r"}),
        )
        .await;
    service
        .line_where("the exit of t1", |value| {
            value["surface"] == "t1" && value["body"]["event"] == "exit"
        })
        .await;
    let screen = service.screen_text("t1").await;
    assert!(
        screen.contains("SOUL-SCREEN"),
        "the tab keeps the last screen of the ended session: {screen:?}"
    );
}

/// The sidecar keeps the env of an open in its memory and writes no value of it to a record, also when the policy stores every
/// class (core docs/spec/persistent-services.md#owned-session-messages).
// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn no_record_holds_a_value_of_the_env_of_an_open() {
    let folder = tempfile::tempdir().expect("create the folder of the events");
    let policy = folder.path().join("log-policy.json");
    std::fs::write(
        &policy,
        json!({"schema": 1, "classes": {"lifecycle": "debug", "input": "debug", "call": "debug", "io": "debug", "frame": "debug"}}).to_string(),
    )
    .expect("write the policy file");
    let logs = folder.path().join("logs");
    let (mut service, events) =
        start_service_with(PersistentRegistry::new(), "o1", &logs, Some(policy), None);
    let env = json!([{"name": "SOUL_TOKEN", "value": "value-that-stays-in-memory"}]);
    service
        .send("o1", "c1", deferred_body("k1", cat_params(), env.clone()))
        .await;
    let session = service.reply("c1").await["session"]
        .as_str()
        .expect("the deferred open names a session")
        .to_string();
    service
        .send(
            "o1",
            "s1",
            json!({"operation": "start", "session": session}),
        )
        .await;
    assert_eq!(service.reply("s1").await, json!({"session": session}));
    let mut open = json!({"operation": "open", "program": "/bin/cat", "env": env});
    open["image"] = json!(null);
    service.send("t1", "o2", open).await;
    service
        .send(
            "t1",
            "w1",
            json!({"operation": "screen.watch", "enabled": true}),
        )
        .await;
    service.reply("w1").await;
    events.flush().expect("flush the events");
    let mut records = 0;
    for file in std::fs::read_dir(&logs)
        .expect("read the folder of the events")
        .flatten()
    {
        let text = std::fs::read_to_string(file.path()).expect("read a file of the events");
        records += text.lines().count();
        assert!(
            !text.contains("value-that-stays-in-memory"),
            "a record holds the value of the env: {}",
            file.path().display()
        );
    }
    assert!(records > 0, "the policy stored no record");
}

/// The `env` of the owner adds variables to a deferred session before its start: a variable of the same name replaces the one of
/// the open, the start gives the process every variable, an `env` after the start is refused, and no reply and no record holds a
/// value (docs/spec/vt-core.md#owned-session-operations).
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn the_env_of_the_owner_reaches_the_process_of_a_deferred_session_at_its_start() {
    let folder = tempfile::tempdir().expect("create the folder of the events");
    let policy = folder.path().join("log-policy.json");
    std::fs::write(
        &policy,
        json!({"schema": 1, "classes": {"lifecycle": "debug", "input": "debug", "call": "debug", "io": "debug", "frame": "debug"}}).to_string(),
    )
    .expect("write the policy file");
    let logs = folder.path().join("logs");
    let (mut service, events) =
        start_service_with(PersistentRegistry::new(), "o1", &logs, Some(policy), None);
    service
        .send(
            "o1",
            "c1",
            deferred_body(
                "k1",
                shell_params("printf \"<$SOUL_TOKEN|$SOUL_KEPT|$SOUL_ADDED>\"; exec cat"),
                json!([{"name": "SOUL_TOKEN", "value": "open-value"}, {"name": "SOUL_KEPT", "value": "kept"}]),
            ),
        )
        .await;
    let session = service.reply("c1").await["session"]
        .as_str()
        .expect("the deferred open names a session")
        .to_string();
    let added = json!([{"name": "SOUL_TOKEN", "value": "secret-of-env"}, {"name": "SOUL_ADDED", "value": "added"}]);
    service
        .send(
            "o2",
            "v0",
            json!({"operation": "env", "session": session, "env": added}),
        )
        .await;
    assert_eq!(
        service.reply("v0").await,
        json!({"error": format!("surface o2 does not own session {session}")})
    );
    service
        .send(
            "o1",
            "v1",
            json!({"operation": "env", "session": session, "env": added}),
        )
        .await;
    assert_eq!(service.reply("v1").await, json!({"session": session}));
    service
        .send(
            "o1",
            "s1",
            json!({"operation": "start", "session": session}),
        )
        .await;
    assert_eq!(service.reply("s1").await, json!({"session": session}));
    let read = service
        .read_until("o1", &session, "<secret-of-env|kept|added>")
        .await;
    assert!(
        read.to_string().contains("<secret-of-env|kept|added>"),
        "the program did not receive the variables of the env: {read}"
    );
    service
        .send(
            "o1",
            "v2",
            json!({"operation": "env", "session": session, "env": added}),
        )
        .await;
    assert_eq!(
        service.reply("v2").await,
        json!({"error": "session already started"})
    );
    events.flush().expect("flush the events");
    let mut requests = 0;
    for file in std::fs::read_dir(&logs)
        .expect("read the folder of the events")
        .flatten()
    {
        let text = std::fs::read_to_string(file.path()).expect("read a file of the events");
        requests += text
            .lines()
            .filter(|line| line.contains("sidecar.vt.request") && line.contains("\"env\""))
            .count();
        assert!(
            !text.contains("secret-of-env"),
            "a record holds a value of the env: {}",
            file.path().display()
        );
    }
    assert!(requests > 0, "the policy stored no request of the env");
}

/// An `env` of another form is refused before its session, and then a session that is not open or was not deferred, in the order
/// of core; no refusal names a value (docs/spec/vt-core.md#owned-session-operations).
// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_env_is_refused_in_the_order_of_core_without_naming_a_value() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let running = service.open_session("o1", "c1", cat_params()).await;
    let form = "env env must be a non-empty array of {name, value} objects";
    let valid = json!([{"name": "A", "value": "secret-value"}]);
    for (index, (session, env, error)) in [
        ("owned-missing", None, form.to_string()),
        ("owned-missing", Some(json!("A=secret")), form.to_string()),
        ("owned-missing", Some(json!([])), form.to_string()),
        ("owned-missing", Some(json!(["secret"])), form.to_string()),
        (
            "owned-missing",
            Some(json!([{"name": "A"}])),
            "env env[0] must be an object with the text members name and value".to_string(),
        ),
        (
            "owned-missing",
            Some(json!([{"name": "A=B", "value": "secret-value"}])),
            "env env[0].name must be a non-empty text without '=' or NUL".to_string(),
        ),
        (
            "owned-missing",
            Some(json!([{"name": "A", "value": "secret\u{0}value"}])),
            "env env[0].value must not contain NUL".to_string(),
        ),
        (
            "owned-missing",
            Some(valid.clone()),
            "session owned-missing is not open".to_string(),
        ),
        (
            running.as_str(),
            Some(valid.clone()),
            "session is not deferred".to_string(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut body = json!({"operation": "env", "session": session});
        if let Some(env) = env {
            body["env"] = env;
        }
        let cid = format!("v{index}");
        service.send("o1", &cid, body).await;
        let reply = service.reply(&cid).await;
        assert_eq!(reply, json!({"error": error}), "env case {index}");
        assert!(!reply.to_string().contains("secret"), "{reply}");
    }
}

impl Service {
    /// Sends a `watch` of `session` with `enabled` from `owner` and returns the reply body.
    async fn watch(&mut self, owner: &str, cid: &str, session: &str, enabled: Value) -> Value {
        self.send(
            owner,
            cid,
            json!({"operation": "watch", "session": session, "enabled": enabled}),
        )
        .await;
        self.reply(cid).await
    }

    /// Sends one owned-session body and returns its reply body with every line that arrived before it.
    async fn reply_after(&mut self, surface: &str, cid: &str, body: Value) -> (Value, Vec<Value>) {
        self.send(surface, cid, body).await;
        let mut before = Vec::new();
        loop {
            let line = tokio::time::timeout(REPLY_TIMEOUT, self.lines.next_line())
                .await
                .unwrap_or_else(|_| panic!("no reply to {cid} within {REPLY_TIMEOUT:?}"))
                .expect("read a line of the service")
                .expect("the service closed its output");
            let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
            if value["cids"]
                .as_array()
                .is_some_and(|cids| cids.iter().any(|c| c == cid))
            {
                return (value["body"].clone(), before);
            }
            before.push(value);
        }
    }

    /// Reads the owned session until its rows contain `text`, and returns every line that arrived before the read that
    /// showed it. The task of the session sends its events before it answers a later read, so an event of the output that the
    /// read shows is among these lines.
    async fn lines_until_shown(&mut self, owner: &str, session: &str, text: &str) -> Vec<Value> {
        let mut lines = Vec::new();
        for attempt in 0..50 {
            let cid = format!("shown{attempt}");
            let (body, before) = self
                .reply_after(
                    owner,
                    &cid,
                    json!({"operation": "read", "session": session}),
                )
                .await;
            lines.extend(before);
            if body["rows"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row.as_str().is_some_and(|row| row.contains(text)))
            }) {
                return lines;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the session never showed {text}");
    }
}

/// The `session.screen` events of `session` among `lines`.
fn screen_events<'a>(lines: &'a [Value], session: &str) -> Vec<&'a Value> {
    lines
        .iter()
        .filter(|line| {
            line["body"]["event"] == "session.screen" && line["body"]["session"] == session
        })
        .collect()
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn watch_answers_the_session_and_the_value_it_set() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    let expected = json!({"session": session, "watching": true});
    assert_eq!(
        service.watch("o1", "w1", &session, json!(true)).await,
        expected
    );
    // The value that the session already has changes nothing and answers the same reply.
    assert_eq!(
        service.watch("o1", "w2", &session, json!(true)).await,
        expected
    );
    assert_eq!(
        service.watch("o1", "w3", &session, json!(false)).await,
        json!({"session": session, "watching": false})
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn watch_refuses_an_unknown_session_another_owner_and_a_value_that_is_not_boolean() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    assert_eq!(
        service.watch("o1", "w1", "missing", json!(true)).await["error"],
        "session missing is not open"
    );
    assert_eq!(
        service.watch("o2", "w2", &session, json!(true)).await["error"],
        format!("surface o2 does not own session {session}")
    );
    assert_eq!(
        service.watch("o1", "w3", &session, json!("yes")).await["error"],
        "watch requires boolean enabled"
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_watched_session_states_each_output_to_its_owner() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", shell_params("printf READY; exec cat"))
        .await;
    service.lines_until_shown("o1", &session, "READY").await;
    service.watch("o1", "w1", &session, json!(true)).await;
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "watched-output"}),
        )
        .await;
    let lines = service
        .lines_until_shown("o1", &session, "watched-output")
        .await;
    let events = screen_events(&lines, &session);
    assert!(
        !events.is_empty(),
        "the output of a watched session sent no session.screen: {lines:?}"
    );
    assert_eq!(
        events[0],
        &json!({"surface": "o1", "body": {"event": "session.screen", "session": session}})
    );
}

// Unix only: a session runs /bin/cat, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_watched_session_states_the_change_of_its_grid() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service.open_session("o1", "c1", cat_params()).await;
    service.watch("o1", "w1", &session, json!(true)).await;
    let (reply, _) = service
        .reply_after(
            "o1",
            "r1",
            json!({"operation": "resize", "session": session, "size": size(600.0, 300.0, 2.0)}),
        )
        .await;
    assert!(reply.get("error").is_none(), "the resize failed: {reply}");
    let event = service
        .line_where("the session.screen of the resize", |value| {
            value["body"]["event"] == "session.screen"
        })
        .await;
    assert_eq!(
        event,
        json!({"surface": "o1", "body": {"event": "session.screen", "session": session}})
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn a_session_without_a_watch_states_nothing() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session("o1", "c1", shell_params("printf READY; exec cat"))
        .await;
    let mut lines = service.lines_until_shown("o1", &session, "READY").await;
    service.watch("o1", "w1", &session, json!(true)).await;
    service.watch("o1", "w2", &session, json!(false)).await;
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "released-output"}),
        )
        .await;
    lines.extend(
        service
            .lines_until_shown("o1", &session, "released-output")
            .await,
    );
    assert_eq!(
        screen_events(&lines, &session),
        Vec::<&Value>::new(),
        "a session without a watch sent session.screen"
    );
}

// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn the_end_of_the_connection_releases_the_watch() {
    let registry = PersistentRegistry::new();
    let mut first = start_service(Arc::clone(&registry), "o1");
    let session = first
        .open_session("o1", "c1", shell_params("printf READY; exec cat"))
        .await;
    first.lines_until_shown("o1", &session, "READY").await;
    first.watch("o1", "w1", &session, json!(true)).await;
    let Service {
        to_serve, _task, ..
    } = first;
    drop(to_serve);
    tokio::time::timeout(REPLY_TIMEOUT, _task)
        .await
        .expect("the first connection did not end")
        .expect("the first connection task panicked")
        .expect("the first connection failed");
    let mut second = start_service(registry, "o1");
    second
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "after-reconnect"}),
        )
        .await;
    let lines = second
        .lines_until_shown("o1", &session, "after-reconnect")
        .await;
    assert_eq!(
        screen_events(&lines, &session),
        Vec::<&Value>::new(),
        "the watch of the ended connection sent session.screen on the new connection"
    );
}

// A surface that attaches to an owned session after the session reported its program state reads the records of that session
// (core docs/spec/terminal-state.md#program-status): the replay of the screen carries no OSC 7501 record, so the read of the
// surface answers the records of the session, not the records that the surface has seen since its attach (F1171).
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_attached_surface_reads_the_program_status_of_its_own_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let working = service
        .open_session(
            "o1",
            "c1",
            shell_params("printf '\\033]7501;state=working\\007'; exec cat"),
        )
        .await;
    // A second open with the creation of the first answers the first session, so the second session has its own creation.
    service
        .send(
            "o1",
            "c2",
            open_body(
                "k-blocked",
                size(400.0, 200.0, 2.0),
                shell_params("printf '\\033]7501;state=blocked:kind=permission\\007'; exec cat"),
            ),
        )
        .await;
    let blocked = service.reply("c2").await["session"]
        .as_str()
        .expect("the open names a session")
        .to_string();
    // The `sessions` answer lists the program state that each session holds, so the test waits until both sessions hold theirs.
    for (session, state) in [(&working, "working"), (&blocked, "blocked")] {
        let mut held = Value::Null;
        for _ in 0..50 {
            held = service.sessions_answer().await;
            let entry = held["sessions"].as_array().and_then(|list| {
                list.iter()
                    .find(|entry| entry["session"] == session.as_str())
            });
            if entry.is_some_and(|entry| entry["program"] == state) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            held["sessions"].as_array().is_some_and(|list| list
                .iter()
                .any(|entry| entry["session"] == session.as_str() && entry["program"] == state)),
            "the session {session} did not hold the program state {state}: {held}"
        );
    }
    let attached = service.attach("t1", "a1", &working).await;
    assert_eq!(
        attached["attached"], true,
        "the first attach was refused: {attached}"
    );
    let attached = service.attach("t2", "a2", &blocked).await;
    assert_eq!(
        attached["attached"], true,
        "the second attach was refused: {attached}"
    );
    for (surface, cid, state) in [("t1", "p1", "working"), ("t2", "p2", "blocked")] {
        service
            .send(surface, cid, json!({"operation": "program.status.read"}))
            .await;
        let read = service.reply(cid).await;
        assert_eq!(read["event"], "program.status.current", "{surface}: {read}");
        assert_eq!(
            read["records"][0]["state"], state,
            "{surface} does not show the records of its session: {read}"
        );
    }
}

// An attached surface receives the `program.status` events of the session that it shows, and only those: each program state that
// the session reports after the attach reaches the surface of that session (core docs/spec/terminal-state.md#program-status, F1171).
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn an_attached_surface_gets_the_program_status_events_of_its_own_session() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let working = service
        .open_session(
            "o1",
            "c1",
            shell_params("sleep 1; printf '\\033]7501;state=working\\007'; exec cat"),
        )
        .await;
    service
        .send(
            "o1",
            "c2",
            open_body(
                "k-blocked",
                size(400.0, 200.0, 2.0),
                shell_params(
                    "sleep 1; printf '\\033]7501;state=blocked:kind=permission\\007'; exec cat",
                ),
            ),
        )
        .await;
    let blocked = service.reply("c2").await["session"]
        .as_str()
        .expect("the open names a session")
        .to_string();
    let attached = service.attach("t1", "a1", &working).await;
    assert_eq!(
        attached["attached"], true,
        "the first attach was refused: {attached}"
    );
    let attached = service.attach("t2", "a2", &blocked).await;
    assert_eq!(
        attached["attached"], true,
        "the second attach was refused: {attached}"
    );
    // Both sessions report after their attach, so the events of the two surfaces arrive in either order: each surface keeps the
    // first event that it gets.
    let mut first = std::collections::HashMap::new();
    while first.len() < 2 {
        let event = service
            .line_where(
                "the program.status event of each attached surface",
                |value| {
                    matches!(value["surface"].as_str(), Some("t1" | "t2"))
                        && value["body"]["event"] == "program.status"
                },
            )
            .await;
        let surface = event["surface"]
            .as_str()
            .expect("the event names its surface")
            .to_string();
        first.entry(surface).or_insert(event);
    }
    for (surface, state) in [("t1", "working"), ("t2", "blocked")] {
        let event = &first[surface];
        assert_eq!(
            event["body"]["records"][0]["state"], state,
            "{surface} got another session's state: {event}"
        );
    }
}

impl Service {
    /// Reads the owned session after each `session.screen` event of a watched session until its rows contain `text`, and returns
    /// that reply body. The wait is judged by the events of the session: each output that the engine applied sends one, so the
    /// read after the event of the output that shows `text` answers it.
    async fn read_when_shown(&mut self, owner: &str, session: &str, text: &str) -> Value {
        let mut reads = 0;
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .expect("read a line of the service")
                .expect("the service closed its output");
            let value: Value = serde_json::from_str(&line).expect("the service writes JSON lines");
            if value["body"]["event"] != "session.screen" || value["body"]["session"] != session {
                continue;
            }
            reads += 1;
            let cid = format!("shown-read{reads}");
            let (body, _) = self
                .reply_after(
                    owner,
                    &cid,
                    json!({"operation": "read", "session": session}),
                )
                .await;
            if body["rows"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|row| row.as_str().is_some_and(|row| row.contains(text)))
            }) {
                return body;
            }
        }
    }
}

/// A read gives each visible row as its cells as well, in the form of the rows of `screen.rows`, so the owner tells the dim text
/// that a program draws on an empty input line from the text that a person typed (docs/spec/vt-core.md#owned-session-operations).
// Unix only: a session runs a /bin/sh script, which Windows does not have (S331).
#[cfg(unix)]
#[tokio::test]
async fn read_answers_the_cells_of_each_row_with_their_style() {
    let mut service = start_service(PersistentRegistry::new(), "o1");
    let session = service
        .open_session(
            "o1",
            "c1",
            shell_params("read line; printf 'typed\\033[1C\\033[2mhint\\033[0m'; exec cat"),
        )
        .await;
    service.watch("o1", "w1", &session, json!(true)).await;
    service
        .send(
            "o1",
            "i1",
            json!({"operation": "input", "session": session, "text": "go\r"}),
        )
        .await;
    let body = service.read_when_shown("o1", &session, "typed hint").await;
    let rows = body["rows"].as_array().expect("the reply has rows");
    let cells = body["cells"]
        .as_array()
        .unwrap_or_else(|| panic!("the reply has no cells: {body}"));
    assert_eq!(
        cells.len(),
        rows.len(),
        "one row of cells for each row: {body}"
    );
    let row = rows
        .iter()
        .position(|row| row == "typed hint")
        .unwrap_or_else(|| panic!("no row of the output: {body}"));
    let line = cells[row].as_array().expect("a row of cells is an array");
    // The row ends at its last written cell, as a row of `screen.rows` does.
    assert_eq!(line.len(), 10, "the row of cells: {line:?}");
    // The cell that the program moved over is blank and has no character.
    assert!(
        line[5].get("ch").is_none(),
        "a blank cell has a character: {}",
        line[5]
    );
    let text: String = line
        .iter()
        .map(|cell| cell["ch"].as_str().unwrap_or(" "))
        .collect();
    assert_eq!(text, "typed hint");
    for (column, cell) in line.iter().enumerate() {
        assert_eq!(cell["width"], 1, "cell {column}: {cell}");
        assert_eq!(cell["dim"], column >= 6, "cell {column}: {cell}");
        assert_eq!(cell["bold"], false, "cell {column}: {cell}");
    }
}
