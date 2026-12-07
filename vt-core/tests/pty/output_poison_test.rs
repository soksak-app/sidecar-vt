use super::*;
use crate::events::test_support::TestEvents;

pub(super) fn poison<T>(field: &Mutex<T>) {
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = field.lock().expect("lock before poisoning");
            panic!("fixture PTY field poison");
        }))
        .is_err()
    );
    assert!(field.is_poisoned());
}

/// The program and the arguments that print `text` without a line end and end: `printf` of `/bin/sh`, or `set /p` of
/// the command interpreter of Windows with no input.
fn printing(text: &str) -> (String, Vec<String>) {
    if cfg!(windows) {
        (
            std::env::var("ComSpec").expect("ComSpec names the command interpreter"),
            vec!["/d".into(), "/c".into(), format!("<nul set /p ={text}")],
        )
    } else {
        (
            "/bin/sh".into(),
            vec!["-c".into(), format!("printf {text}")],
        )
    }
}

pub(super) async fn completed(
    events: &TestEvents,
) -> (
    crate::platform::pty::NativePtyTestLock,
    PtyService,
    Arc<Session>,
    tokio::sync::mpsc::Receiver<DaemonEvent>,
) {
    let lock = crate::platform::pty::native_pty_test_lock();
    let service = PtyService::new(events.handle());
    let (tx, mut rx) = crate::pty::output_channel();
    let (program, arguments) = printing("retained");
    let id = service
        .open(&program, &arguments, None, 80, 24, tx)
        .expect("open retained-output fixture");
    let mut exited = false;
    let mut bytes = Vec::new();
    let arrived = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        // A pseudoconsole of Windows writes its own control sequences around the output of the program, so the output
        // holds the text and may hold more.
        while !exited || !bytes.windows(8).any(|part| part == b"retained") {
            match rx.recv().await.expect("fixture event channel ended") {
                DaemonEvent::Output { data, .. } => bytes.extend(data),
                DaemonEvent::Exit { .. } => exited = true,
                event => panic!("unexpected fixture event: {event:?}"),
            }
        }
    })
    .await;
    // The failure names what arrived, so a session without its end tells itself apart from a session whose end came
    // without the text (S332-3).
    assert!(
        arrived.is_ok(),
        "fixture output and exit did not arrive within 10 s: exited {exited}, output {:?}",
        String::from_utf8_lossy(&bytes)
    );
    let session = service.session(&id).expect("retained session");
    (lock, service, session, rx)
}

pub(super) fn reported_once(events: &TestEvents, session: &Session, field: &str) {
    let lines = events.lines();
    let errors: Vec<_> = lines
        .iter()
        .filter(|line| {
            line["event"] == "sidecar.vt.record.error"
                && line["fields"]["where"] == format!("pty {field}")
        })
        .collect();
    assert_eq!(errors.len(), 1, "one field recovery: {lines:?}");
    assert_eq!(
        lines.iter().filter(|line| line["level"] == "error").count(),
        1,
        "unexpected fixture error: {lines:?}"
    );
    assert_eq!(errors[0]["session"], session.id);
    assert_eq!(
        errors[0]["fields"]["text"],
        "lock was poisoned; field value retained"
    );
}
