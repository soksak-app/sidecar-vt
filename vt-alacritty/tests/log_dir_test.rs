//! The service takes the directory of its event files from `--log-dir` and refuses to start without it.
//!
//! A client reaches the service through the endpoint of its ready line: a Unix socket on macOS and Linux, and on Windows the
//! named pipe of the service, which a client opens as a file. Windows ends a service at console control events, which a test
//! cannot send to a child process outside its console, so there a client asks the stop with `shutdown`; the checks of SIGTERM
//! and SIGINT and the check of a leftover process by its id (`kill` with signal 0) are Unix only (S331).

use std::io::{BufRead, BufReader, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

/// The limit that ends a stalled check. Success is judged by the exit status and the files, not by this time.
const STALL: Duration = Duration::from_secs(60);

/// The limit within which a service ends after SIGTERM before the check ends it with SIGKILL.
#[cfg(unix)]
const END: Duration = Duration::from_secs(10);

/// A folder that a check created. Its drop removes the folder and reports a removal that fails, and it fails the check
/// unless the check is already panicking.
struct Folder(PathBuf);

impl Deref for Folder {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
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

/// The configuration folder of a service: its policy file stores every level of every class, so the events below error that
/// the checks read are stored. The returned folder is removed when it is dropped.
fn directory(name: &str) -> Folder {
    let path = std::env::temp_dir().join(format!("vt-log-dir-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).expect("create the test directory");
    std::fs::write(
        path.join("log-policy.json"),
        r#"{"schema":1,"classes":{"lifecycle":"trace","input":"trace","call":"trace","io":"trace","frame":"trace"}}"#,
    )
    .expect("write the policy file");
    Folder(path)
}

/// A service that a check started. Whether the check passes or fails, the drop ends the process, reaps it and removes the
/// socket folder named by its endpoint if the service left it after SIGKILL, and it fails the check when the process or
/// the socket folder remains.
struct Service {
    child: Child,
    /// The socket folder of the service, read from the ready line.
    socket_dir: Option<PathBuf>,
}

impl Service {
    /// The process id of the service.
    fn id(&self) -> u32 {
        self.child.id()
    }

    /// Waits for the service to end by itself within `limit` and returns its status and output.
    fn wait_within(&mut self, limit: Duration) -> Output {
        let status = reaped_within(&mut self.child, limit)
            .unwrap_or_else(|| panic!("the service {} did not end within {limit:?}", self.id()));
        let mut output = Output {
            status,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        if let Some(mut stdout) = self.child.stdout.take() {
            std::io::Read::read_to_end(&mut stdout, &mut output.stdout)
                .expect("read the standard output");
        }
        if let Some(mut stderr) = self.child.stderr.take() {
            std::io::Read::read_to_end(&mut stderr, &mut output.stderr)
                .expect("read the standard error");
        }
        output
    }
}

/// Waits for `child` to end within `limit`. The standard library offers no wait with a bound and no event of the end of a
/// child, so the wait checks `try_wait` every 10 ms.
fn reaped_within(child: &mut Child, limit: Duration) -> Option<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait().expect("check the service") {
            return Some(status);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Asks the service `child` to end with SIGTERM and waits for its end within `END`; false, with a message, when it did not
/// end.
#[cfg(unix)]
fn ended_on_request(child: &mut Child) -> bool {
    let pid = child.id();
    // SAFETY: the check asks the child process it started to end.
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    let ended = reaped_within(child, END).is_some();
    if !ended {
        eprintln!("error: the service {pid} did not end within {END:?} of SIGTERM; it is killed");
    }
    ended
}

/// Windows has no stop request that a check can send to a child process outside its console, so a service that runs at
/// the end of its check is killed (S331).
#[cfg(windows)]
fn ended_on_request(_child: &mut Child) -> bool {
    false
}

/// The connection of a client to the endpoint of a service: a Unix socket, or on Windows the named pipe of the service,
/// which a client opens as a file (S331).
#[cfg(unix)]
type Client = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Client = std::fs::File;

/// Opens a connection to the endpoint `socket` of a ready line.
#[cfg(unix)]
fn open_client(socket: &str) -> Client {
    Client::connect(socket).expect("connect to the service")
}

/// Opens a connection to the pipe `socket` of a ready line. Every instance of the pipe can be taken for the moment between
/// the connection of a client and the next instance that the service creates, which Windows answers with ERROR_PIPE_BUSY,
/// so the open is repeated until the limit of a stalled check.
#[cfg(windows)]
fn open_client(socket: &str) -> Client {
    const ERROR_PIPE_BUSY: i32 = 231;
    let deadline = std::time::Instant::now() + STALL;
    loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(socket)
        {
            Ok(client) => return client,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY)
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("connect to the service {socket}: {error}"),
        }
    }
}

/// The reason that the event `sidecar.vt.session_stop` of a stop that `request_stop` asked for names.
#[cfg(unix)]
const STOP_REASON: &str = "SIGTERM";
#[cfg(windows)]
const STOP_REASON: &str = "shutdown";

/// Asks the service of `ready` to stop: SIGTERM on Unix.
#[cfg(unix)]
fn request_stop(service: &Service, _ready: &str) {
    // SAFETY: the test asks the child process it started to end.
    assert_eq!(unsafe { libc::kill(service.id() as i32, libc::SIGTERM) }, 0);
}

/// Asks the service of `ready` to stop: on Windows a client sends `shutdown` and leaves, and a service without clients
/// stops (S331).
#[cfg(windows)]
fn request_stop(_service: &Service, ready: &str) {
    let mut client = connect(ready, "stop-request");
    shutdown(&mut client);
}

/// Sends `shutdown` on `client` and asserts that the service accepts it.
fn shutdown(client: &mut Client) {
    writeln!(
        client,
        "{}",
        serde_json::json!({"operation": "shutdown", "request": "r1"})
    )
    .expect("send the shutdown request");
    let mut reply = String::new();
    BufReader::new(&*client)
        .read_line(&mut reply)
        .expect("read the shutdown reply");
    assert!(reply.contains("\"ok\":true"), "{reply}");
}

impl Drop for Service {
    fn drop(&mut self) {
        let pid = self.id();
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
            Err(error) => {
                failures.push(format!(
                    "the state of the service {pid} is unknown: {error}"
                ));
            }
        }
        if let Some(directory) = &self.socket_dir {
            match std::fs::remove_dir_all(directory) {
                // A service that ended by SIGTERM removes its own socket folder, so a folder that remains is a failure.
                // After a SIGKILL the process left the folder, and it is removed here.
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

/// Asserts that stderr is exactly the start record of the process, in the form of a text record (docs/spec/diagnostics.md#forms),
/// and returns the time that the record states. The host stores each line of the standard error of the service as a record of
/// level info, so the record shows the time from the spawn of the process to its first own record (S69).
fn start_record(stderr: &str) -> time::OffsetDateTime {
    let message = format!("the line is not the start record of the process: {stderr:?}");
    let mut lines = stderr.lines();
    let line = lines.next().unwrap_or_default();
    assert!(lines.next().is_none(), "{message}");
    let parts: Vec<&str> = line.splitn(5, ' ').collect();
    assert_eq!(parts.len(), 5, "{message}");
    assert_eq!(parts[1], "info", "{message}");
    assert_eq!(parts[2], "sidecar", "{message}");
    assert_eq!(parts[3], "vt:", "{message}");
    assert_eq!(parts[4], "started", "{message}");
    // The form of the time of a text record: the UTC time `YYYY-MM-DDTHH:MM:SS.mmmZ` of the diagnostics specification of
    // the soksak core repository (docs/spec/diagnostics.md#forms).
    let format = time::macros::format_description!(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:3]Z"
    );
    // The literal `Z` of the form states UTC, so the parsed time is completed with the UTC offset.
    time::PrimitiveDateTime::parse(parts[0], &format)
        .expect(&message)
        .assume_utc()
}

// The first action of the service is one text record on the standard error, which the host stores as a record of the layer
// sidecar, so the time from the spawn to the first own record is visible; it precedes the log.open of the writer.
#[test]
fn a_service_starts_with_its_own_record() {
    let root = directory("start-record");
    let (mut service, ready) = start(&root);
    request_stop(&service, &ready);
    let output = service.wait_within(STALL);
    assert!(output.status.success(), "{:?}", output.status);
    let at = start_record(&String::from_utf8_lossy(&output.stderr));
    let age = time::OffsetDateTime::now_utc() - at;
    assert!(
        !age.is_negative() && age < time::Duration::MINUTE,
        "the start record time {at} is not the time of this run"
    );
    // The record is written before the setup of the service, so it precedes the log.open that the writer writes after the
    // setup.
    let events = events_of(&root);
    let open = events
        .iter()
        .find(|event| event["event"] == "log.open")
        .expect("the event file holds log.open");
    let opened_us = open["ts_us"].as_i64().expect("the ts_us of log.open");
    assert!(
        i128::from(opened_us) >= at.unix_timestamp_nanos() / 1000,
        "log.open at {opened_us} us precedes the start record at {} us",
        at.unix_timestamp_nanos() / 1000
    );
}

#[test]
fn a_service_without_log_dir_refuses_to_start_and_says_so() {
    let root = directory("missing");
    let child = Command::new(env!("CARGO_BIN_EXE_sok-vt-alacritty"))
        .env_remove("SOKSAK_SIDECAR_DISPLAY_NAME")
        .arg("--service-dir")
        .arg(&*root)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run the service");
    let mut service = Service {
        child,
        socket_dir: None,
    };
    let output = service.wait_within(STALL);
    assert!(
        !output.status.success(),
        "the service started without --log-dir"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--log-dir is required"), "{stderr}");
    assert!(
        !root.join("endpoint.json").exists(),
        "a refused service published an endpoint"
    );
}

#[test]
fn a_service_with_log_dir_writes_log_open_and_flushes_it_when_it_ends() {
    let root = directory("started");
    let logs = root.join("logs");
    let (mut service, ready) = start(&root);
    let pid = service.id();
    // A client with a wrong token is an error record, and the standard error stays empty.
    let mut rejected = open_client(&endpoint_socket(&ready));
    writeln!(
        rejected,
        "{}",
        serde_json::json!({"operation": "hello", "protocol": 1, "token": "wrong", "client": "owner-y"})
    )
    .expect("send the hello");
    let mut rejection = String::new();
    BufReader::new(&rejected)
        .read_line(&mut rejection)
        .expect("read the rejection");
    assert!(rejection.contains("\"ok\":false"), "{rejection}");
    // A client that authenticates is the event `client_connect` with its owner.
    let endpoint: serde_json::Value = serde_json::from_str(&ready).expect("ready endpoint");
    let mut client = open_client(endpoint["socket"].as_str().unwrap());
    writeln!(
        client,
        "{}",
        serde_json::json!({"operation": "hello", "protocol": 1, "token": endpoint["token"], "client": "owner-x"})
    )
    .expect("send the hello");
    let mut reply = String::new();
    BufReader::new(&client)
        .read_line(&mut reply)
        .expect("read the hello reply");
    assert!(reply.contains("\"ok\":true"), "{reply}");
    // A service stopped by `shutdown` waits until no client remains, so the clients leave first.
    drop(rejected);
    drop(client);
    request_stop(&service, &ready);
    let output = service.wait_within(STALL);
    let status = output.status;
    // The start record is the only line of the standard error of a clean run.
    start_record(&String::from_utf8_lossy(&output.stderr));
    assert!(status.success(), "{status:?}");
    let files: Vec<_> = std::fs::read_dir(&logs)
        .expect("the service created the log directory")
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("vt-") && name.ends_with(&format!("-{}.jsonl", pid)),
        "{name}"
    );
    let text = std::fs::read_to_string(&files[0]).expect("read the event file");
    let open: serde_json::Value =
        serde_json::from_str(text.lines().next().expect("a first line")).expect("JSON line");
    assert_eq!(open["event"], "log.open");
    assert_eq!(open["fields"]["role"], "vt");
    assert_eq!(open["fields"]["pid"], pid);
    let events: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON line"))
        .collect();
    let start = events
        .iter()
        .find(|event| event["event"] == "sidecar.vt.session_start")
        .expect("the service records its start");
    assert_eq!(start["level"], "info");
    let rejected = events
        .iter()
        .find(|event| event["event"] == "sidecar.vt.record.error")
        .expect("the service records the failed authentication");
    assert_eq!(rejected["fields"]["where"], "client authentication");
    assert_eq!(
        rejected["fields"]["text"],
        "authentication or protocol mismatch"
    );
    let connect = events
        .iter()
        .find(|event| event["event"] == "sidecar.vt.client_connect")
        .expect("the service records the client that connected");
    assert_eq!(connect["fields"]["owner"], "owner-x");
    // The stop names the signal that asked for it, and the end follows it.
    let names: Vec<&str> = events
        .iter()
        .map(|event| event["event"].as_str().unwrap())
        .collect();
    let stop = names
        .iter()
        .position(|name| *name == "sidecar.vt.session_stop")
        .expect("the service records its stop");
    let end = names
        .iter()
        .position(|name| *name == "sidecar.vt.session_end")
        .expect("the service records its end");
    assert!(stop < end, "{names:?}");
    assert_eq!(events[stop]["fields"]["reason"], STOP_REASON);
    assert_eq!(events[end]["fields"]["ok"], true);
}

/// Starts the service and returns it with its ready line.
fn start(root: &std::path::Path) -> (Service, String) {
    let child = Command::new(env!("CARGO_BIN_EXE_sok-vt-alacritty"))
        .env_remove("SOKSAK_SIDECAR_DISPLAY_NAME")
        .arg("--log-dir")
        .arg(root.join("logs"))
        .arg("--service-dir")
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the service");
    // The service is owned before the ready line is read, so a failed read still ends the process.
    let mut service = Service {
        child,
        socket_dir: None,
    };
    let mut ready = String::new();
    BufReader::new(service.child.stdout.take().expect("service stdout"))
        .read_line(&mut ready)
        .expect("read the ready line");
    assert!(ready.contains("\"socket\""), "no ready line: {ready:?}");
    // The folder of the socket that the service creates and removes; a pipe of Windows has none.
    service.socket_dir = soksak_sidecar_vt_core::platform::service_transport::previous_folder(
        &endpoint_socket(&ready),
    )
    .expect("the endpoint of the service");
    (service, ready)
}

/// Connects a client that authenticates as `owner`.
fn connect(ready: &str, owner: &str) -> Client {
    let endpoint: serde_json::Value = serde_json::from_str(ready).expect("ready endpoint");
    let mut client = open_client(endpoint["socket"].as_str().unwrap());
    writeln!(
        client,
        "{}",
        serde_json::json!({"operation": "hello", "protocol": 1, "token": endpoint["token"], "client": owner})
    )
    .expect("send the hello");
    let mut reply = String::new();
    BufReader::new(&client)
        .read_line(&mut reply)
        .expect("read the hello reply");
    assert!(reply.contains("\"ok\":true"), "{reply}");
    client
}

/// The events of the one event file of the service in `root`, after the service ended.
fn events_of(root: &std::path::Path) -> Vec<serde_json::Value> {
    let files: Vec<_> = std::fs::read_dir(root.join("logs"))
        .expect("the service created the log directory")
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    soksak_sidecar_vt_core::events::read_lines(&files[0]).expect("read the event file")
}

// The handlers of SIGTERM and SIGINT are installed before the start record, so a stop request that arrives during the
// setup, before the ready line, is held and ends the service through its cleanup:
// the service records its stop and its end, removes the endpoint and the socket folder and exits with success. The default
// action of SIGTERM would end the process with the signal and skip all of it.
// Unix only: the stop request is SIGTERM (S331).
#[cfg(unix)]
#[test]
fn a_service_stopped_during_its_setup_ends_through_its_cleanup() {
    let root = directory("setup-sigterm");
    let child = Command::new(env!("CARGO_BIN_EXE_sok-vt-alacritty"))
        .env_remove("SOKSAK_SIDECAR_DISPLAY_NAME")
        .arg("--log-dir")
        .arg(root.join("logs"))
        .arg("--service-dir")
        .arg(&*root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the service");
    let mut service = Service {
        child,
        socket_dir: None,
    };
    let mut stderr = BufReader::new(service.child.stderr.take().expect("service stderr"));
    let mut started = String::new();
    stderr
        .read_line(&mut started)
        .expect("read the start record");
    start_record(started.trim_end());
    // The request arrives while the service sets up: it opens its event file, loads its font, takes its lock and binds
    // its socket before it publishes its endpoint.
    // SAFETY: the test asks the child process it started to end.
    assert_eq!(unsafe { libc::kill(service.id() as i32, libc::SIGTERM) }, 0);
    let output = service.wait_within(STALL);
    assert!(output.status.success(), "{:?}", output.status);
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut stderr, &mut rest).expect("read the standard error");
    assert_eq!(rest, "", "the standard error after the start record");
    // The setup runs to its end, and the held request ends the loop on its first turn, so the ready line was written and
    // the folder it names is gone.
    let stdout = String::from_utf8_lossy(&output.stdout);
    let ready = stdout.lines().next().expect("the ready line");
    let socket = PathBuf::from(endpoint_socket(ready));
    let socket_dir = socket.parent().expect("socket folder").to_path_buf();
    service.socket_dir = Some(socket_dir.clone());
    assert!(!socket_dir.exists(), "{} remains", socket_dir.display());
    assert!(!root.join("endpoint.json").exists(), "the endpoint remains");
    let events = events_of(&root);
    let names: Vec<&str> = events
        .iter()
        .map(|event| event["event"].as_str().unwrap())
        .collect();
    let stop = names
        .iter()
        .position(|name| *name == "sidecar.vt.session_stop")
        .expect("the service records its stop");
    let end = names
        .iter()
        .position(|name| *name == "sidecar.vt.session_end")
        .expect("the service records its end");
    assert!(stop < end, "{names:?}");
    assert_eq!(events[stop]["fields"]["reason"], "SIGTERM");
    assert_eq!(events[stop]["fields"]["clients"], 0);
    assert_eq!(events[end]["fields"]["ok"], true);
}

// Unix only: the stop request is SIGINT (S331).
#[cfg(unix)]
#[test]
fn a_service_stopped_by_sigint_records_the_signal() {
    let root = directory("sigint");
    let (mut service, _ready) = start(&root);
    // SAFETY: the test asks the child process it started to end.
    assert_eq!(unsafe { libc::kill(service.id() as i32, libc::SIGINT) }, 0);
    let output = service.wait_within(STALL);
    assert!(output.status.success(), "{:?}", output.status);
    let events = events_of(&root);
    let stop = events
        .iter()
        .find(|event| event["event"] == "sidecar.vt.session_stop")
        .expect("the service records its stop");
    assert_eq!(stop["fields"]["reason"], "SIGINT");
    assert_eq!(stop["fields"]["clients"], 0);
}

// A client that sends `shutdown` and leaves stops the service when no client remains: the disconnect of the client and the
// stop of the service are events, in this order.
#[test]
fn a_client_that_disconnects_and_a_shutdown_are_events() {
    let root = directory("shutdown");
    let (mut service, ready) = start(&root);
    let mut client = connect(&ready, "owner-z");
    shutdown(&mut client);
    let output = service.wait_within(STALL);
    assert!(output.status.success(), "{:?}", output.status);
    let events = events_of(&root);
    let names: Vec<&str> = events
        .iter()
        .map(|event| event["event"].as_str().unwrap())
        .collect();
    let disconnect = names
        .iter()
        .position(|name| *name == "sidecar.vt.client_disconnect")
        .expect("the service records the client that disconnected");
    let stop = names
        .iter()
        .position(|name| *name == "sidecar.vt.session_stop")
        .expect("the service records its stop");
    assert!(disconnect < stop, "{names:?}");
    assert_eq!(events[disconnect]["fields"]["owner"], "owner-z");
    assert_eq!(events[disconnect]["fields"]["ok"], true);
    assert_eq!(events[stop]["fields"]["reason"], "shutdown");
    assert_eq!(events[stop]["fields"]["clients"], 0);
}

/// The socket path of the ready line.
fn endpoint_socket(ready: &str) -> String {
    let endpoint: serde_json::Value = serde_json::from_str(ready).expect("ready endpoint");
    endpoint["socket"]
        .as_str()
        .expect("socket path")
        .to_string()
}

/// Whether the process `pid` exists, a zombie included.
#[cfg(unix)]
fn alive(pid: u32) -> bool {
    // SAFETY: signal 0 checks that the process exists and sends nothing.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

// A check that fails after it started the service ends that service and removes its folder.
// Unix only: the check finds a leftover process by its id with `kill` and signal 0 (S331).
#[cfg(unix)]
#[test]
fn a_failed_check_ends_its_service_and_removes_its_folder() {
    let root = directory("failed");
    let path = root.to_path_buf();
    let pid = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let seen = pid.clone();
    let failed = std::panic::catch_unwind(move || {
        let (service, _ready) = start(&root);
        seen.store(service.id(), std::sync::atomic::Ordering::SeqCst);
        panic!("the check fails after it started the service");
    });
    assert!(failed.is_err());
    let pid = pid.load(std::sync::atomic::Ordering::SeqCst);
    let remained = alive(pid);
    if remained {
        // SAFETY: the test ends the child process it started, which the failed check left.
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    }
    let folder = path.exists();
    if folder {
        std::fs::remove_dir_all(&path).expect("remove the test directory");
    }
    assert!(!remained, "the failed check left its service {pid} running");
    assert!(!folder, "the failed check left {}", path.display());
}
