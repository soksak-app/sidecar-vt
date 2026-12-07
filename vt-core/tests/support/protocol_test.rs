use super::*;
use tokio::io::BufReader;

fn test_connection(sender: mpsc::Sender<OutputLine>) -> Connection {
    Connection::new(
        sender,
        crate::events::test_support::TestEvents::new().handle(),
    )
}

/// The request lines of a connection that reads `reader`, built as `serve` builds them.
fn request_lines<R: AsyncRead + Unpin>(reader: R) -> FramedRead<PolledReader<R>, LinesCodec> {
    FramedRead::new(
        PolledReader::new(
            reader,
            crate::events::test_support::TestEvents::new().handle(),
        ),
        LinesCodec::new_with_max_length(REQUEST_LINE_LIMIT),
    )
}

/// A message without a root names no root, so it cannot select a session of another project even when two projects hold a surface
/// with the same id (docs/spec/sidecars.md, messages: each request carries the root of its window).
#[tokio::test]
async fn a_root_less_message_never_resolves_to_another_roots_surface() {
    let (first, _first_rx) = mpsc::channel::<Dispatch>(1);
    let (second, _second_rx) = mpsc::channel::<Dispatch>(1);
    let surface_txs = HashMap::from([
        ("a\0tab-1".to_string(), first),
        ("b\0tab-1".to_string(), second),
    ]);
    let key = local_surface_key(None, "tab-1");
    assert!(
        !surface_txs.contains_key(&key),
        "a message without a root resolved to the registered surface {key:?}"
    );
}

#[test]
fn render_metadata_requires_the_diagnostic_feature_and_startup_trace_directory() {
    assert!(!collect_render_metadata(None));
    assert_eq!(
        collect_render_metadata(Some(std::path::Path::new("/tmp/vt-trace"))),
        cfg!(feature = "diagnostics")
    );
}

pub struct ScriptedEngine {
    cols: u16,
    rows: u16,
    content: String,
}

impl ScriptedEngine {
    pub fn new() -> Self {
        Self {
            cols: 80,
            rows: 24,
            content: String::new(),
        }
    }
}

impl Engine for ScriptedEngine {
    fn screen_rows(
        &self,
        _screen: crate::protocol::RowScreen,
        _from: u64,
        _count: u32,
    ) -> Result<Vec<Vec<Cell>>, String> {
        Err("screen.read rows are not served by this test engine".to_string())
    }

    fn primary_retained(&self) -> std::ops::Range<u64> {
        // The test engine serves no rows.
        0..0
    }

    fn set_theme(&mut self, _theme: crate::palette::TerminalTheme) {}

    fn drain_events(&mut self) -> Vec<EngineEvent> {
        Vec::new()
    }

    fn resolve_clipboard(&mut self, _request_id: u64, _text: &str) -> Result<(), String> {
        Ok(())
    }

    fn reject_clipboard(&mut self, _request_id: u64, _reason: &str) -> Result<(), String> {
        Ok(())
    }

    fn selection_start(&mut self, _col: u16, _row: u16) -> Result<(), String> {
        Ok(())
    }
    fn selection_update(&mut self, _col: u16, _row: u16) -> Result<(), String> {
        Ok(())
    }
    fn selection_end(&mut self) -> Result<Option<String>, String> {
        Ok(Some("selected".to_string()))
    }
    fn selection_clear(&mut self) -> bool {
        false
    }
    fn selection_text(&self) -> Option<String> {
        Some("selected".to_string())
    }
    fn scroll_viewport(&mut self, _lines: i32) {}
    fn scroll_to_newest(&mut self) -> bool {
        false
    }

    fn cursor(&self) -> Cursor {
        Cursor {
            col: 0,
            row: 0,
            shape: CursorShape::Block,
            visible: true,
            blinking: false,
            blink_visible: true,
            focused: false,
            preedit: None,
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.cols = cols;
        self.rows = rows;
    }

    fn set_cell_metrics(&mut self, _width: u16, _height: u16) -> Result<(), String> {
        Ok(())
    }

    fn feed(&mut self, bytes: &[u8]) {
        if let Ok(s) = std::str::from_utf8(bytes) {
            self.content.push_str(s);
        }
    }

    fn screen(&mut self) -> Screen {
        let mut lines = Vec::new();
        for line in self.content.lines() {
            let mut row = Vec::new();
            for ch in line.chars() {
                let width = if (ch as u32) > 127 { 2 } else { 1 };
                let cell = Cell {
                    ch: Some(compact_str::CompactString::from(
                        &*ch.encode_utf8(&mut [0; 4]),
                    )),
                    width,
                    ..Default::default()
                };
                row.push(cell);
            }
            lines.push(row);
        }
        Screen {
            cols: self.cols,
            rows: self.rows,
            cursor: Cursor {
                col: 0,
                row: 0,
                shape: CursorShape::Block,
                visible: true,
                blinking: false,
                blink_visible: true,
                focused: false,
                preedit: None,
            },
            scrollback: Default::default(),
            alternate: Default::default(),
            background: "#1e1e1e".to_string(),
            lines,
        }
    }

    fn modes(&self) -> Modes {
        Modes::default()
    }
    fn sync_deadline(&self) -> Option<Instant> {
        None
    }
    fn stop_sync(&mut self) {}
}

use crate::pty::{WriteCompletion, WriteOrigin, write_completed};
#[path = "session_port_test.rs"]
mod session_port;
use session_port::ScriptedSessionPort;

#[test]
fn mouse_drag_motion_uses_the_owner_latched_at_press() {
    assert!(mouse_drag_motion_owned(true, true, true));
    assert!(!mouse_drag_motion_owned(true, false, true));
    assert!(!mouse_drag_motion_owned(false, true, true));
    assert!(!mouse_drag_motion_owned(true, true, false));
}

#[test]
fn native_edit_commands_encode_and_unknown_commands_fail() {
    let key = key_for_native_command("insertNewline:").expect("newline command");
    assert_eq!(encode_keys(&[key], &Modes::default()).unwrap(), b"\r");
    let backspace = key_for_native_command("deleteBackward:").expect("backspace command");
    assert_eq!(
        encode_keys(&[backspace], &Modes::default()).unwrap(),
        b"\x7f"
    );
    let delete = key_for_native_command("deleteForward:").expect("delete command");
    assert_eq!(
        encode_keys(&[delete], &Modes::default()).unwrap(),
        b"\x1b[3~"
    );
    let cancel = key_for_native_command("cancelOperation:").expect("cancel command");
    assert_eq!(encode_keys(&[cancel], &Modes::default()).unwrap(), b"\x1b");
    assert_eq!(
        key_for_native_command("unsupportedNative:").unwrap_err(),
        "unsupported native command selector: unsupportedNative:"
    );
}

#[test]
fn unsupported_ctrl_character_error_identifies_the_received_scalar() {
    let error = encode_keys(
        &[InputKey {
            key: "Char".to_string(),
            text: "ㅕ".to_string(),
            shift: false,
            alt: false,
            ctrl: true,
        }],
        &Modes::default(),
    )
    .unwrap_err();

    assert_eq!(
        error,
        "unknown key: Char with ctrl: Unsupported (text 'ㅕ', U+3155)"
    );
}

#[test]
fn test_base64_decode() {
    assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
    assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
}

#[tokio::test]
async fn previous_client_eof_preserves_new_attachment_output() {
    let (previous_sender, _previous_receiver) = mpsc::channel(4);
    let output = OutputSink::detachable(test_connection(previous_sender));
    let (client, reader) = tokio::io::duplex(64);
    let input = run_input_loop(
        request_lines(reader),
        output.clone(),
        ServeOptions {
            engine_factory: Arc::new(|| Box::new(ScriptedEngine::new())),
            session_port_factory: Arc::new(|| Arc::new(ScriptedSessionPort::new())),
            owner_close: None,
            registry: Some(PersistentRegistry::new()),
            owner: "test-owner".to_string(),
            log: crate::events::test_support::TestEvents::new().handle(),
            detach_requests: Arc::new(ImageDetachRequestLedger::default()),
            submission_observer: None,
        },
    );
    tokio::pin!(input);
    // Advances the previous connection to its read wait, then controls the order of the new
    // attachment and EOF.
    tokio::select! {
        biased;
        result = &mut input => panic!("previous input ended before EOF: {result:?}"),
        _ = std::future::ready(()) => {}
    }
    let (new_sender, mut new_receiver) = mpsc::channel(4);
    output
        .replace_connection(Some(test_connection(new_sender.clone())))
        .await;
    drop(client);
    tokio::time::timeout(Duration::from_secs(2), input)
        .await
        .expect("previous EOF did not complete")
        .expect("previous input failed");
    assert!(
        output
            .connection()
            .await
            .is_some_and(|connection| connection.sender.same_channel(&new_sender)),
        "previous client EOF removed the new attachment output sender"
    );
    output
        .send("new attachment screen".to_string())
        .await
        .expect("new output failed");
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), new_receiver.recv())
            .await
            .expect("new attachment output timed out")
            .map(|line| line.text)
            .as_deref(),
        Some("new attachment screen")
    );
}

#[tokio::test]
async fn a_persistent_sink_detaches_when_its_client_output_closed_and_a_direct_sink_fails() {
    // A session of the persistent service stays alive when its client disconnects. Output sent to a
    // connection whose output side closed first is handled as a detach.
    let (sender, receiver) = mpsc::channel(4);
    let persistent = OutputSink::detachable(test_connection(sender));
    drop(receiver);
    assert!(persistent.send("screen".to_string()).await.is_ok());
    assert!(
        persistent.connection().await.is_none(),
        "the closed client must be detached"
    );
    let (sender, receiver) = mpsc::channel(4);
    let direct = OutputSink::direct(test_connection(sender));
    drop(receiver);
    assert!(
        direct.send("screen".to_string()).await.is_err(),
        "a closed direct output is an error"
    );
}

/// Close handling of a test surface action. For a close command, it answers success and returns
/// true.
fn answer_close(dispatch: Dispatch) -> bool {
    match dispatch.command {
        SurfaceCommand::SessionClose { result } => {
            result.send(Ok(())).expect("the close waits for its answer");
            true
        }
        _ => false,
    }
}

#[tokio::test]
async fn persistent_registry_rejects_stale_owner_and_awaits_actor_close() {
    let registry = PersistentRegistry::new();
    let (tx, mut rx) = mpsc::channel(4);
    let actor = tokio::spawn(async move {
        while let Some(command) = rx.recv().await {
            if answer_close(command) {
                break;
            }
        }
        Ok(())
    });
    let (output_sender, _output_receiver) = mpsc::channel(4);
    registry.entries.lock().await.insert(
        "root\0surface".to_string(),
        PersistentEntry {
            tx,
            output: OutputSink::direct(test_connection(output_sender)),
            actor,
            epoch: 1,
            owner: "client-a".to_string(),
        },
    );
    let (new_sender, _new_receiver) = mpsc::channel(4);
    let attached = registry
        .attach(
            "root\0surface",
            "client-a",
            &OutputSink::direct(test_connection(new_sender)),
        )
        .await
        .unwrap();
    assert!(attached.1 > 1);
    assert!(
        registry
            .attach(
                "root\0surface",
                "client-b",
                &OutputSink::direct(test_connection(mpsc::channel(1).0))
            )
            .await
            .is_err()
    );
    registry.close_owner("client-a").await.unwrap();
    assert!(!registry.contains("root\0surface").await);
}

fn closing_actor() -> (
    mpsc::Sender<Dispatch>,
    tokio::task::JoinHandle<Result<(), String>>,
) {
    let (tx, mut rx) = mpsc::channel(1);
    let actor = tokio::spawn(async move {
        while let Some(command) = rx.recv().await {
            if answer_close(command) {
                break;
            }
        }
        Ok(())
    });
    (tx, actor)
}

#[tokio::test]
async fn persistent_registry_retain_closes_only_the_owners_unlisted_sessions() {
    let registry = PersistentRegistry::new();
    for (key, owner) in [
        ("root\0kept", "client-a"),
        ("root\0orphan", "client-a"),
        ("root\0other", "client-b"),
    ] {
        let (tx, actor) = closing_actor();
        let (output, _events) = mpsc::channel(1);
        registry.entries.lock().await.insert(
            key.to_string(),
            PersistentEntry {
                tx,
                output: OutputSink::direct(test_connection(output)),
                actor,
                epoch: 1,
                owner: owner.to_string(),
            },
        );
    }
    let keep = std::collections::HashSet::from(["root\0kept".to_string()]);
    assert_eq!(registry.retain("client-a", &keep).await, Ok(1));
    assert!(registry.contains("root\0kept").await);
    assert!(!registry.contains("root\0orphan").await);
    assert!(
        registry.contains("root\0other").await,
        "another client's session stays"
    );
}

async fn assert_cleanup_closes_remaining_actors(retain: bool) {
    let registry = PersistentRegistry::new();
    let closed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for key in ["first", "second", "third"] {
        let (tx, mut rx) = mpsc::channel(1);
        let seen = Arc::clone(&closed);
        let actor = tokio::spawn(async move {
            while let Some(command) = rx.recv().await {
                if answer_close(command) {
                    seen.fetch_add(1, Ordering::SeqCst);
                    break;
                }
            }
            Ok(())
        });
        let (output, _events) = mpsc::channel(1);
        registry.entries.lock().await.insert(
            key.to_string(),
            PersistentEntry {
                tx,
                actor,
                output: OutputSink::direct(test_connection(output)),
                epoch: 1,
                owner: "client".to_string(),
            },
        );
    }
    // Leaves the HashMap order unchanged and makes only the actor of the first entry already ended by a panic.
    let (dead_tx, dead_rx) = mpsc::channel(1);
    drop(dead_rx);
    {
        let mut entries = registry.entries.lock().await;
        let entry = entries.values_mut().next().expect("first entry");
        entry.tx = dead_tx;
        entry.actor = tokio::spawn(async { Err("surface task ended: a panic".to_string()) });
    }
    let result = if retain {
        registry
            .retain("client", &std::collections::HashSet::new())
            .await
            .map(|_| ())
    } else {
        registry.close_owner("client").await
    };
    assert!(
        result.is_err(),
        "the dead actor must be reported, retain={retain}"
    );
    assert_eq!(
        closed.load(Ordering::SeqCst),
        2,
        "remaining actors did not receive and finish SessionClose, retain={retain}"
    );
    assert!(
        registry.close_owner("client").await.is_ok(),
        "subsequent cleanup failed"
    );
}

#[tokio::test]
async fn cleanup_reports_each_failed_surface() {
    for retain in [false, true] {
        let registry = PersistentRegistry::new();
        for key in ["failed-a", "failed-b"] {
            let (tx, rx) = mpsc::channel(1);
            drop(rx);
            let (output, _events) = mpsc::channel(1);
            registry.entries.lock().await.insert(
                key.to_string(),
                PersistentEntry {
                    tx,
                    actor: tokio::spawn(async { Err("surface task ended: a panic".to_string()) }),
                    output: OutputSink::direct(test_connection(output)),
                    epoch: 1,
                    owner: "client".to_string(),
                },
            );
        }
        let error = if retain {
            registry
                .retain("client", &std::collections::HashSet::new())
                .await
                .map(|_| ())
        } else {
            registry.close_owner("client").await
        }
        .expect_err("failed actors must be reported");
        for key in ["failed-a", "failed-b"] {
            assert!(error.contains(key), "missing failed surface {key}: {error}");
        }
    }
}

#[tokio::test]
async fn owner_cleanup_closes_remaining_actors_after_an_actor_failure() {
    assert_cleanup_closes_remaining_actors(false).await;
}

#[tokio::test]
async fn retain_closes_remaining_actors_after_an_actor_failure() {
    assert_cleanup_closes_remaining_actors(true).await;
}

#[tokio::test]
async fn persistent_registry_close_owner_keeps_other_client_sessions() {
    let registry = PersistentRegistry::new();
    let (a_tx, mut a_rx) = mpsc::channel(1);
    let a_actor = tokio::spawn(async move {
        while let Some(command) = a_rx.recv().await {
            if answer_close(command) {
                break;
            }
        }
        Ok(())
    });
    let (b_tx, mut b_rx) = mpsc::channel(1);
    let b_actor = tokio::spawn(async move {
        while let Some(command) = b_rx.recv().await {
            if answer_close(command) {
                break;
            }
        }
        Ok(())
    });
    let (a_output, _a_events) = mpsc::channel(1);
    let (b_output, _b_events) = mpsc::channel(1);
    registry.entries.lock().await.insert(
        "root\0a".to_string(),
        PersistentEntry {
            tx: a_tx,
            output: OutputSink::direct(test_connection(a_output)),
            actor: a_actor,
            epoch: 1,
            owner: "client-a".to_string(),
        },
    );
    registry.entries.lock().await.insert(
        "root\0b".to_string(),
        PersistentEntry {
            tx: b_tx,
            output: OutputSink::direct(test_connection(b_output)),
            actor: b_actor,
            epoch: 1,
            owner: "client-b".to_string(),
        },
    );

    registry.close_owner("client-a").await.unwrap();
    assert!(!registry.contains("root\0a").await);
    assert!(registry.contains("root\0b").await);
    registry.close_owner("client-b").await.unwrap();
    assert!(!registry.contains("root\0b").await);
}

// A surface action that does not answer a close does not block the input loop forever. When the
// close limit passes, it is reported as an error. The closed answer is sent after the close ends
// (S20), so the close waits for the action. This test confirms that the wait has a limit.
#[tokio::test(start_paused = true)]
async fn persistent_surface_close_reports_an_actor_that_does_not_answer() {
    let registry = PersistentRegistry::new();
    let (tx, mut rx) = mpsc::channel(1);
    let actor = tokio::spawn(async move {
        while let Some(_command) = rx.recv().await {
            std::future::pending::<()>().await;
        }
        Ok(())
    });
    let (output, _events) = mpsc::channel(1);
    registry.entries.lock().await.insert(
        "root\0surface".to_string(),
        PersistentEntry {
            tx,
            output: OutputSink::direct(test_connection(output)),
            actor,
            epoch: 1,
            owner: "client".to_string(),
        },
    );

    let error = registry
        .close_surface("root\0surface", "client")
        .await
        .expect_err("an actor that does not answer the close must be reported");
    assert_eq!(error, "surface actor close exceeded 2s");
    assert!(!registry.contains("root\0surface").await);
}

#[tokio::test]
async fn a_surface_reopened_after_its_closed_notice_is_not_a_stale_attachment() {
    // A surface that was reopened on the same connection after its window closed and it received
    // the closed notice is a new surface, not a stale attachment.
    let (sender, mut receiver) = mpsc::channel(64);
    let output = OutputSink::direct(test_connection(sender));
    let open = r#"{"surface":"s1","root":"/tmp","body":{"operation":"open","shell":"/bin/sh","image":"view"}}"#;
    let input = format!(
        "{open}\n{}\n{open}\n{}\n",
        r#"{"surface":"s1","root":"/tmp","closed":true}"#,
        r#"{"surface":"s1","root":"/tmp","body":{"image":{"configure":{"name":"view","generation":1,"raster":1,"width":800,"height":384,"scale":1.0}}}}"#,
    );
    run_input_loop(
        request_lines(input.as_bytes()),
        output,
        ServeOptions {
            engine_factory: Arc::new(|| Box::new(ScriptedEngine::new())),
            session_port_factory: Arc::new(|| Arc::new(ScriptedSessionPort::new())),
            owner_close: None,
            registry: Some(PersistentRegistry::new()),
            owner: "test-owner".to_string(),
            log: crate::events::test_support::TestEvents::new().handle(),
            detach_requests: Arc::new(ImageDetachRequestLedger::default()),
            submission_observer: None,
        },
    )
    .await
    .expect("input loop failed");
    let mut replies = Vec::new();
    while let Ok(line) = receiver.try_recv() {
        replies.push(line.text);
    }
    assert!(
        replies
            .iter()
            .all(|line| !line.contains("stale attachment")),
        "the reopened surface was rejected: {replies:?}"
    );
}

/// A request without a root names no project, so it is refused with an error that names its surface, and it opens no session.
#[tokio::test]
async fn a_request_without_a_root_is_refused_with_its_surface() {
    let (sender, mut receiver) = mpsc::channel(64);
    let output = OutputSink::direct(test_connection(sender));
    run_input_loop(
        request_lines(
            (r#"{"surface":"s1","body":{"operation":"open","shell":"/bin/sh","image":"view"}}"#)
                .as_bytes(),
        ),
        output,
        ServeOptions {
            engine_factory: Arc::new(|| Box::new(ScriptedEngine::new())),
            session_port_factory: Arc::new(|| Arc::new(ScriptedSessionPort::new())),
            owner_close: None,
            registry: Some(PersistentRegistry::new()),
            owner: "test-owner".to_string(),
            log: crate::events::test_support::TestEvents::new().handle(),
            detach_requests: Arc::new(ImageDetachRequestLedger::default()),
            submission_observer: None,
        },
    )
    .await
    .expect("input loop failed");
    let mut replies = Vec::new();
    while let Ok(line) = receiver.try_recv() {
        replies.push(line.text);
    }
    assert!(
        replies
            .iter()
            .any(|line| line.contains("message of surface s1 has no root")),
        "the request without a root was not refused: {replies:?}"
    );
    assert!(
        replies
            .iter()
            .all(|line| !line.contains("\"surface\":\"s1\",\"body\":{\"event\"")),
        "the request without a root opened a session: {replies:?}"
    );
}

/// A present empty root is a root of its own: a message of the surface with that root is processed, and is not refused as absent.
#[tokio::test]
async fn a_message_with_an_empty_root_is_processed_as_its_own_root() {
    let (sender, mut receiver) = mpsc::channel(64);
    let output = OutputSink::direct(test_connection(sender));
    run_input_loop(
        request_lines((r#"{"surface":"s2","root":"","closed":true}"#).as_bytes()),
        output,
        ServeOptions {
            engine_factory: Arc::new(|| Box::new(ScriptedEngine::new())),
            session_port_factory: Arc::new(|| Arc::new(ScriptedSessionPort::new())),
            owner_close: None,
            registry: Some(PersistentRegistry::new()),
            owner: "test-owner".to_string(),
            log: crate::events::test_support::TestEvents::new().handle(),
            detach_requests: Arc::new(ImageDetachRequestLedger::default()),
            submission_observer: None,
        },
    )
    .await
    .expect("input loop failed");
    let mut replies = Vec::new();
    while let Ok(line) = receiver.try_recv() {
        replies.push(line.text);
    }
    assert!(
        replies.iter().all(|line| !line.contains("has no root")),
        "a present empty root was refused as absent: {replies:?}"
    );
    assert!(
        replies
            .iter()
            .any(|line| line.contains("\"surface\":\"s2\"") && line.contains("\"closed\":true")),
        "the message with an empty root was not processed: {replies:?}"
    );
}

/// The shell of the tests that open real PTY sessions: the command interpreter on Windows, `/bin/sh` elsewhere.
fn real_shell() -> String {
    if cfg!(windows) {
        std::env::var("ComSpec").expect("ComSpec names the command interpreter")
    } else {
        "/bin/sh".to_string()
    }
}

/// The request line that opens a real PTY session of the shell of the tests for `surface`.
fn real_open(surface: &str) -> String {
    serde_json::json!({
        "surface": surface,
        "root": "/tmp",
        "body": {"operation": "open", "shell": real_shell()},
    })
    .to_string()
}

/// Waits for the answer of the retain `request` among the replies.
async fn retained<R: tokio::io::AsyncBufRead + Unpin>(
    replies: &mut tokio::io::Lines<R>,
    request: &str,
) -> String {
    loop {
        let reply = replies
            .next_line()
            .await
            .unwrap()
            .expect("the connection closed");
        if reply.contains("\"retained\"") && reply.contains(&format!("\"request\":\"{request}\"")) {
            break reply;
        }
    }
}

// After retain closes the surface actions of real PTY sessions on a persistent connection, the
// input loop must still handle the next request at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_after_retain_closes_pty_sessions_is_handled_at_once() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let line = |text: &str| {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(b'\n');
        bytes
    };
    for round in 0..10 {
        let (client, (service_read, service_write)) =
            crate::platform::service_transport::pair().await;
        let pty = Arc::new(crate::pty::PtyService::new(
            crate::events::test_support::TestEvents::new().handle(),
        ));
        let serving = tokio::spawn(serve_with_registry(
            Arc::new(|| Box::new(ScriptedEngine::new()) as Box<dyn Engine>),
            BufReader::new(service_read),
            crate::protocol::SocketOutput(service_write),
            Arc::new(move || {
                Arc::new(LocalSessionPort::new(Arc::clone(&pty))) as Arc<dyn SessionPort>
            }),
            PersistentOwner {
                close: Arc::new(|| Ok(())),
                registry: PersistentRegistry::new(),
                owner: "test-owner".to_string(),
                log: crate::events::test_support::TestEvents::new().handle(),
            },
        ));
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut replies = tokio::io::BufReader::new(client_read).lines();
        for surface in ["s1", "s2"] {
            client_write
                .write_all(&line(&real_open(surface)))
                .await
                .unwrap();
        }
        let retain = |request: &str| {
            line(&format!(
                r#"{{"operation":"retain","request":"{request}","surfaces":[]}}"#
            ))
        };
        // Surface actions process commands in the order they were received, so the close command of
        // retain is processed after open opens the PTY session.
        client_write.write_all(&retain("1")).await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), retained(&mut replies, "1"))
            .await
            .expect("the first retain was not answered");
        client_write.write_all(&retain("2")).await.unwrap();
        let started = std::time::Instant::now();
        let second =
            tokio::time::timeout(Duration::from_secs(2), retained(&mut replies, "2")).await;
        assert!(
            second.is_ok(),
            "round {round}: the request after retain was not handled within 2 s ({:?})",
            started.elapsed()
        );
        // The client ends the connection as a host does, by closing it: the halves of `tokio::io::split` share one
        // stream, which closes when both are dropped, and a named pipe of Windows has no end of writing alone, so a
        // dropped writer alone left the service waiting for input until the end of the round (S332-4).
        drop(client_write);
        drop(replies);
        assert!(
            tokio::time::timeout(Duration::from_secs(5), serving)
                .await
                .is_ok(),
            "round {round}: the service did not end within 5 s of the end of its connection"
        );
    }
}

// Owner close ends the PTY sessions of that owner. A surface action whose session has ended ends by
// itself, so when the session ends before the surface action is closed, that close receives no
// answer (core F98). The close-owner of an open PTY session must answer with success.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn close_owner_closes_open_pty_surfaces_without_error() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
    let line = |text: &str| {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(b'\n');
        bytes
    };
    for round in 0..5 {
        let (client, (service_read, service_write)) =
            crate::platform::service_transport::pair().await;
        let pty = Arc::new(crate::pty::PtyService::new(
            crate::events::test_support::TestEvents::new().handle(),
        ));
        let port_pty = Arc::clone(&pty);
        let close_pty = Arc::clone(&pty);
        let serving = tokio::spawn(serve_with_registry(
            Arc::new(|| Box::new(ScriptedEngine::new()) as Box<dyn Engine>),
            BufReader::new(service_read),
            crate::protocol::SocketOutput(service_write),
            Arc::new(move || {
                Arc::new(LocalSessionPort::new_with_owner(
                    Arc::clone(&port_pty),
                    "test-owner".to_string(),
                )) as Arc<dyn SessionPort>
            }),
            PersistentOwner {
                close: Arc::new(move || close_pty.close_owner("test-owner")),
                registry: PersistentRegistry::new(),
                owner: "test-owner".to_string(),
                log: crate::events::test_support::TestEvents::new().handle(),
            },
        ));
        let (client_read, mut client_write) = tokio::io::split(client);
        let mut replies = tokio::io::BufReader::new(client_read).lines();
        for surface in ["s1", "s2"] {
            client_write
                .write_all(&line(&real_open(surface)))
                .await
                .unwrap();
            // Surface actions process commands in the order they were received, so when the screen
            // answer arrives, open has opened the PTY session.
            client_write
                .write_all(&line(&format!(r#"{{"surface":"{surface}","root":"/tmp","body":{{"operation":"screen.read"}}}}"#)))
                .await
                .unwrap();
        }
        let mut screens = 0;
        while screens < 2 {
            let reply = tokio::time::timeout(Duration::from_secs(5), replies.next_line())
                .await
                .expect("the screen reads were not answered")
                .unwrap()
                .expect("the connection closed");
            if reply.contains("\"event\":\"screen\"") {
                screens += 1;
            }
        }
        assert_eq!(
            pty.session_count(),
            2,
            "round {round}: the PTY sessions are not open"
        );
        client_write
            .write_all(&line(r#"{"operation":"close-owner","request":"1"}"#))
            .await
            .unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let reply = replies
                    .next_line()
                    .await
                    .unwrap()
                    .expect("the connection closed");
                if reply.contains("\"closed-owner\"") {
                    break reply;
                }
            }
        })
        .await
        .expect("close-owner was not answered");
        assert!(
            reply.contains("\"ok\":true"),
            "round {round}: close-owner failed: {reply}"
        );
        assert_eq!(
            pty.session_count(),
            0,
            "round {round}: a PTY session remains"
        );
        // The client ends the connection as a host does, by closing it: the halves of `tokio::io::split` share one
        // stream, which closes when both are dropped, and a named pipe of Windows has no end of writing alone, so a
        // dropped writer alone left the service waiting for input until the end of the round (S332-4).
        drop(client_write);
        drop(replies);
        assert!(
            tokio::time::timeout(Duration::from_secs(5), serving)
                .await
                .is_ok(),
            "round {round}: the service did not end within 5 s of the end of its connection"
        );
    }
}

#[tokio::test]
async fn a_surface_reopened_after_its_close_request_is_not_a_stale_attachment() {
    // A surface that was closed by a close request on a persistent connection and then reopened is
    // a new surface, not a stale attachment. If close leaves the surface channel of the connection,
    // the next configure and open find the action removed from the registry and are rejected, and
    // the screen is not drawn (core G1.4-90-4-2).
    let (sender, mut receiver) = mpsc::channel(64);
    let output = OutputSink::direct(test_connection(sender));
    let open = r#"{"surface":"s1","root":"/tmp","body":{"operation":"open","shell":"/bin/sh","image":"view"}}"#;
    let input = format!(
        "{open}\n{}\n{}\n{open}\n",
        r#"{"surface":"s1","root":"/tmp","body":{"operation":"close"}}"#,
        r#"{"surface":"s1","root":"/tmp","body":{"image":{"configure":{"name":"view","generation":1,"raster":1,"width":800,"height":384,"scale":1.0}}}}"#,
    );
    run_input_loop(
        request_lines(input.as_bytes()),
        output,
        ServeOptions {
            engine_factory: Arc::new(|| Box::new(ScriptedEngine::new())),
            session_port_factory: Arc::new(|| Arc::new(ScriptedSessionPort::new())),
            owner_close: None,
            registry: Some(PersistentRegistry::new()),
            owner: "test-owner".to_string(),
            log: crate::events::test_support::TestEvents::new().handle(),
            detach_requests: Arc::new(ImageDetachRequestLedger::default()),
            submission_observer: None,
        },
    )
    .await
    .expect("input loop failed");
    let mut replies = Vec::new();
    while let Ok(line) = receiver.try_recv() {
        replies.push(line.text);
    }
    assert!(
        replies
            .iter()
            .all(|line| !line.contains("stale attachment")),
        "the reopened surface was rejected: {replies:?}"
    );
}

#[tokio::test]
async fn a_surface_message_after_its_owner_close_is_not_a_stale_attachment() {
    // An owner close ends every session of the owner, as the replacement of a service does. A
    // message of a surface of that owner that arrives after the owner close finds no registry entry;
    // if the owner close leaves the surface channel and the attachment epoch of the connection, the
    // message is refused as a stale attachment, although no other attachment took the surface
    // (core F292-74).
    let (sender, mut receiver) = mpsc::channel(64);
    let output = OutputSink::direct(test_connection(sender));
    let input = format!(
        "{}\n{}\n{}\n",
        r#"{"surface":"s1","root":"/tmp","body":{"operation":"open","shell":"/bin/sh","image":"view"}}"#,
        r#"{"operation":"close-owner","request":"replace-1"}"#,
        r#"{"surface":"s1","root":"/tmp","body":{"image":{"configure":{"name":"view","generation":1,"raster":1,"width":800,"height":384,"scale":1.0}}}}"#,
    );
    run_input_loop(
        request_lines(input.as_bytes()),
        output,
        ServeOptions {
            engine_factory: Arc::new(|| Box::new(ScriptedEngine::new())),
            session_port_factory: Arc::new(|| Arc::new(ScriptedSessionPort::new())),
            owner_close: Some(Arc::new(|| Ok(()))),
            registry: Some(PersistentRegistry::new()),
            owner: "test-owner".to_string(),
            log: crate::events::test_support::TestEvents::new().handle(),
            detach_requests: Arc::new(ImageDetachRequestLedger::default()),
            submission_observer: None,
        },
    )
    .await
    .expect("input loop failed");
    let mut replies = Vec::new();
    while let Ok(line) = receiver.try_recv() {
        replies.push(line.text);
    }
    assert!(
        replies
            .iter()
            .any(|line| line.contains(r#""operation":"closed-owner""#)
                && line.contains(r#""ok":true"#)),
        "the owner close did not succeed: {replies:?}"
    );
    assert!(
        replies
            .iter()
            .all(|line| !line.contains("stale attachment")),
        "a surface message after the owner close was refused as a stale attachment: {replies:?}"
    );
}

/// Opens one surface and sends a closed envelope, then checks that the session of that surface has
/// already closed when the closed answer arrives. The current thread runtime runs the input loop
/// inside this action, so the only path by which a surface action runs before the loop writes the
/// answer is that the loop waits for the close of that action (S20, core F61).
async fn assert_closed_answer_follows_the_session_close(registry: Option<Arc<PersistentRegistry>>) {
    use tokio::io::AsyncWriteExt;
    let port = Arc::new(ScriptedSessionPort::new());
    let calls = Arc::clone(&port.calls);
    let (sender, mut receiver) = mpsc::channel(64);
    let (mut client, reader) = tokio::io::duplex(4096);
    let input = run_input_loop(
        request_lines(reader),
        OutputSink::direct(test_connection(sender)),
        ServeOptions {
            engine_factory: Arc::new(|| Box::new(ScriptedEngine::new())),
            session_port_factory: Arc::new(move || Arc::clone(&port) as Arc<dyn SessionPort>),
            owner_close: None,
            registry,
            owner: "test-owner".to_string(),
            log: crate::events::test_support::TestEvents::new().handle(),
            detach_requests: Arc::new(ImageDetachRequestLedger::default()),
            submission_observer: None,
        },
    );
    tokio::pin!(input);
    client
        .write_all(
            concat!(
                r#"{"surface":"s1","root":"/tmp","body":{"operation":"open","shell":"/bin/sh"}}"#,
                "\n",
                r#"{"surface":"s1","root":"/tmp","closed":true}"#,
                "\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write the requests");
    let answer = loop {
        tokio::select! {
            biased;
            result = &mut input => panic!("the input loop ended before the close answer: {result:?}"),
            line = receiver.recv() => {
                let line = line.expect("the output closed before the close answer").text;
                if line.contains(r#""closed":true"#) {
                    break line;
                }
            }
        }
    };
    let closes = calls.lock().await.closes.clone();
    assert_eq!(
        closes,
        vec!["session-0".to_string()],
        "the close answer {answer} came before the session was closed"
    );
}

#[tokio::test]
async fn a_persistent_close_answer_follows_the_session_close() {
    assert_closed_answer_follows_the_session_close(Some(PersistentRegistry::new())).await;
}

#[tokio::test]
async fn a_close_answer_without_a_registry_follows_the_session_close() {
    assert_closed_answer_follows_the_session_close(None).await;
}
