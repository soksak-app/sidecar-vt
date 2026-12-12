//! Checks that a persistent service leaves no socket folder when it ends, and that the next service removes the socket folder
//! of a service that was killed.
//!
//! On Windows the endpoint of a service is a named pipe, which has no folder and ends with its process, and a test cannot send
//! a stop request to a child process outside its console, so the checks of the socket folder after SIGTERM and after a kill
//! are Unix only, and a service that runs at the end of a check is killed there (S331).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// The limit of a wait for a service to end. A success is judged by the process status and the folders, not by this time.
const STALL: Duration = Duration::from_secs(60);
#[cfg(target_os = "macos")]
const DISPLAY_NAME_TIMEOUT: Duration = Duration::from_secs(5);
const DISPLAY_NAME: &str = env!("SOKSAK_SIDECAR_DISPLAY_NAME");

/// A service that a check started. Its drop ends the process with SIGTERM, and with SIGKILL when the process does not end
/// within `STALL`. It removes the socket folder that the service named by its endpoint, and reports each failure as `error:`.
struct Service {
    child: Child,
    /// The socket folder of the service, read from the ready line.
    socket_dir: Option<PathBuf>,
}

impl Drop for Service {
    fn drop(&mut self) {
        let pid = self.child.id();
        let mut failures = Vec::new();
        let mut killed = false;
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                if !ended_on_request(&mut self.child) {
                    killed = true;
                    if let Err(error) = self
                        .child
                        .kill()
                        .and_then(|()| self.child.wait().map(|_| ()))
                    {
                        failures.push(format!("the service {pid} remains: {error}"));
                    }
                }
            }
            Err(error) => failures.push(format!(
                "the state of the service {pid} is unknown: {error}"
            )),
        }
        if let Some(directory) = &self.socket_dir {
            match std::fs::remove_dir_all(directory) {
                // A service that ended by SIGTERM removes its own socket folder, so a folder that remains is a failure.
                // After a SIGKILL the folder is left by the process and is removed here.
                Ok(()) if !killed => failures.push(format!(
                    "the service {pid} left its socket folder {}",
                    directory.display()
                )),
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => failures.push(format!(
                    "the socket folder {} remains: {error}",
                    directory.display()
                )),
            }
        }
        for failure in &failures {
            eprintln!("error: {failure}");
        }
        // A second panic during the panic of a failed check aborts the run, so only a passing check panics here.
        if !failures.is_empty() && !std::thread::panicking() {
            panic!("the check left what it started: {failures:?}");
        }
    }
}

/// Asks the service `child` to end with SIGTERM and waits for its end within `STALL`; false, with a message, when it did
/// not end.
#[cfg(unix)]
fn ended_on_request(child: &mut Child) -> bool {
    let pid = child.id();
    // SAFETY: the check asks the child process it started to end.
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    let ended = wait_within(child, STALL).is_some();
    if !ended {
        eprintln!("error: the service {pid} did not end within {STALL:?} of SIGTERM; it is killed");
    }
    ended
}

/// Windows has no stop request that a check can send to a child process outside its console, so a service that runs at
/// the end of its check is killed (S331).
#[cfg(windows)]
fn ended_on_request(_child: &mut Child) -> bool {
    false
}

/// Waits for `child` to end within `limit` and returns its status, or None when it did not end. The standard library offers
/// no wait with a bound, so the wait checks `try_wait` every 10 ms.
fn wait_within(child: &mut Child, limit: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().expect("check the service") {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A folder that a check created. Its drop removes the folder and reports a removal that fails, and it fails the check
/// unless the check is already panicking.
struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        match std::fs::remove_dir_all(&self.0) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                eprintln!("error: the folder {} remains: {error}", self.0.display());
                if !std::thread::panicking() {
                    panic!("the check left {}", self.0.display());
                }
            }
        }
    }
}

/// Starts a service in `service_dir` and returns it with the socket path of its ready line.
#[cfg(unix)]
fn start(service_dir: &Path) -> (Service, PathBuf) {
    start_with_logs(service_dir, &service_dir.join("logs"))
}

/// Starts a service in `service_dir` that writes its event files to `logs`.
fn start_with_logs(service_dir: &Path, logs: &Path) -> (Service, PathBuf) {
    start_with_logs_and_display_name(service_dir, logs, None)
}

/// Starts a service with an optional parent environment value for the display identity.
fn start_with_logs_and_display_name(
    service_dir: &Path,
    logs: &Path,
    display_name: Option<&str>,
) -> (Service, PathBuf) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sok-vt-alacritty"));
    command.env_remove("SOKSAK_SIDECAR_DISPLAY_NAME");
    if let Some(display_name) = display_name {
        command.env("SOKSAK_SIDECAR_DISPLAY_NAME", display_name);
    }
    let child = command
        .arg("--service-dir")
        .arg(service_dir)
        .arg("--log-dir")
        .arg(logs)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start the service");
    // The service is owned before the ready line is read, so a failed read still ends the process.
    let mut service = Service {
        child,
        socket_dir: None,
    };
    let stdout = service.child.stdout.take().expect("service stdout");
    let (sent, received) = channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = BufReader::new(stdout).read_line(&mut line).map(|_| line);
        // The receiver is gone only when the check has ended, and then the line is not used.
        let _ = sent.send(read);
    });
    let line = received
        .recv_timeout(STALL)
        .expect("the service printed no ready line")
        .expect("read the ready line");
    assert!(!line.is_empty(), "the service printed no ready line");
    let endpoint: serde_json::Value = serde_json::from_str(&line).expect("ready endpoint");
    let socket = endpoint["socket"].as_str().expect("socket path");
    // The folder of the socket that the service creates and removes; a pipe of Windows has none.
    service.socket_dir =
        soksak_sidecar_vt_core::platform::service_transport::previous_folder(socket)
            .expect("the endpoint of the service");
    (service, PathBuf::from(socket))
}

/// Returns the LaunchServices label of `pid`, or None while LaunchServices has no entry for it.
#[cfg(target_os = "macos")]
fn launch_services_display_name(pid: u32) -> Result<Option<String>, String> {
    let output = Command::new("/usr/bin/lsappinfo")
        .arg("list")
        .output()
        .map_err(|error| format!("launch lsappinfo: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "lsappinfo exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|error| format!("lsappinfo output is not UTF-8: {error}"))?;
    let lines: Vec<_> = text.lines().collect();
    let needle = format!("pid = {pid} ");
    let Some(pid_line) = lines.iter().position(|line| line.contains(&needle)) else {
        return Ok(None);
    };
    for line in lines[..=pid_line].iter().rev() {
        if line.contains(" ASN:") {
            let Some((_, rest)) = line.trim_start().split_once(") \"") else {
                return Err(format!("lsappinfo ASN line has no quoted name: {line}"));
            };
            let Some((name, _)) = rest.split_once("\" ASN:") else {
                return Err(format!("lsappinfo ASN line has no display name: {line}"));
            };
            return Ok(Some(name.to_string()));
        }
    }
    Err(format!("lsappinfo has no ASN entry for pid {pid}"))
}

/// Waits for LaunchServices to report the requested sidecar label. LaunchServices exposes no check-in notification to this
/// process, so the check queries its process list until the bounded deadline and judges the exact pid entry.
#[cfg(target_os = "macos")]
fn wait_for_display_name(service: &mut Service, requested: &str) -> Result<String, String> {
    let deadline = Instant::now() + DISPLAY_NAME_TIMEOUT;
    loop {
        if let Some(name) = launch_services_display_name(service.child.id())? {
            return if name == requested {
                Ok(name)
            } else {
                Err(format!(
                    "LaunchServices name is {name:?}, want {requested:?}"
                ))
            };
        }
        if let Some(status) = service
            .child
            .try_wait()
            .map_err(|error| error.to_string())?
        {
            return Err(format!(
                "service ended before LaunchServices check-in: {status}"
            ));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "LaunchServices has no process entry for pid {} after {DISPLAY_NAME_TIMEOUT:?}",
                service.child.id()
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// LaunchServices is the display identity of macOS; core defines none for Linux.
#[cfg(target_os = "macos")]
#[test]
fn persistent_service_uses_its_declared_launch_services_display_name() {
    let root = service_dir();
    let (mut service, _) = start(&root.0);
    let name = wait_for_display_name(&mut service, DISPLAY_NAME)
        .unwrap_or_else(|error| panic!("service process identity: {error}"));
    assert_eq!(name, DISPLAY_NAME);
}

#[cfg(target_os = "macos")]
#[test]
fn persistent_service_ignores_host_display_name_environment() {
    let root = service_dir();
    let mut service = start_with_logs_and_display_name(
        &root.0,
        &root.0.join("logs"),
        Some("soksak://sidecar/incorrect"),
    )
    .0;
    let name = wait_for_display_name(&mut service, DISPLAY_NAME)
        .unwrap_or_else(|error| panic!("service process identity: {error}"));
    assert_eq!(name, DISPLAY_NAME);
}

#[test]
fn embedded_process_identity_matches_its_sidecar_manifest() {
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../sidecar.json")).expect("sidecar.json is valid JSON");
    let display_name = manifest["displayName"]
        .as_str()
        .expect("sidecar.json declares a displayName");
    assert_eq!(DISPLAY_NAME, display_name);
}

#[test]
fn startup_uses_embedded_identity_before_argument_validation() {
    let output = Command::new(env!("CARGO_BIN_EXE_sok-vt-alacritty"))
        .env_remove("SOKSAK_SIDECAR_DISPLAY_NAME")
        .output()
        .expect("start the service without a host display name");
    assert!(
        !output.status.success(),
        "service accepted missing required arguments"
    );
    let stderr = String::from_utf8(output.stderr).expect("service standard error is UTF-8");
    assert!(
        stderr.contains("info sidecar vt: started"),
        "start record is missing: {stderr:?}"
    );
    assert!(
        !stderr.contains("SOKSAK_SIDECAR_DISPLAY_NAME"),
        "startup still depends on a host environment value: {stderr:?}"
    );
    assert!(
        stderr.contains("--service-dir is required"),
        "startup did not reach argument validation after registering its identity: {stderr:?}"
    );
}

/// Waits for the service to end within `STALL`.
#[cfg(unix)]
fn wait(service: &mut Service) -> ExitStatus {
    wait_within(&mut service.child, STALL).expect("the service did not end")
}

/// The path of a service folder for a check.
fn service_directory_name() -> PathBuf {
    std::env::temp_dir().join(format!("vt-cleanup-{}-{}", std::process::id(), uuid()))
}

fn service_dir() -> Directory {
    let directory = service_directory_name();
    std::fs::create_dir_all(&directory).expect("create the service directory");
    soksak_sidecar_vt_core::platform::files::make_private_directory(&directory)
        .expect("secure the service directory");
    Directory(directory)
}

/// A name fragment that does not repeat within this process. The clock has microsecond resolution, so names made at the
/// same instant repeat, and an increasing number is added.
fn uuid() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{time}-{next}")
}

// Unix only: the stop request is SIGTERM, and a pipe of Windows has no folder (S331).
#[cfg(unix)]
#[test]
fn a_terminated_service_removes_its_socket_directory() {
    let directory = service_dir();
    let (mut service, socket) = start(&directory.0);
    let socket_dir = socket.parent().expect("socket directory").to_path_buf();
    assert!(
        socket_dir.exists(),
        "the service did not create {}",
        socket_dir.display()
    );
    // SAFETY: the check asks the child process it started to end.
    assert_eq!(
        unsafe { libc::kill(service.child.id() as i32, libc::SIGTERM) },
        0,
        "SIGTERM failed"
    );
    wait(&mut service);
    let left = socket_dir.exists();
    if left {
        std::fs::remove_dir_all(&socket_dir).expect("remove the socket directory the service left");
    }
    assert!(
        !left,
        "the terminated service left {}",
        socket_dir.display()
    );
    assert!(
        !directory.0.join("endpoint.json").exists(),
        "the terminated service left its endpoint"
    );
}

// Unix only: a pipe of Windows has no folder, and it cannot signal a child process with SIGTERM (S331).
#[cfg(unix)]
#[test]
fn sigterm_closes_a_live_session_pty_before_the_service_exits() {
    use std::os::unix::net::UnixStream;

    let directory = service_dir_with_policy();
    let logs = directory.0.join("logs");
    let (mut service, socket) = start_with_logs(&directory.0, &logs);
    let socket_dir = service.socket_dir.clone().expect("Unix socket directory");
    let endpoint: serde_json::Value = serde_json::from_slice(
        &std::fs::read(directory.0.join("endpoint.json")).expect("read endpoint"),
    )
    .expect("endpoint JSON");
    let mut client = UnixStream::connect(&socket).expect("connect to service");
    let deadline = Instant::now() + Duration::from_secs(10);
    client
        .set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
        .expect("bound client reads");
    writeln!(
        client,
        "{}",
        serde_json::json!({
            "operation": "hello",
            "protocol": 1,
            "token": endpoint["token"],
            "client": "sigterm-live-session"
        })
    )
    .expect("send hello");
    let mut reader = BufReader::new(client.try_clone().expect("clone client"));
    reader
        .get_ref()
        .set_read_timeout(Some(deadline.saturating_duration_since(Instant::now())))
        .expect("bound client reads");
    let mut reply = String::new();
    reader.read_line(&mut reply).expect("read hello reply");
    assert!(reply.contains("\"ok\":true"), "{reply}");

    let owner = "sigterm-live-session";
    writeln!(
        client,
        "{}",
        serde_json::json!({
            "surface": owner,
            "root": directory.0,
            "cids": ["open-1"],
            "body": {
                "operation": "open",
                "session": {"creation": "creation-1"},
                "size": {"width": 400.0, "height": 200.0, "scale": 2.0},
                "params": {"shell": "/bin/zsh"},
                "plugin": "terminal"
            }
        })
    )
    .expect("request shell session");
    let mut session_reply = String::new();
    reader.read_line(&mut session_reply).expect("read session reply");
    assert!(!session_reply.is_empty(), "service closed before opening the shell");
    let session_reply: serde_json::Value =
        serde_json::from_str(&session_reply).expect("session reply JSON");
    assert!(
        session_reply["body"]["session"].is_string(),
        "shell session was not opened: {session_reply}"
    );
    writeln!(
        client,
        "{}",
        serde_json::json!({
            "surface": owner,
            "root": directory.0,
            "body": {"image": {"configure": {
                "name": "view", "generation": 1, "raster": 1,
                "width": 800, "height": 384, "scale": 1.0
            }}}
        })
    )
    .expect("configure shell session");
    let event_file = std::fs::read_dir(&logs)
        .expect("read log directory")
        .map(|entry| entry.expect("event file entry").path())
        .find(|path| {
            path.extension().is_some_and(|extension| extension == "jsonl")
                && !path.to_string_lossy().ends_with(".debug.jsonl")
        })
        .expect("service event file");
    let deadline = Instant::now() + Duration::from_secs(10);
    let pid = loop {
        let events = soksak_sidecar_vt_core::events::read_lines(&event_file).expect("read events");
        if let Some(pid) = events
            .iter()
            .find(|event| event["event"] == "sidecar.vt.session_open")
            .and_then(|event| event["fields"]["pid"].as_u64())
        {
            break pid as i32;
        }
        if Instant::now() >= deadline {
            let _ = service.child.kill();
            let _ = service.child.wait();
            panic!("session open event records no child pid: {events:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    // SAFETY: signal zero only checks whether the session child still exists.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "session child is not alive");
    drop(reader);
    drop(client);
    // Wait for the service to finish the disconnected client's task, leaving the persistent shell alone.
    let disconnect_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let events = soksak_sidecar_vt_core::events::read_lines(&event_file).expect("read events");
        if events.iter().any(|event| {
            event["event"] == "sidecar.vt.client_disconnect"
                && event["fields"]["owner"] == owner
        }) {
            break;
        }
        assert!(
            Instant::now() < disconnect_deadline,
            "client disconnect was not recorded: {events:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: signal zero only checks whether the detached session child still exists.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "detached session child is not alive");
    let ended = ended_on_request(&mut service.child);
    if !ended {
        let _ = service.child.kill();
        let _ = service.child.wait();
    }
    // SAFETY: signal zero only checks whether the session child still exists.
    let child_alive = unsafe { libc::kill(pid, 0) } == 0;
    if child_alive {
        // SAFETY: the test owns this PTY child and must not leave it behind on a red run.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    let events_file = std::fs::read_dir(&logs)
        .expect("read log directory")
        .map(|entry| entry.expect("event file entry").path())
        .find(|path| {
            path.extension().is_some_and(|extension| extension == "jsonl")
                && !path.to_string_lossy().ends_with(".debug.jsonl")
        })
        .expect("service event file");
    let events = soksak_sidecar_vt_core::events::read_lines(&events_file).expect("read events");
    let hung_up = events.iter().any(|event| {
        event["event"] == "sidecar.vt.kill"
            && event["fields"]["target"] == "child"
            && event["fields"]["id"] == pid
            && event["fields"]["signal"] == "SIGHUP"
    });
    assert!(hung_up, "service did not send SIGHUP to session child {pid}: {events:?}");
    assert!(ended, "the service did not end after SIGTERM");
    assert!(!child_alive, "session child {pid} survived service SIGTERM");
    assert!(!directory.0.join("endpoint.json").exists(), "endpoint remains");
    assert!(!socket_dir.exists(), "socket directory remains");
    assert_eq!(stop_reason(&logs), "SIGTERM");
}

// Unix only: a pipe of Windows has no folder that a killed service leaves (S331).
#[cfg(unix)]
#[test]
fn a_new_service_removes_the_socket_directory_of_a_killed_one() {
    let directory = service_dir();
    let (mut service, socket) = start(&directory.0);
    let socket_dir = socket.parent().expect("socket directory").to_path_buf();
    // The check kills the service so that it cannot clean up: this is the crash that the next service recovers from.
    service.child.kill().expect("kill the first service");
    wait(&mut service);
    assert!(
        socket_dir.exists(),
        "the killed service removed {}",
        socket_dir.display()
    );
    let (mut next, _) = start(&directory.0);
    let left = socket_dir.exists();
    if left {
        std::fs::remove_dir_all(&socket_dir).expect("remove the socket directory the service left");
    }
    assert!(!left, "the next service left {}", socket_dir.display());
    // SAFETY: the check asks the child process it started to end.
    assert_eq!(
        unsafe { libc::kill(next.child.id() as i32, libc::SIGTERM) },
        0,
        "SIGTERM failed"
    );
    wait(&mut next);
}

/// The policy that stores the `info` event of the stop, so the check reads the reason of the stop.
const POLICY: &str = r#"{"schema":1,"classes":{"lifecycle":"trace","input":"trace","call":"trace","io":"trace","frame":"trace"}}"#;

/// A folder whose child `logs` receives the event files of a service. The service reads the policy file from this folder.
fn service_dir_with_policy() -> Directory {
    let directory = service_dir();
    std::fs::write(directory.0.join("log-policy.json"), POLICY).expect("write the policy file");
    directory
}

/// The limit within which a service that lost its endpoint ends by itself. Success is judged by the exit status, the socket
/// folder and the recorded reason, not by this time.
const END: Duration = Duration::from_secs(10);

/// Waits within `END` for the service to end by itself, without a signal from the check.
fn ended_by_itself(service: &mut Service) -> ExitStatus {
    wait_within(&mut service.child, END)
        .expect("the service did not end by itself after its endpoint left")
}

/// The reason of the stop that the one event file in `logs` records.
fn stop_reason(logs: &Path) -> String {
    let files: Vec<_> = std::fs::read_dir(logs)
        .expect("read the log folder")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.extension().is_some_and(|extension| extension == "jsonl")
                && !path.to_string_lossy().ends_with(".debug.jsonl")
        })
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    let events = soksak_sidecar_vt_core::events::read_lines(&files[0]).expect("read the events");
    let stop = events
        .iter()
        .find(|event| event["event"] == "sidecar.vt.session_stop")
        .expect("the service records its stop");
    stop["fields"]["reason"]
        .as_str()
        .expect("the reason of the stop")
        .to_string()
}

#[test]
fn a_service_ends_when_its_folder_is_removed() {
    let directory = service_dir();
    let logs = service_dir_with_policy();
    let (mut service, _) = start_with_logs(&directory.0, &logs.0.join("logs"));
    let socket_dir = service.socket_dir.clone();
    std::fs::remove_dir_all(&directory.0).expect("remove the service folder");
    let status = ended_by_itself(&mut service);
    assert!(status.success(), "{status:?}");
    if let Some(socket_dir) = &socket_dir {
        assert!(
            !socket_dir.exists(),
            "the service left {}",
            socket_dir.display()
        );
    }
    let reason = stop_reason(&logs.0.join("logs"));
    assert!(
        reason == "folder-removed" || reason == "endpoint-removed",
        "{reason}"
    );
}

#[test]
fn a_service_ends_when_its_endpoint_is_removed() {
    let directory = service_dir();
    let logs = service_dir_with_policy();
    let (mut service, _) = start_with_logs(&directory.0, &logs.0.join("logs"));
    let socket_dir = service.socket_dir.clone();
    std::fs::remove_file(directory.0.join("endpoint.json")).expect("remove the endpoint");
    let status = ended_by_itself(&mut service);
    assert!(status.success(), "{status:?}");
    if let Some(socket_dir) = &socket_dir {
        assert!(
            !socket_dir.exists(),
            "the service left {}",
            socket_dir.display()
        );
    }
    assert_eq!(stop_reason(&logs.0.join("logs")), "endpoint-removed");
}

#[test]
fn a_service_ends_when_another_endpoint_replaces_its_own_and_keeps_that_endpoint() {
    let directory = service_dir();
    let logs = service_dir_with_policy();
    let (mut service, _) = start_with_logs(&directory.0, &logs.0.join("logs"));
    let socket_dir = service.socket_dir.clone();
    // Another service publishes its endpoint by a rename, as the service does.
    let foreign = serde_json::json!({
        "protocol": 1,
        "pid": 1,
        "socket": "/tmp/spv-foreign/service.sock",
        "token": "foreign-token"
    });
    let temporary = directory.0.join("endpoint.json.foreign.tmp");
    std::fs::write(&temporary, foreign.to_string()).expect("write the foreign endpoint");
    std::fs::rename(&temporary, directory.0.join("endpoint.json"))
        .expect("publish the foreign endpoint");
    let status = ended_by_itself(&mut service);
    assert!(status.success(), "{status:?}");
    if let Some(socket_dir) = &socket_dir {
        assert!(
            !socket_dir.exists(),
            "the service left {}",
            socket_dir.display()
        );
    }
    assert_eq!(stop_reason(&logs.0.join("logs")), "endpoint-replaced");
    let kept: serde_json::Value = serde_json::from_slice(
        &std::fs::read(directory.0.join("endpoint.json")).expect("the foreign endpoint remains"),
    )
    .expect("the foreign endpoint is JSON");
    assert_eq!(kept["token"], "foreign-token");
}

// The service folders of the checks that run in parallel in one process must differ. An equal name makes one check's
// service read the lock or the endpoint of another check and fail (S15).
#[test]
fn service_directories_are_unique_within_the_test_process() {
    // The checks make names from several threads at the same instant.
    let start = std::sync::Arc::new(std::sync::Barrier::new(16));
    let threads: Vec<_> = (0..16)
        .map(|_| {
            let start = start.clone();
            std::thread::spawn(move || {
                start.wait();
                (0..20)
                    .map(|_| service_directory_name())
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let names: Vec<PathBuf> = threads
        .into_iter()
        .flat_map(|thread| thread.join().expect("name thread"))
        .collect();
    let unique: std::collections::HashSet<&PathBuf> = names.iter().collect();
    assert_eq!(
        unique.len(),
        names.len(),
        "service directory names repeated"
    );
}
