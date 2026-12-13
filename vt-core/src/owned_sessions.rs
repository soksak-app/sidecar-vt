// The owned sessions of the persistent service (core docs/spec/persistent-services.md#owned-sessions, sidecar
// docs/spec/vt-core.md#owned-session-operations). An owned session is a PTY session of its owner surface. Its output feeds an
// engine of its own, so a tab that attaches receives the bytes that draw the screen of that engine. While a tab shows the
// session, the surface of the tab draws it and its configure sets the grid.
use crate::encoding;
use crate::events::{Events, Level, Subject};
use crate::guard::{self, LineInput};
use crate::platform::{Metrics, default_font, metrics_for};
use crate::program_status::{MAX_RECORDS, ProgramStatusTracker, program_state};
use crate::protocol::{
    CursorShape, DEFAULT_FONT_SIZE, DaemonEvent, Dispatch, Engine, EngineEvent, OutputSink,
    Processes, RowScreen, SCREEN_ROWS_COUNT_MAX, SessionEnv, SessionPort, ShellRequest,
    open_launch, parse_added_env, parse_browser, parse_env, screen_text, session_resize,
};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{mpsc, oneshot};

/// The factory of the engine of an owned session.
pub type EngineFactory = Arc<dyn Fn() -> Box<dyn Engine> + Send + Sync>;
/// The factory of the session port of an owned session.
pub type SessionPortFactory = Arc<dyn Fn() -> Arc<dyn SessionPort> + Send + Sync>;

/// The size of the card of an owned session: its width and height in points and the backing scale of the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

/// Reads the `size` member of a request. Each member must be a positive number.
pub fn parse_size(value: Option<&Value>) -> Result<Size, String> {
    let member = |name: &str| {
        value
            .and_then(|size| size.get(name))
            .and_then(Value::as_f64)
            .filter(|number| number.is_finite() && *number > 0.0)
            .ok_or_else(|| "size width, height and scale must be positive numbers".to_string())
    };
    Ok(Size {
        width: member("width")?,
        height: member("height")?,
        scale: member("scale")?,
    })
}

/// Converts a size to a grid: each whole cell of the device pixel metrics that fits the size in device pixels
/// (width × scale and height × scale). A grid without a column or a row is refused, and so is a grid beyond the
/// `u16` range of the terminal.
pub fn grid(size: Size, cell_width: f32, cell_height: f32) -> Result<(u16, u16), String> {
    let columns = (size.width * size.scale / f64::from(cell_width)).floor();
    let rows = (size.height * size.scale / f64::from(cell_height)).floor();
    if columns < 1.0 || rows < 1.0 {
        return Err("size is smaller than one cell".to_string());
    }
    let too_large = || "size is larger than the terminal grid".to_string();
    let columns = u16::try_from(columns as u64).map_err(|_| too_large())?;
    let rows = u16::try_from(rows as u64).map_err(|_| too_large())?;
    Ok((columns, rows))
}

/// The device pixel cell metrics of the default font at the backing scale of a size.
pub fn default_cell_metrics(scale: f64) -> Result<Metrics, String> {
    metrics_for(&default_font(), DEFAULT_FONT_SIZE, scale as f32)
}

/// The connection of the owner of a session that its events go to, shared by the entry and the task of the session. Each
/// request of the owner replaces it, so an owner that connects again receives the events on its new connection.
type SinkCell = Arc<tokio::sync::Mutex<Option<OutputSink>>>;

/// The last program state of a session, shared by the entry and the task of the session: the task sets it with each
/// `session.program` event, and the `sessions` answer lists it, so an owner that adopts the session after a restart
/// receives the state that the program reported only once.
type ProgramCell = Arc<std::sync::Mutex<Option<&'static str>>>;

/// The program status of a session: the tracker that its feed task applies to each output, and that an attached surface reads and
/// applies its events from (core docs/spec/terminal-state.md#program-status).
type ProgramTracker = Arc<std::sync::Mutex<ProgramStatusTracker>>;

/// The connection that registered the screen notifications of a session, shared by the entry and the task of the session
/// (core docs/spec/persistent-services.md#owned-session-messages). The registration belongs to that connection: its end
/// releases it, and a later connection of the owner holds none until it sends `watch` again.
type WatchCell = Arc<std::sync::Mutex<Option<OutputSink>>>;

/// The commands that the task of a session receives from the service.
enum Control {
    /// The grid of the engine of the session: each resize of the PTY of the session sets it, so the engine wraps the output at
    /// the width that the program draws for.
    Resize(u16, u16),
    /// The text of an `input` (`paste` false) or a `paste` of the owner. The task judges it with the line guard and the modes of
    /// the engine, and answers the bytes to write, or the error body of a refusal.
    Write {
        text: String,
        paste: bool,
        cids: Vec<String>,
        reply: oneshot::Sender<Result<Vec<u8>, Value>>,
    },
    /// The absolute line number of the first visible row, the visible rows of the screen as text and the cursor, or with `range` the retained rows `(from, count)`
    /// of the primary screen as text; a range outside the retained rows answers the error of the engine.
    Read {
        range: Option<(u64, u32)>,
        reply: oneshot::Sender<Result<Value, String>>,
    },
    /// The attachment of a surface: the engine takes the grid, the bytes that draw the screen of the engine go to `forward`,
    /// and later output goes to `forward` until the surface ends.
    Attach {
        columns: u16,
        rows: u16,
        forward: mpsc::Sender<DaemonEvent>,
        reply: oneshot::Sender<Result<(), String>>,
    },
}

/// One owned session.
struct Entry {
    owner: String,
    /// The project root of the owner window, from the envelope of the open.
    root: String,
    /// The creation identifier of the open.
    creation: String,
    /// The plugin whose surface opened the session, from the open, which the `sessions` answer names.
    plugin: String,
    /// The `params` of the open, stored unchanged: an object, or `null` when the open sent `null`.
    params: Value,
    /// The program status of the session, shared with its feed task and with the surface that shows it.
    tracker: ProgramTracker,
    pty: String,
    /// The last size that the owner or the attached view set, which the grid of a new attachment uses.
    size: Size,
    port: Option<Arc<dyn SessionPort>>,
    control: Option<mpsc::UnboundedSender<Control>>,
    /// Set by the task of the session when the shell or program of the session exits.
    exited: Arc<AtomicBool>,
    ended: bool,
    /// The surface that shows the session and its command channel, while that surface is attached.
    shown_by: Option<(String, mpsc::Sender<Dispatch>)>,
    /// Whether the session started a shell rather than a program (guard::follows_shell_line).
    starts_shell: bool,
    /// The connection of the owner that sent the last request of the session: the events of the session go there.
    sink: SinkCell,
    /// The last program state of the session, which the `sessions` answer lists.
    program: ProgramCell,
    /// The connection that watches the screen of the session, if one does.
    watch: WatchCell,
    /// Whether the open deferred the start of the process (core docs/spec/persistent-services.md#owned-session-messages).
    deferred: bool,
    /// The launch of a deferred session that has not started, with the env of its open, which stays in memory only.
    pending: Option<ShellRequest>,
}

/// The owned sessions of one persistent service. Its entries outlive each connection, so a restored owner reattaches.
#[derive(Default)]
pub struct OwnedSessions {
    entries: HashMap<String, Entry>,
    by_creation: HashMap<(String, String), String>,
}

impl OwnedSessions {
    /// The open sessions as the entries of the `sessions` answer, `{session, surface, root, creation, size, plugin, program, params,
    /// deferred, started}`, ordered by session (core docs/spec/persistent-services.md#owned-sessions). A deferred session that has
    /// not started is listed with `started` false; a session whose shell or program ended is not listed.
    pub(crate) async fn list(&mut self, log: &Events) -> Vec<Value> {
        let mut listed = Vec::new();
        for (session, entry) in &mut self.entries {
            settle(entry, log).await;
            let started = entry.pending.is_none();
            match program_ended(entry) {
                _ if !started && !entry.ended => {}
                Ok(true) => continue,
                Ok(false) => {}
                // The session is listed, because its end is not known.
                Err(error) => log.record_error(
                    "owned session",
                    format!("session {session}: the end of the session was not read: {error}"),
                ),
            }
            listed.push(json!({
                "session": session,
                "surface": entry.owner,
                "root": entry.root,
                "creation": entry.creation,
                "size": {"width": entry.size.width, "height": entry.size.height, "scale": entry.size.scale},
                "plugin": entry.plugin,
                "program": *entry
                    .program
                    .lock()
                    // default: the state is one value that each holder replaces whole, so a panic of another holder
                    // leaves it consistent.
                    .unwrap_or_else(|error| error.into_inner()),
                "params": entry.params,
                "deferred": entry.deferred,
                "started": started,
            }));
        }
        listed.sort_by(|a, b| a["session"].as_str().cmp(&b["session"].as_str()));
        listed
    }
}

/// The result of an attachment: the PTY session, its grid, and the events that the attached surface receives.
pub(crate) struct Attached {
    /// The port that opened the PTY session: the session port keeps the sessions of its own port only.
    pub port: Arc<dyn SessionPort>,
    pub pty: String,
    pub columns: u16,
    pub rows: u16,
    pub events: mpsc::Receiver<DaemonEvent>,
    /// Whether the session started a shell rather than a program (guard::follows_shell_line).
    pub starts_shell: bool,
    /// The program status of the session, which the attached surface reads and draws.
    pub program: ProgramTracker,
}

/// Whether a request body is an owned-session request: an `open` with an object `session`, a `resize` or `end` with a
/// `session`, or a `start`, `env`, `input`, `paste`, `read` or `watch` with a text `session`.
pub fn is_request(body: &Value) -> bool {
    match body.get("operation").and_then(Value::as_str) {
        Some("open") => body.get("session").is_some_and(Value::is_object),
        Some("resize" | "end") => body.get("session").is_some(),
        Some("start" | "env") => body.get("session").is_some_and(Value::is_string),
        Some("input" | "paste" | "read" | "watch") => {
            body.get("session").is_some_and(Value::is_string)
        }
        _ => false,
    }
}

/// The sender of an owned-session request: the owner surface, the correlation identifiers of the request, and the connection
/// that its events go to.
pub(crate) struct Request<'a> {
    pub owner: &'a str,
    /// The project root of the envelope, which an `open` records for the `sessions` answer.
    pub root: Option<&'a str>,
    pub cids: &'a [String],
    pub output: &'a OutputSink,
}

/// Answers an owned-session request and returns the reply body.
pub(crate) async fn answer(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    request: &Request<'_>,
    body: &Value,
    engine_factory: &EngineFactory,
    session_port_factory: &SessionPortFactory,
    log: &Events,
) -> Value {
    let Request {
        owner,
        cids,
        output,
        ..
    } = *request;
    let result = match body.get("operation").and_then(Value::as_str) {
        Some("open") => {
            open(
                sessions,
                request,
                body,
                engine_factory,
                session_port_factory,
                log,
            )
            .await
        }
        Some("start") => {
            start(
                sessions,
                owner,
                body,
                output,
                engine_factory,
                session_port_factory,
                log,
            )
            .await
        }
        Some("env") => add_env(sessions, owner, body, log).await,
        Some("resize") => resize(sessions, owner, body, log, output).await,
        Some("end") => end(sessions, owner, body, log, output).await,
        Some("input") => write_text(sessions, owner, cids, body, false, log, output).await,
        Some("paste") => write_text(sessions, owner, cids, body, true, log, output).await,
        Some("read") => read(sessions, owner, body, log).await,
        Some("watch") => watch(sessions, owner, body, log, output).await,
        _ => Err("owned session request has no known operation".to_string()),
    };
    match result {
        Ok(reply) => reply,
        Err(error) => {
            log.record_error("owned session", &error);
            json!({"error": error})
        }
    }
}

fn session_member(body: &Value) -> Result<String, String> {
    body.get("session")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "owned session request names no session".to_string())
}

/// The launch request of an owned session. Its `params` take the fields of the terminal `open` request.
fn launch_request(owner: &str, params: &Value) -> Result<ShellRequest, String> {
    if !params.is_object() {
        return Err("open params must be an object".to_string());
    }
    let (shell, program, args) = open_launch(params)?;
    let directory = match params.get("directory") {
        None => None,
        Some(Value::String(directory)) if std::path::Path::new(directory).is_absolute() => {
            Some(directory.clone())
        }
        Some(_) => return Err("open directory must be an absolute path".to_string()),
    };
    Ok(ShellRequest {
        shell,
        program,
        args,
        directory,
        surface: owner.to_string(),
        env: SessionEnv::default(),
        browser: parse_browser(params.get("browser"))?,
    })
}

/// Records the end of a session whose shell or program has exited: the session is ended, its port is released and no
/// later request reaches it.
async fn settle(entry: &mut Entry, log: &Events) {
    if entry.ended || !entry.exited.load(Ordering::Acquire) {
        return;
    }
    entry.ended = true;
    entry.control = None;
    entry.shown_by = None;
    release_watch(&entry.watch);
    if let Some(port) = entry.port.take()
        && let Err(error) = port.close(&entry.pty).await
    {
        log.record_error(
            "owned session",
            format!("session {}: close after exit failed: {error}", entry.pty),
        );
    }
}

/// Whether the shell or program of a session ended: the session is settled as ended, or its port reaped its child. The port
/// closes the master and the writer of the session after it reaped the child and before the end event of the session reaches
/// the task of the session, which settles the end, so the reaping is the first fact of the end
/// (docs/spec/vt-core.md#owned-session-operations).
fn program_ended(entry: &Entry) -> Result<bool, String> {
    match &entry.port {
        Some(port) if !entry.ended => port.child_reaped(&entry.pty),
        _ => Ok(true),
    }
}

/// Returns the entry of a session after its end is settled. A missing session and an ended one are both not open.
async fn open_entry<'a>(
    table: &'a mut OwnedSessions,
    session: &str,
    log: &Events,
) -> Result<&'a mut Entry, String> {
    let entry = table
        .entries
        .get_mut(session)
        .ok_or_else(|| format!("session {session} is not open"))?;
    settle(entry, log).await;
    if entry.pending.is_some() && !entry.ended {
        return Err(format!("session {session} is not started"));
    }
    if program_ended(entry)? {
        return Err(format!("session {session} is not open"));
    }
    Ok(entry)
}

/// The answer to a failed port operation of a session that `open_entry` found open: `session <id> is not open` when the port
/// reaped the child of the session meanwhile, because the master and the writer of a session close at the end of its child
/// (`program_ended`), and `failure` otherwise.
fn port_failure(port: &dyn SessionPort, pty: &str, session: &str, failure: String) -> String {
    match port.child_reaped(pty) {
        Ok(true) => format!("session {session} is not open"),
        Ok(false) => failure,
        Err(error) => format!("{failure}; the end of the session was not read: {error}"),
    }
}

async fn open(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    request: &Request<'_>,
    body: &Value,
    engine_factory: &EngineFactory,
    session_port_factory: &SessionPortFactory,
    log: &Events,
) -> Result<Value, String> {
    let Request {
        owner,
        root,
        output,
        ..
    } = *request;
    let creation = body
        .get("session")
        .and_then(|session| session.get("creation"))
        .and_then(Value::as_str)
        .filter(|creation| !creation.is_empty())
        .ok_or_else(|| "open session requires a non-empty creation".to_string())?
        .to_string();
    let plugin = body
        .get("plugin")
        .and_then(Value::as_str)
        .filter(|plugin| !plugin.is_empty())
        .ok_or_else(|| "open session requires a non-empty plugin".to_string())?
        .to_string();
    let root = root
        .filter(|root| !root.is_empty())
        .ok_or_else(|| "open session requires a non-empty root".to_string())?
        .to_string();
    let size = parse_size(body.get("size"))?;
    // default: an absent params member is {} and a null params is {} too; both start the login shell, as the spec states. The
    // stored params keep the value that the open sent (null stays null), and only the launch takes the default shell.
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));
    let mut launch = if params.is_null() {
        json!({})
    } else {
        params.clone()
    };
    if launch.is_object() && launch.get("program").is_none() && launch.get("shell").is_none() {
        launch["shell"] = json!("login");
    }
    let mut request = launch_request(owner, &launch)?;
    request.env = parse_env(body.get("env"))?;
    let deferred = match body.get("deferred") {
        None => false,
        Some(Value::Bool(deferred)) => *deferred,
        Some(_) => return Err("open deferred must be a boolean".to_string()),
    };
    let mut table = sessions.lock().await;
    if let Some(session) = table
        .by_creation
        .get(&(owner.to_string(), creation.clone()))
        .cloned()
    {
        if let Some(entry) = table.entries.get_mut(&session) {
            *entry.sink.lock().await = Some(output.clone());
        }
        return Ok(json!({"session": session, "creation": creation}));
    }
    // The grid of the size is checked at the open, also for a session whose process starts later.
    let metrics = default_cell_metrics(size.scale)?;
    grid(size, metrics.cell_width, metrics.cell_height)?;
    // A random identifier: a later service process never names a session with the identifier of a session of an earlier
    // one, which a stored layout may still name (core docs/spec/persistent-services.md#owned-session-messages).
    let session = format!("owned-{}", uuid::Uuid::new_v4());
    let mut entry = Entry {
        owner: owner.to_string(),
        root,
        creation: creation.clone(),
        plugin,
        params,
        tracker: Arc::default(),
        pty: String::new(),
        size,
        port: None,
        control: None,
        exited: Arc::new(AtomicBool::new(false)),
        ended: false,
        shown_by: None,
        sink: Arc::new(tokio::sync::Mutex::new(Some(output.clone()))),
        program: Arc::default(),
        watch: Arc::default(),
        starts_shell: request.program.is_none(),
        deferred,
        pending: None,
    };
    if deferred {
        entry.pending = Some(request);
    } else {
        start_entry(
            &mut entry,
            sessions,
            &session,
            &request,
            engine_factory,
            session_port_factory,
            log,
        )
        .await?;
    }
    table.entries.insert(session.clone(), entry);
    table
        .by_creation
        .insert((owner.to_string(), creation.clone()), session.clone());
    Ok(json!({"session": session, "creation": creation}))
}

/// Starts the process of `entry` with `request` at the last size of the session, and the task that feeds its engine.
async fn start_entry(
    entry: &mut Entry,
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    session: &str,
    request: &ShellRequest,
    engine_factory: &EngineFactory,
    session_port_factory: &SessionPortFactory,
    log: &Events,
) -> Result<(), String> {
    let metrics = default_cell_metrics(entry.size.scale)?;
    let (columns, rows) = grid(entry.size, metrics.cell_width, metrics.cell_height)?;
    let mut engine = engine_factory();
    engine.resize(columns, rows);
    engine.set_cell_metrics(
        metrics.cell_width.round() as u16,
        metrics.cell_height.round() as u16,
    )?;
    let port = session_port_factory();
    let events = port.get_events().await;
    let pty = port
        .open(request, columns, rows)
        .await
        .map_err(|error| format!("open failed: {error}"))?;
    let (control_tx, control_rx) = mpsc::unbounded_channel();
    tokio::spawn(feed_engine(
        events,
        engine,
        pty.clone(),
        control_rx,
        Arc::clone(&entry.exited),
        log.clone(),
        FeedContext {
            table: Arc::clone(sessions),
            port: Arc::clone(&port),
            session: session.to_string(),
            owner: entry.owner.clone(),
            sink: Arc::clone(&entry.sink),
            program: Arc::clone(&entry.program),
            tracker: Arc::clone(&entry.tracker),
            watch: Arc::clone(&entry.watch),
            starts_shell: request.program.is_none(),
            grid: (columns, rows),
        },
    ));
    entry.pty = pty;
    entry.port = Some(port);
    entry.control = Some(control_tx);
    entry.starts_shell = request.program.is_none();
    Ok(())
}

/// Answers a `start` of the owner: the process of a deferred session starts with the launch and the env of its open
/// (core docs/spec/persistent-services.md#owned-session-messages). A session that the open did not defer is refused with
/// `session is not deferred`, and one that started with `session already started`, without a second process.
async fn start(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    owner: &str,
    body: &Value,
    output: &OutputSink,
    engine_factory: &EngineFactory,
    session_port_factory: &SessionPortFactory,
    log: &Events,
) -> Result<Value, String> {
    let session = session_member(body)?;
    let mut table = sessions.lock().await;
    let Some(entry) = table.entries.get_mut(&session) else {
        return Err(format!("session {session} is not open"));
    };
    if entry.owner != owner {
        return Err(format!("surface {owner} does not own session {session}"));
    }
    settle(entry, log).await;
    if entry.ended {
        return Err(format!("session {session} is not open"));
    }
    if !entry.deferred {
        return Err("session is not deferred".to_string());
    }
    let Some(request) = entry.pending.take() else {
        return Err("session already started".to_string());
    };
    *entry.sink.lock().await = Some(output.clone());
    if let Err(error) = start_entry(
        entry,
        sessions,
        &session,
        &request,
        engine_factory,
        session_port_factory,
        log,
    )
    .await
    {
        // The session stays deferred, so a later start tries again with the same launch.
        entry.pending = Some(request);
        return Err(error);
    }
    Ok(json!({"session": session}))
}

/// Answers an `env` of the owner: the variables join the env of a deferred session that has not started, each replacing a variable
/// of the same name of the open or an earlier `env`, and the start gives them to the process (docs/spec/vt-core.md#owned-session-operations).
/// The `env` is checked first, then the session in the order of core, and a refused request changes nothing. The values stay in the
/// memory of the launch, and no refusal names one.
async fn add_env(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    owner: &str,
    body: &Value,
    log: &Events,
) -> Result<Value, String> {
    let session = session_member(body)?;
    let added = parse_added_env(body.get("env"))?;
    let mut table = sessions.lock().await;
    let Some(entry) = table.entries.get_mut(&session) else {
        return Err(format!("session {session} is not open"));
    };
    if entry.owner != owner {
        return Err(format!("surface {owner} does not own session {session}"));
    }
    settle(entry, log).await;
    if entry.ended {
        return Err(format!("session {session} is not open"));
    }
    if !entry.deferred {
        return Err("session is not deferred".to_string());
    }
    let Some(request) = entry.pending.as_mut() else {
        return Err("session already started".to_string());
    };
    for (name, value) in added.0 {
        request.env.0.retain(|(kept, _)| *kept != name);
        request.env.0.push((name, value));
    }
    Ok(json!({"session": session}))
}

async fn resize(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    owner: &str,
    body: &Value,
    log: &Events,
    output: &OutputSink,
) -> Result<Value, String> {
    let session = session_member(body)?;
    let size = parse_size(body.get("size"))?;
    let size_value = body
        .get("size")
        .cloned()
        .ok_or_else(|| "size width, height and scale must be positive numbers".to_string())?;
    let mut table = sessions.lock().await;
    // A deferred session that has not started keeps the size, at which its start opens the process.
    if let Some(entry) = table.entries.get_mut(&session)
        && entry.pending.is_some()
        && !entry.ended
    {
        if entry.owner != owner {
            return Err(format!("surface {owner} does not own session {session}"));
        }
        let metrics = default_cell_metrics(size.scale)?;
        grid(size, metrics.cell_width, metrics.cell_height)?;
        *entry.sink.lock().await = Some(output.clone());
        entry.size = size;
        return Ok(json!({"session": session, "size": size_value}));
    }
    let entry = open_entry(&mut table, &session, log).await?;
    if entry.owner != owner {
        return Err(format!("surface {owner} does not own session {session}"));
    }
    *entry.sink.lock().await = Some(output.clone());
    entry.size = size;
    if let Some((_, shown)) = entry.shown_by.clone() {
        // The attached surface holds the grid: it recomputes the grid from the size with its own metrics.
        drop(table);
        let sent = shown.send(session_resize(size)).await;
        if sent.is_err() {
            let mut table = sessions.lock().await;
            if let Some(entry) = table.entries.get_mut(&session) {
                entry.shown_by = None;
            }
        }
        return Ok(json!({"session": session, "size": size_value}));
    }
    let metrics = default_cell_metrics(size.scale)?;
    let (columns, rows) = grid(size, metrics.cell_width, metrics.cell_height)?;
    let port = entry
        .port
        .clone()
        .ok_or_else(|| format!("session {session} is not open"))?;
    port.resize(&entry.pty, columns, rows)
        .await
        .map_err(|error| {
            port_failure(
                port.as_ref(),
                &entry.pty,
                &session,
                format!("resize failed: {error}"),
            )
        })?;
    let control = entry
        .control
        .as_ref()
        .ok_or_else(|| format!("session {session} is not open"))?;
    control
        .send(Control::Resize(columns, rows))
        .map_err(|_| format!("resize failed: the task of session {session} has ended"))?;
    Ok(json!({"session": session, "size": size_value}))
}

async fn end(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    owner: &str,
    body: &Value,
    log: &Events,
    output: &OutputSink,
) -> Result<Value, String> {
    let session = session_member(body)?;
    let mut table = sessions.lock().await;
    let Some(entry) = table.entries.get_mut(&session) else {
        return Err(format!("session {session} is not open"));
    };
    if entry.owner != owner {
        return Err(format!("surface {owner} does not own session {session}"));
    }
    *entry.sink.lock().await = Some(output.clone());
    settle(entry, log).await;
    if entry.ended {
        return Ok(json!({"session": session, "ended": true}));
    }
    // A deferred session that has not started holds no process: its end drops the launch and its env.
    if entry.pending.take().is_some() {
        entry.ended = true;
        return Ok(json!({"session": session, "ended": true}));
    }
    let port = entry
        .port
        .clone()
        .ok_or_else(|| format!("session {session} is not open"))?;
    port.close(&entry.pty)
        .await
        .map_err(|error| format!("end failed: {error}"))?;
    entry.ended = true;
    entry.port = None;
    entry.shown_by = None;
    release_watch(&entry.watch);
    // Dropping the sender ends the task of the session.
    entry.control = None;
    Ok(json!({"session": session, "ended": true}))
}

/// Answers an `input` (`paste` false) or a `paste` of the owner: the task judges the text as the input of a surface does
/// (guard.rs), the bytes are written to the PTY, and the reply is sent when the write completes. A refusal of the guard
/// writes nothing and answers its error body.
async fn write_text(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    owner: &str,
    cids: &[String],
    body: &Value,
    paste: bool,
    log: &Events,
    output: &OutputSink,
) -> Result<Value, String> {
    let operation = if paste { "paste" } else { "input" };
    let session = session_member(body)?;
    let text = body
        .get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{operation} requires text string"))?;
    let (control, port, pty) = {
        let mut table = sessions.lock().await;
        let entry = open_entry(&mut table, &session, log).await?;
        if entry.owner != owner {
            return Err(format!("surface {owner} does not own session {session}"));
        }
        *entry.sink.lock().await = Some(output.clone());
        let control = entry
            .control
            .clone()
            .ok_or_else(|| format!("session {session} is not open"))?;
        let port = entry
            .port
            .clone()
            .ok_or_else(|| format!("session {session} is not open"))?;
        (control, port, entry.pty.clone())
    };
    let (reply, judged) = oneshot::channel();
    control
        .send(Control::Write {
            text: text.to_string(),
            paste,
            cids: cids.to_vec(),
            reply,
        })
        .map_err(|_| format!("session {session} is not open"))?;
    let bytes = match judged
        .await
        .map_err(|_| format!("session {session} is not open"))?
    {
        Ok(bytes) => bytes,
        Err(refusal) => return Ok(refusal),
    };
    if bytes.is_empty() {
        return Ok(json!({"session": session}));
    }
    let failed = |error| {
        port_failure(
            port.as_ref(),
            &pty,
            &session,
            format!("{operation} failed: {error}"),
        )
    };
    let completion = port
        .write(&pty, crate::pty::WriteOrigin::Person, Arc::from(bytes))
        .await
        .map_err(failed)?;
    completion
        .await
        .map_err(|_| WRITE_LOST.to_string())?
        .map_err(failed)?;
    Ok(json!({"session": session}))
}

/// The result of a write whose session ended before the write completed.
const WRITE_LOST: &str = "the session ended before the write completed";

/// The range of a `read` with `from` and `count`, bounded as the `from` and `count` of `screen.read`: both together, `from`
/// an integer of 0 or more and `count` an integer from 1 to SCREEN_ROWS_COUNT_MAX; None without both.
fn read_range(body: &Value) -> Result<Option<(u64, u32)>, String> {
    match (body.get("from"), body.get("count")) {
        (None, None) => Ok(None),
        (None, Some(_)) => Err("read count requires from".to_string()),
        (Some(from), count) => {
            let from = from.as_u64();
            let count = count
                .and_then(Value::as_u64)
                // silent: a count that does not fit is refused by the error that follows.
                .and_then(|count| u32::try_from(count).ok())
                .filter(|count| (1..=SCREEN_ROWS_COUNT_MAX).contains(count));
            match (from, count) {
                (Some(from), Some(count)) => Ok(Some((from, count))),
                _ => Err(format!(
                    "read requires an integer from and a count from 1 to {SCREEN_ROWS_COUNT_MAX}"
                )),
            }
        }
    }
}

/// Answers a `read` of the owner: the absolute line number `from` of the first visible row, the visible rows of the screen
/// as text, the cells of each of those rows and the cursor, zero-based, as `{row, column}`, or
/// with `from` and `count` the retained rows `{from, count, rows}` of the primary screen as text.
async fn read(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    owner: &str,
    body: &Value,
    log: &Events,
) -> Result<Value, String> {
    let session = session_member(body)?;
    let range = read_range(body)?;
    let control = {
        let mut table = sessions.lock().await;
        let entry = open_entry(&mut table, &session, log).await?;
        if entry.owner != owner {
            return Err(format!("surface {owner} does not own session {session}"));
        }
        entry
            .control
            .clone()
            .ok_or_else(|| format!("session {session} is not open"))?
    };
    let (reply, answer) = oneshot::channel();
    control
        .send(Control::Read { range, reply })
        .map_err(|_| format!("session {session} is not open"))?;
    answer
        .await
        .map_err(|_| format!("session {session} is not open"))?
}

/// Answers a `watch` of the owner: `enabled` true registers the screen notifications of the session on the connection of the
/// request, and false releases them (core docs/spec/persistent-services.md#owned-session-messages). The reply is
/// `{session, watching}`; a watch with the value that the session already has changes nothing.
async fn watch(
    sessions: &Arc<tokio::sync::Mutex<OwnedSessions>>,
    owner: &str,
    body: &Value,
    log: &Events,
    output: &OutputSink,
) -> Result<Value, String> {
    let session = session_member(body)?;
    let enabled = body
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| "watch requires boolean enabled".to_string())?;
    let mut table = sessions.lock().await;
    // A deferred session that has not started holds the registration for the task that its start begins.
    let entry = match table.entries.get_mut(&session) {
        Some(entry) if entry.pending.is_some() && !entry.ended => entry,
        _ => open_entry(&mut table, &session, log).await?,
    };
    if entry.owner != owner {
        return Err(format!("surface {owner} does not own session {session}"));
    }
    *entry.sink.lock().await = Some(output.clone());
    let mut watch = entry
        .watch
        .lock()
        // default: the registration is one value that each holder replaces whole, so a panic of another holder leaves it
        // consistent.
        .unwrap_or_else(|error| error.into_inner());
    if enabled {
        *watch = Some(output.clone());
    } else if watch
        .as_ref()
        .is_some_and(|watching| watching.same_connection(output))
    {
        *watch = None;
    }
    Ok(json!({"session": session, "watching": enabled}))
}

/// Releases the screen notifications of a session.
fn release_watch(watch: &WatchCell) {
    // default: the registration is one value that each holder replaces whole, so a panic of another holder leaves it
    // consistent.
    *watch.lock().unwrap_or_else(|error| error.into_inner()) = None;
}

/// Sends `session.screen` to the connection that watches the screen of the session, after an output that the engine applied or
/// a change of its grid. A session without a registration prepares nothing, and a registration whose connection ended is
/// released.
async fn notify_screen(context: &FeedContext, log: &Events) {
    let watching = context
        .watch
        .lock()
        // default: the registration is one value that each holder replaces whole, so a panic of another holder leaves it
        // consistent.
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    let Some(watching) = watching else {
        return;
    };
    if !watching.attached().await {
        let mut watch = context
            .watch
            .lock()
            // default: the registration is one value that each holder replaces whole, so a panic of another holder leaves
            // it consistent.
            .unwrap_or_else(|error| error.into_inner());
        if watch
            .as_ref()
            .is_some_and(|current| current.same_connection(&watching))
        {
            *watch = None;
        }
        return;
    }
    let session = &context.session;
    let line =
        json!({"surface": context.owner, "body": {"event": "session.screen", "session": session}});
    if watching.send(line.to_string()).await.is_err() {
        log.record_error(
            "owned session",
            format!("session {session}: the session.screen event was not delivered"),
        );
    }
}

/// Attaches a surface to an open session. The surface takes the output, the grid and the input of the session; the grid is
/// the size of the session in the cells of `metrics`, the cell size of the surface, or of the default font when the surface
/// has none. `surface` is the name of the surface and `commands` its command channel, which receives the sizes of the owner.
/// The port of the attachment applies each resize of the PTY to the engine of the session as well.
pub(crate) async fn attach(
    sessions: &tokio::sync::Mutex<OwnedSessions>,
    session: &str,
    surface: &str,
    metrics: Option<(f32, f32)>,
    commands: mpsc::Sender<Dispatch>,
    log: &Events,
) -> Result<Attached, String> {
    let mut table = sessions.lock().await;
    let entry = open_entry(&mut table, session, log).await?;
    if let Some((shown, channel)) = &entry.shown_by
        && !channel.is_closed()
    {
        return Err(format!("session {session} is shown by surface {shown}"));
    }
    let (cell_width, cell_height) = match metrics {
        Some(metrics) => metrics,
        None => {
            let metrics = default_cell_metrics(entry.size.scale)?;
            (metrics.cell_width, metrics.cell_height)
        }
    };
    let (columns, rows) = grid(entry.size, cell_width, cell_height)?;
    let port = entry
        .port
        .clone()
        .ok_or_else(|| format!("session {session} is not open"))?;
    port.resize(&entry.pty, columns, rows)
        .await
        .map_err(|error| {
            port_failure(
                port.as_ref(),
                &entry.pty,
                session,
                format!("attach failed: {error}"),
            )
        })?;
    let control = entry
        .control
        .clone()
        .ok_or_else(|| format!("session {session} is not open"))?;
    let (forward, events) = crate::pty::output_channel();
    let (reply, answer) = oneshot::channel();
    control
        .send(Control::Attach {
            columns,
            rows,
            forward,
            reply,
        })
        .map_err(|_| format!("session {session} is not open"))?;
    answer
        .await
        .map_err(|_| format!("session {session} is not open"))??;
    entry.shown_by = Some((surface.to_string(), commands));
    Ok(Attached {
        port: Arc::new(AttachedPort {
            port,
            control: control.clone(),
        }),
        pty: entry.pty.clone(),
        columns,
        rows,
        events,
        starts_shell: entry.starts_shell,
        program: entry.tracker.clone(),
    })
}

/// The port of an attached surface: the port of the session, whose resize also sets the grid of the engine of the session,
/// so the engine of the session holds the grid of the PTY while a surface sets it.
struct AttachedPort {
    port: Arc<dyn SessionPort>,
    control: mpsc::UnboundedSender<Control>,
}

#[async_trait]
impl SessionPort for AttachedPort {
    async fn open(&self, request: &ShellRequest, cols: u16, rows: u16) -> Result<String, String> {
        self.port.open(request, cols, rows).await
    }
    async fn write(
        &self,
        session_id: &str,
        origin: crate::pty::WriteOrigin,
        data: Arc<[u8]>,
    ) -> Result<crate::pty::WriteCompletion, String> {
        self.port.write(session_id, origin, data).await
    }
    async fn resize(&self, session_id: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.port.resize(session_id, cols, rows).await?;
        self.control
            .send(Control::Resize(cols, rows))
            .map_err(|_| format!("the task of session {session_id} has ended"))
    }
    async fn close(&self, session_id: &str) -> Result<(), String> {
        self.port.close(session_id).await
    }
    async fn pty_measurement(
        &self,
        session_id: &str,
    ) -> Result<crate::pty::PtyMeasurement, String> {
        self.port.pty_measurement(session_id).await
    }
    async fn get_events(&self) -> mpsc::Receiver<DaemonEvent> {
        self.port.get_events().await
    }
    fn processes(&self, session_id: &str) -> Result<Processes, String> {
        self.port.processes(session_id)
    }
    fn process_surface(&self, pid: u32) -> Result<Option<crate::pty::SurfaceProcess>, String> {
        self.port.process_surface(pid)
    }
    fn child_reaped(&self, session_id: &str) -> Result<bool, String> {
        self.port.child_reaped(session_id)
    }
    fn session_ended(&self, session_id: &str) -> Result<bool, String> {
        self.port.session_ended(session_id)
    }
}

/// The plain text of a row of cells, as `screen_text` reads the rows of the viewport.
fn row_text(row: &[crate::protocol::Cell]) -> String {
    let text: String = row
        .iter()
        .filter(|cell| cell.width != 0)
        // default: a cell without a character is blank, as screen_text reads it.
        .map(|cell| cell.ch.as_deref().unwrap_or(" "))
        .collect();
    text.trim_end().to_string()
}

/// The bytes that draw the screen of `engine` in an engine of the same grid that has received no output: the retained rows
/// of the primary screen, the kept rows and the screen of the alternate screen while it is active, the cursor and the modes
/// of the engine (docs/spec/vt-core.md#owned-session-operations). A row is written as its cells with their colors,
/// attributes and links, so the receiving engine holds the cells of the session; the wrap of a row into the next row, the
/// scroll region, the character sets, the tab stops and the attributes of the next output of the program are not part of
/// the cells and are not written.
pub fn screen_bytes(engine: &mut dyn Engine) -> Result<Vec<u8>, String> {
    let screen = engine.screen();
    let modes = engine.modes();
    let mut out = Vec::new();
    let primary = engine.primary_retained();
    let count = u32::try_from(primary.end - primary.start).map_err(|_| {
        format!(
            "the primary screen retains {} rows",
            primary.end - primary.start
        )
    })?;
    let rows = if count == 0 {
        Vec::new()
    } else {
        engine.screen_rows(RowScreen::Primary, primary.start, count)?
    };
    write_rows(&mut out, &rows);
    if screen.alternate.active {
        out.extend_from_slice(b"\x1b[?1049h");
        let kept = screen.alternate.history as u64;
        let count = u32::try_from(kept + u64::from(screen.rows))
            .map_err(|_| format!("the alternate screen keeps {kept} rows"))?;
        let rows = engine.screen_rows(RowScreen::Alternate, screen.alternate.dropped, count)?;
        write_rows(&mut out, &rows);
    }
    let cursor = &screen.cursor;
    out.extend_from_slice(format!("\x1b[{};{}H", cursor.row + 1, cursor.col + 1).as_bytes());
    let shape = match (cursor.shape, cursor.blinking) {
        (CursorShape::Underline, true) => Some(3),
        (CursorShape::Underline, false) => Some(4),
        (CursorShape::Beam, true) => Some(5),
        (CursorShape::Beam, false) => Some(6),
        (CursorShape::Block | CursorShape::HollowBlock, true) => Some(1),
        (CursorShape::Block | CursorShape::HollowBlock, false) => Some(2),
        // A hidden cursor is written as the reset of the visible cursor mode below.
        (CursorShape::Hidden, _) => None,
    };
    if let Some(shape) = shape {
        out.extend_from_slice(format!("\x1b[{shape} q").as_bytes());
    }
    let visible = cursor.visible && cursor.shape != CursorShape::Hidden;
    for (mode, on) in [
        (25, visible),
        (1, modes.app_cursor),
        (2004, modes.bracketed_paste),
        (1000, modes.mouse_click),
        (1002, modes.mouse_drag),
        (1003, modes.mouse_motion),
        (1004, modes.focus_in_out),
        (1005, modes.utf8_mouse),
        (1006, modes.sgr_mouse),
        (1007, modes.alternate_scroll),
    ] {
        out.extend_from_slice(format!("\x1b[?{mode}{}", if on { 'h' } else { 'l' }).as_bytes());
    }
    out.extend_from_slice(if modes.app_keypad { b"\x1b=" } else { b"\x1b>" });
    Ok(out)
}

/// Writes rows from the top of a screen: each row as its cells, the rows separated by a carriage return and a line feed, so
/// that the rows past the last row of the screen move into the history.
fn write_rows(out: &mut Vec<u8>, rows: &[Vec<crate::protocol::Cell>]) {
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            out.extend_from_slice(b"\r\n");
        }
        let mut pen: Option<String> = None;
        let mut link: Option<&str> = None;
        for cell in row.iter().filter(|cell| cell.width != 0) {
            let sgr = cell_sgr(cell);
            if pen.as_deref() != Some(sgr.as_str()) {
                out.extend_from_slice(sgr.as_bytes());
                pen = Some(sgr);
            }
            if link != cell.link.as_deref() {
                link = cell.link.as_deref();
                // default: a cell without a link ends the link of the cells before it with an empty URI.
                out.extend_from_slice(format!("\x1b]8;;{}\x1b\\", link.unwrap_or("")).as_bytes());
            }
            // default: a cell without a character is blank, as screen_text reads it.
            out.extend_from_slice(cell.ch.as_deref().unwrap_or(" ").as_bytes());
        }
        if link.is_some() {
            out.extend_from_slice(b"\x1b]8;;\x1b\\");
        }
        out.extend_from_slice(b"\x1b[0m");
    }
}

/// The select graphic rendition sequence that sets the colors and attributes of a cell from the default rendition.
fn cell_sgr(cell: &crate::protocol::Cell) -> String {
    let mut sgr = String::from("\x1b[0");
    for (on, code) in [
        (cell.bold, ";1"),
        (cell.dim, ";2"),
        (cell.italic, ";3"),
        (cell.underline, ";4"),
        (cell.inverse, ";7"),
    ] {
        if on {
            sgr.push_str(code);
        }
    }
    if let Some(crate::protocol::Rgb([red, green, blue])) = cell.fg {
        sgr.push_str(&format!(";38;2;{red};{green};{blue}"));
    }
    if let Some(crate::protocol::Rgb([red, green, blue])) = cell.bg {
        sgr.push_str(&format!(";48;2;{red};{green};{blue}"));
    }
    sgr.push('m');
    sgr
}

/// Feeds the output of one PTY session to its engine until the session ends, and forwards it to the attached surface while
/// one is attached. The engine of the session answers the queries of its program while no surface is attached, and its
/// events give the program status of the session; a surface that attaches receives the bytes that draw the screen of the
/// engine (`screen_bytes`) as `DaemonEvent::Replay`, which that surface shows without answering.
async fn feed_engine(
    mut events: mpsc::Receiver<DaemonEvent>,
    mut engine: Box<dyn Engine>,
    pty: String,
    mut control: mpsc::UnboundedReceiver<Control>,
    exited: Arc<AtomicBool>,
    log: Events,
    mut context: FeedContext,
) {
    let table = Arc::clone(&context.table);
    let mut forward: Option<mpsc::Sender<DaemonEvent>> = None;
    let program = Arc::clone(&context.tracker);
    let mut line_guard = guard::LineGuard::default();
    let mut shell_state = crate::shell_state::ShellStateTracker::default();
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(DaemonEvent::Output { session_id, data }) if session_id == pty => {
                    engine.feed(&data);
                    let events = engine.drain_events();
                    for event in &events {
                        if let EngineEvent::ShellState { marker, params } = event
                            && let Err(reason) = shell_state.apply(&pty, *marker, params)
                        {
                            log.record_error("owned session", format!("session {pty}: {reason}"));
                        }
                    }
                    // The engine of the session answers the queries of its program while no surface shows it, in the order of
                    // their bytes, as the engine of a surface does; an attached surface answers the output that it receives.
                    if !forward.as_ref().is_some_and(|sender| !sender.is_closed()) {
                        answer_program(&events, &context, &pty, &log).await;
                    }
                    follow_program(events, &program, &context, &pty, &log, forward.as_ref()).await;
                    notify_screen(&context, &log).await;
                    if let Some(sender) = &forward
                        && sender.send(DaemonEvent::Output { session_id, data }).await.is_err()
                    {
                        forward = None;
                    }
                }
                Some(DaemonEvent::Exit { session_id }) if session_id == pty => {
                    exited.store(true, Ordering::Release);
                    tokio::spawn(notify_ended(table.clone(), context.session.clone(), log.clone()));
                    if let Some(sender) = &forward {
                        // default: a send fails only after the attached surface ended, which detaches it, and an ended surface
                        // has no use for the event.
                        let _ = sender.send(DaemonEvent::Exit { session_id }).await;
                    }
                    break;
                }
                Some(DaemonEvent::Error { session_id, error }) if session_id == pty => {
                    log.record_error("owned session", format!("session {pty}: {error}"));
                    if let Some(sender) = &forward {
                        // default: a send fails only after the attached surface ended, which detaches it, and an ended surface
                        // has no use for the event.
                        let _ = sender.send(DaemonEvent::Error { session_id, error }).await;
                    }
                }
                Some(DaemonEvent::InputHeld { session_id, queued, held }) if session_id == pty => {
                    if let Some(sender) = &forward {
                        // default: a send fails only after the attached surface ended, which detaches it, and an ended surface
                        // has no use for the event.
                        let _ = sender.send(DaemonEvent::InputHeld { session_id, queued, held }).await;
                    }
                }
                Some(_) => {}
                None => {
                    exited.store(true, Ordering::Release);
                    tokio::spawn(notify_ended(table.clone(), context.session.clone(), log.clone()));
                    break;
                }
            },
            command = control.recv() => match command {
                Some(Control::Resize(columns, rows)) => {
                    engine.resize(columns, rows);
                    if context.grid != (columns, rows) {
                        context.grid = (columns, rows);
                        notify_screen(&context, &log).await;
                    }
                }
                Some(Control::Write { text, paste, cids, reply }) => {
                    let shell_line = guard::follows_shell_line(
                        context.starts_shell,
                        shell_state.current(&pty).state,
                        &engine.modes(),
                    );
                    let judged = judge_input(engine.as_ref(), shell_line, &mut line_guard, &pty, &cids, &text, paste, &log);
                    // default: a reply fails only after the requester stopped waiting, and the requester reports its own end.
                    let _ = reply.send(judged);
                }
                Some(Control::Read { range: None, reply }) => {
                    let screen = engine.screen();
                    // The absolute number of the first visible row in the numbering of the rows of its screen: the kept
                    // rows of the alternate screen while it is active, else the retained rows of the primary screen.
                    let from = if screen.alternate.active {
                        screen.alternate.dropped + screen.alternate.history as u64
                    } else {
                        screen.scrollback.dropped + u64::from(screen.scrollback.history)
                            - u64::from(screen.scrollback.offset)
                    };
                    // `cells` gives each row of `rows` as its cells, in the form of the rows of `screen.rows`, so the owner
                    // tells the style of a text, such as the dim text that a program draws on an empty input line.
                    let body = json!({
                        "from": from,
                        "rows": screen_text(&screen),
                        "cells": screen.lines,
                        "cursor": {"row": screen.cursor.row, "column": screen.cursor.col},
                    });
                    // default: a reply fails only after the requester stopped waiting, and the requester reports its own end.
                    let _ = reply.send(Ok(body));
                }
                Some(Control::Read { range: Some((from, count)), reply }) => {
                    let body = engine.screen_rows(RowScreen::Primary, from, count).map(|rows| {
                        let rows: Vec<String> = rows.iter().map(|row| row_text(row)).collect();
                        json!({"from": from, "count": count, "rows": rows})
                    });
                    // default: a reply fails only after the requester stopped waiting, and the requester reports its own end.
                    let _ = reply.send(body);
                }
                Some(Control::Attach { columns, rows, forward: sender, reply }) => {
                    engine.resize(columns, rows);
                    if context.grid != (columns, rows) {
                        context.grid = (columns, rows);
                        notify_screen(&context, &log).await;
                    }
                    let result = match screen_bytes(engine.as_mut()) {
                        Ok(data) => {
                            let snapshot = DaemonEvent::Replay { session_id: pty.clone(), data };
                            if sender.send(snapshot).await.is_ok() {
                                forward = Some(sender);
                                Ok(())
                            } else {
                                Err("the attached surface ended before the screen of the session".to_string())
                            }
                        }
                        Err(reason) => Err(format!("the screen of session {pty} was not read: {reason}")),
                    };
                    // default: a reply fails only after the requester stopped waiting, and the requester reports its own end.
                    let _ = reply.send(result);
                }
                None => break,
            },
        }
    }
}

/// Sends the event `session.ended` of an owned session to the connection of its owner, with the reason `ended`
/// (core docs/spec/persistent-services.md#owned-sessions). It runs as its own task, so the task of the session never
/// waits for the table while it holds a reply of an attach.
async fn notify_ended(table: Arc<tokio::sync::Mutex<OwnedSessions>>, session: String, log: Events) {
    let target = {
        let table = table.lock().await;
        table
            .entries
            .get(&session)
            .map(|entry| (entry.owner.clone(), Arc::clone(&entry.sink), entry.ended))
    };
    // The owner ended the session with `end`, whose reply it already received; the end of the program that the end closed is no
    // end of the program of its own, so no session.ended follows (core docs/spec/persistent-services.md#owned-sessions). `end`
    // holds the table until it marks the entry, so this read sees the mark.
    if let Some((_, _, true)) = target {
        return;
    }
    let Some((owner, sink, _)) = target else {
        log.record_error(
            "owned session",
            format!("session {session}: the end has no entry"),
        );
        return;
    };
    let sink = sink.lock().await.clone();
    let Some(sink) = sink else {
        log.record_error(
            "owned session",
            format!("session {session}: the owner has no connection for the end"),
        );
        return;
    };
    let line = json!({"surface": owner, "body": {"event": "session.ended", "session": session, "reason": "ended"}});
    if sink.send(line.to_string()).await.is_err() {
        log.record_error(
            "owned session",
            format!("session {session}: the session.ended event was not delivered"),
        );
    }
}

/// What the task of an owned session needs of its entry: the table for the end, the identifiers of the session and its owner,
/// and the connection of the owner for the events.
struct FeedContext {
    table: Arc<tokio::sync::Mutex<OwnedSessions>>,
    /// The port of the PTY session, which takes the answers of the engine to the program.
    port: Arc<dyn SessionPort>,
    session: String,
    owner: String,
    sink: SinkCell,
    /// The last program state of the session, which the task sets before it sends `session.program`.
    program: ProgramCell,
    /// The program status of the session, which the feed task applies and an attached surface reads.
    tracker: ProgramTracker,
    /// The connection that watches the screen of the session, if one does.
    watch: WatchCell,
    /// Whether the session started a shell rather than a program (guard::follows_shell_line).
    starts_shell: bool,
    /// The grid of the engine of the session, `(columns, rows)`, so only a change of it states a change of the screen.
    grid: (u16, u16),
}

/// Judges the text of an `input` or a `paste` as the input of a surface judges its own (guard.rs): on a shell line the guard
/// follows the line and refuses a submission it does not allow, and the refusal writes nothing. A paste is encoded with the
/// bracketed-paste mode of the engine; an input is written as given. Returns the bytes to write, or the error body.
#[allow(clippy::too_many_arguments)]
fn judge_input(
    engine: &dyn Engine,
    shell_line: bool,
    line: &mut guard::LineGuard,
    session: &str,
    cids: &[String],
    text: &str,
    paste: bool,
    log: &Events,
) -> Result<Vec<u8>, Value> {
    if !shell_line {
        *line = guard::LineGuard::default();
    } else {
        let inputs = if paste {
            vec![LineInput::Text(text)]
        } else {
            line_inputs_of_text(text)
        };
        if let Some((rule, reason)) = guard::judge_transaction(log, line, session, cids, &inputs) {
            return Err(json!({"error": "guardRefused", "rule": rule, "reason": reason}));
        }
    }
    if paste {
        encoding::encode_paste(text, &engine.modes())
            .map_err(|reason| json!({"error": "invalidParams", "reason": reason}))
    } else {
        Ok(text.as_bytes().to_vec())
    }
}

/// The keys that a text written as input gives the command line: a carriage return or line feed submits, a delete control
/// deletes, Ctrl-C and Ctrl-U discard, another control character moves or recalls the line (`Other`), and each run of other
/// characters is text.
fn line_inputs_of_text(text: &str) -> Vec<LineInput<'_>> {
    let mut inputs = Vec::new();
    let mut run_start: Option<usize> = None;
    for (index, ch) in text.char_indices() {
        let key = match ch {
            '\r' | '\n' => LineInput::Enter,
            '\u{7f}' | '\u{8}' => LineInput::Backspace,
            '\u{3}' | '\u{15}' => LineInput::Discard,
            ch if ch.is_control() => LineInput::Other,
            _ => {
                run_start.get_or_insert(index);
                continue;
            }
        };
        if let Some(start) = run_start.take() {
            inputs.push(LineInput::Text(&text[start..index]));
        }
        inputs.push(key);
    }
    if let Some(start) = run_start {
        inputs.push(LineInput::Text(&text[start..]));
    }
    inputs
}

/// Writes the answers of the engine to the queries of one output to the program, in the order of the output. A write that
/// fails is reported in the log.
async fn answer_program(events: &[EngineEvent], context: &FeedContext, pty: &str, log: &Events) {
    for event in events {
        let EngineEvent::PtyWrite(bytes) = event else {
            continue;
        };
        let completion = match context
            .port
            .write(
                pty,
                crate::pty::WriteOrigin::Engine,
                Arc::from(bytes.as_slice()),
            )
            .await
        {
            Ok(completion) => completion,
            Err(error) => {
                log.record_error(
                    "owned session",
                    format!("session {pty}: the answer to the program failed: {error}"),
                );
                continue;
            }
        };
        let log = log.clone();
        let pty = pty.to_string();
        tokio::spawn(async move {
            match completion.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => log.record_error(
                    "owned session",
                    format!("session {pty}: the answer to the program failed: {error}"),
                ),
                Err(_) => log.record_error("owned session", format!("session {pty}: {WRITE_LOST}")),
            }
        });
    }
}

/// Applies the engine events of one output to the program status of the session. When the records change, the state that
/// the records give is sent to the owner as `session.program` if it differs from the state sent last (core
/// docs/spec/persistent-services.md#owned-sessions), and is kept for the `sessions` answer. The status is read from the records only, by the one rule of
/// [`program_state`]: records that give no state send the state null when the state sent last was not null.
async fn follow_program(
    events: Vec<EngineEvent>,
    tracker: &ProgramTracker,
    context: &FeedContext,
    pty: &str,
    log: &Events,
    forward: Option<&mpsc::Sender<DaemonEvent>>,
) {
    let FeedContext {
        session,
        owner,
        sink,
        program: state_sent,
        ..
    } = context;
    for event in events {
        // The tracker is locked for the change only, so no lock is held across an await.
        let change = {
            let mut program = tracker
                .lock()
                // default: the tracker changes only inside this lock, so a panic of another holder leaves the records of a
                // whole change.
                .unwrap_or_else(|error| error.into_inner());
            match &event {
                EngineEvent::ShellState { marker, params } => program.mark(pty, *marker, params),
                other => program.apply(pty, other),
            }
        };
        let Some(change) = change else {
            continue;
        };
        for id in &change.evicted {
            log.emit_for(
                Level::Warn,
                "sidecar.vt.program.status.evicted",
                Subject::session(pty, &[]),
                &json!({"id": id, "records": MAX_RECORDS}),
            );
        }
        log.emit_for(
            Level::Info,
            "sidecar.vt.program.status",
            Subject::session(pty, &[]),
            &change.current.to_log_json(),
        );
        // The attached surface receives the change as its own `program.status` event, in the order of the output that caused it.
        if let Some(sender) = forward {
            let mut body = change.current.to_json();
            body["event"] = Value::from("program.status");
            if sender
                .send(DaemonEvent::Program {
                    session_id: pty.to_string(),
                    body,
                })
                .await
                .is_err()
            {
                log.record_error(
                    "owned session",
                    format!("session {session}: the program status of the attached surface was not delivered"),
                );
            }
        }
        let state = program_state(&change.current.records);
        {
            let mut sent = state_sent
                .lock()
                // default: the state is one value that each holder replaces whole, so a panic of another holder leaves it
                // consistent.
                .unwrap_or_else(|error| error.into_inner());
            // A session opens with the state null, so records without a state send nothing until a state was sent.
            if *sent == state {
                continue;
            }
            *sent = state;
        }
        let line = json!({"surface": owner, "body": {"event": "session.program", "session": session, "state": state}});
        let connection = sink.lock().await.clone();
        let Some(connection) = connection else {
            log.record_error(
                "owned session",
                format!("session {session}: the owner has no connection for the program state"),
            );
            continue;
        };
        if connection.send(line.to_string()).await.is_err() {
            log.record_error(
                "owned session",
                format!("session {session}: the session.program event was not delivered"),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: f64, height: f64, scale: f64) -> Size {
        Size {
            width,
            height,
            scale,
        }
    }

    #[test]
    fn grid_counts_whole_cells_of_the_device_size() {
        // A cell of 8 by 16 device pixels: 80 by 48 device pixels hold 10 by 3 cells, and the scale of 2 doubles the pixels.
        assert_eq!(grid(size(80.0, 48.0, 1.0), 8.0, 16.0), Ok((10, 3)));
        assert_eq!(grid(size(40.0, 24.0, 2.0), 8.0, 16.0), Ok((10, 3)));
        // A partial cell does not count.
        assert_eq!(grid(size(87.0, 55.0, 1.0), 8.0, 16.0), Ok((10, 3)));
    }

    #[test]
    fn grid_refuses_a_size_with_no_whole_cell() {
        assert_eq!(
            grid(size(7.0, 48.0, 1.0), 8.0, 16.0),
            Err("size is smaller than one cell".to_string())
        );
        assert_eq!(
            grid(size(80.0, 15.0, 1.0), 8.0, 16.0),
            Err("size is smaller than one cell".to_string())
        );
    }

    #[test]
    fn grid_refuses_a_grid_beyond_the_terminal_range() {
        assert_eq!(
            grid(size(1e9, 48.0, 1.0), 1.0, 16.0),
            Err("size is larger than the terminal grid".to_string())
        );
    }

    #[test]
    fn default_cell_metrics_fit_the_grid_bounds() {
        // The grid uses the real device metrics: the cells fit the device size, and one more cell would not.
        let metrics = default_cell_metrics(2.0).expect("the default font has cell metrics");
        let (columns, rows) = grid(
            size(400.0, 200.0, 2.0),
            metrics.cell_width,
            metrics.cell_height,
        )
        .expect("a 400 by 200 point card holds cells");
        let device_width = 400.0 * 2.0;
        let device_height = 200.0 * 2.0;
        assert!(f64::from(columns) * f64::from(metrics.cell_width) <= device_width);
        assert!((f64::from(columns) + 1.0) * f64::from(metrics.cell_width) > device_width);
        assert!(f64::from(rows) * f64::from(metrics.cell_height) <= device_height);
        assert!((f64::from(rows) + 1.0) * f64::from(metrics.cell_height) > device_height);
    }

    #[test]
    fn parse_size_refuses_a_member_that_is_not_positive() {
        let zero = json!({"width": 400, "height": 200, "scale": 0});
        assert_eq!(
            parse_size(Some(&zero)),
            Err("size width, height and scale must be positive numbers".to_string())
        );
        let missing = json!({"width": 400, "height": 200});
        assert_eq!(
            parse_size(Some(&missing)),
            Err("size width, height and scale must be positive numbers".to_string())
        );
    }
}
