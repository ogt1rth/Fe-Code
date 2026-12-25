//! Opt-in native adapter stdio, not a target launch service. Single background
//! owner uses nonblocking pipes and bounded queues. Only the exact direct
//! Child is killed/reaped; empty environment/private cwd are not a sandbox.
//! Process ownership adapted from Fe Code's LSP lifecycle and Code-OSS
//! node/debugAdapter.ts framing/stop contract (MIT source notice in README).
use crate::{
    protocol::{decode_body, length},
    write_message, ApprovedAdapter, Error as ModelError, Execution, FrameHandle, Message, Origin,
    Session, SessionId, SourceBreakpoint, SourceGrant, SourceLocation, State, ThreadHandle,
    Timeouts, Update, VariableFilter, VariableHandle, WireError, MAX_BREAKPOINTS, MAX_HEADER,
};
use rustix::fs::{fcntl_getfl, fcntl_setfl, OFlags};
use std::{
    collections::VecDeque,
    fmt, fs,
    io::{self, Read, Write},
    os::{
        fd::AsFd,
        unix::{fs::PermissionsExt, process::ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

pub const COMMAND_QUEUE: usize = 8;
pub const UPDATE_QUEUE: usize = 16;
const FRAME_QUEUE: usize = 4;
const READ_CHUNK: usize = 8 * 1024;
const IO_CHUNKS_PER_TICK: usize = 8;
const MAX_MESSAGES_PER_CHUNK: usize = 64;
const TICK: Duration = Duration::from_millis(10);
const EXIT_DRAIN: Duration = Duration::from_millis(250);

#[derive(Debug)]
pub enum TransportError {
    Model(ModelError),
    Wire(WireError),
    Io(io::Error),
    Denied,
    Closed,
    Backpressure,
    Limit(&'static str),
}
impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => e.fmt(f),
            Self::Wire(e) => e.fmt(f),
            Self::Io(e) => write!(f, "Debug adapter transport: {e}"),
            Self::Denied => f.write_str("Explicit adapter/action approval required"),
            Self::Closed => f.write_str("Debug adapter is closing or not active"),
            Self::Backpressure => f.write_str("Debug adapter command queue is full"),
            Self::Limit(s) => write!(f, "Debug adapter limit: {s}"),
        }
    }
}
impl std::error::Error for TransportError {}
impl From<ModelError> for TransportError {
    fn from(e: ModelError) -> Self {
        Self::Model(e)
    }
}
impl From<WireError> for TransportError {
    fn from(e: WireError) -> Self {
        Self::Wire(e)
    }
}
impl From<io::Error> for TransportError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
type Result<T> = std::result::Result<T, TransportError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Starting,
    Active,
    Closing,
    Exited,
    Aborted,
    Failed,
}
impl Phase {
    pub fn terminal(self) -> bool {
        matches!(self, Self::Exited | Self::Aborted | Self::Failed)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Exit {
    pub success: bool,
    pub code: Option<i32>,
    pub signal: Option<i32>,
}
impl From<ExitStatus> for Exit {
    fn from(s: ExitStatus) -> Self {
        Self {
            success: s.success(),
            code: s.code(),
            signal: s.signal(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct StatusSnapshot {
    pub session: SessionId,
    pub phase: Phase,
    pub state: State,
    pub origin: Origin,
    pub pending: usize,
    pub target: crate::TargetStatus,
    /// Separate from the exact owned adapter child exit status.
    pub target_exit_code: Option<i32>,
    pub configuration_ready: bool,
    pub started: bool,
    /// True only after wait/try_wait confirmed this exact child was reaped.
    pub reaped: bool,
    pub exit: Option<Exit>,
    pub failure: Option<String>,
}
impl StatusSnapshot {
    pub fn is_current(&self, origin: Origin) -> bool {
        self.phase == Phase::Active
            && self.origin == origin
            && matches!(
                self.state,
                State::Configuring | State::Running | State::Stopped
            )
    }
}
#[derive(Clone)]
pub struct StatusObserver(Arc<Mutex<StatusSnapshot>>);
impl StatusObserver {
    pub fn snapshot(&self) -> StatusSnapshot {
        lock(&self.0).clone()
    }
}
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Only approved typed actions are accepted. No raw protocol messages,
/// executable arguments, shell, attach, launch, evaluate or project configs.
#[derive(Debug)]
pub enum Action {
    LaunchTarget(crate::ApprovedTarget),
    ConfigurationDone { explicitly_requested: bool },
    Pause { thread: ThreadHandle, explicitly_requested: bool },
    SetSource(SourceGrant),
    ClearSource,
    SetBreakpoints {
        path: PathBuf,
        revision: u64,
        breakpoints: Vec<SourceBreakpoint>,
    },
    Threads,
    Stack {
        thread: ThreadHandle,
        start: u32,
        levels: u32,
    },
    Scopes(FrameHandle),
    Variables {
        reference: VariableHandle,
        filter: Option<VariableFilter>,
        start: u32,
        count: u32,
    },
    Resume {
        thread: ThreadHandle,
        action: Execution,
        single_thread: bool,
        explicitly_requested: bool,
    },
    Disconnect {
        explicitly_requested: bool,
    },
}
impl Action {
    fn name(&self) -> &'static str {
        match self {
            Self::LaunchTarget(_) => "launch",
            Self::ConfigurationDone { .. } => "configurationDone",
            Self::Pause { .. } => "pause",
            Self::SetSource(_) => "setSource",
            Self::ClearSource => "clearSource",
            Self::SetBreakpoints { .. } => "setBreakpoints",
            Self::Threads => "threads",
            Self::Stack { .. } => "stackTrace",
            Self::Scopes(_) => "scopes",
            Self::Variables { .. } => "variables",
            Self::Resume { action, .. } => match action {
                Execution::Continue => "continue",
                Execution::Next => "next",
                Execution::StepIn => "stepIn",
                Execution::StepOut => "stepOut",
            },
            Self::Disconnect { .. } => "disconnect",
        }
    }
    fn bounded(&self) -> Result<()> {
        match self {
            Self::SetBreakpoints {
                path, breakpoints, ..
            } if path.as_os_str().len() > 4096 || breakpoints.len() > MAX_BREAKPOINTS => {
                Err(TransportError::Limit("breakpoint command"))
            }
            Self::Resume { explicitly_requested: false, .. }
            | Self::Pause { explicitly_requested: false, .. }
            | Self::ConfigurationDone { explicitly_requested: false }
            | Self::Disconnect {
                explicitly_requested: false,
            } => Err(TransportError::Denied),
            _ => Ok(()),
        }
    }
    fn apply(
        self,
        model: &mut Session,
        now: Instant,
    ) -> std::result::Result<Option<Message>, ModelError> {
        let request = match self {
            Self::LaunchTarget(target) => model.launch_target(target, now)?,
            Self::ConfigurationDone { explicitly_requested } => model.configuration_done(explicitly_requested, now)?,
            Self::Pause { thread, explicitly_requested } => model.pause(thread, explicitly_requested, now)?,
            Self::SetSource(source) => {
                model.set_source(source)?;
                return Ok(None);
            }
            Self::ClearSource => {
                model.clear_source()?;
                return Ok(None);
            }
            Self::SetBreakpoints {
                path,
                revision,
                breakpoints,
            } => model.set_breakpoints(&path, revision, &breakpoints, now)?,
            Self::Threads => model.threads(now)?,
            Self::Stack {
                thread,
                start,
                levels,
            } => model.stack_trace(thread, start, levels, now)?,
            Self::Scopes(frame) => model.scopes(frame, now)?,
            Self::Variables {
                reference,
                filter,
                start,
                count,
            } => model.variables(reference, filter, start, count, now)?,
            Self::Resume {
                thread,
                action,
                single_thread,
                explicitly_requested,
            } => model.resume(thread, action, single_thread, explicitly_requested, now)?,
            Self::Disconnect {
                explicitly_requested,
            } => model.disconnect(explicitly_requested, now)?,
        };
        Ok(Some(request))
    }
}
#[derive(Debug)]
pub enum Event {
    Update(Update),
    ActionAccepted {
        command: &'static str,
        request_seq: Option<u32>,
    },
    ActionRejected {
        command: &'static str,
        reason: String,
    },
}
/// Main-side nonblocking handle. It never exposes raw wire send or the Child.
/// Snapshot/reaping status remains available even when a bounded event queue
/// is full or the UI stops polling.
pub struct LocalDebugSession {
    commands: SyncSender<Action>,
    events: Receiver<Event>,
    status: StatusObserver,
    abort: Arc<AtomicBool>,
}
impl LocalDebugSession {
    /// Review/confirm selected binary separately; a direct Start decision is
    /// still required here. No command-line arguments, target launch/attach,
    /// PATH lookup, inherited workspace cwd or ambient environment. Startup
    /// selection recheck on caller should itself be performed off paint.
    pub fn start(
        approved: ApprovedAdapter,
        adapter_id: &str,
        explicit_start: bool,
        timeouts: Timeouts,
    ) -> Result<Self> {
        if !explicit_start {
            return Err(TransportError::Denied);
        }
        let timeouts = timeouts.bounded();
        let mut model = Session::new(approved)?;
        model.set_timeouts(timeouts);
        let initialize = model.initialize(adapter_id, Instant::now())?;
        let (commands, rx) = mpsc::sync_channel(COMMAND_QUEUE);
        let (tx, events) = mpsc::sync_channel(UPDATE_QUEUE);
        let status = StatusObserver(Arc::new(Mutex::new(StatusSnapshot {
            session: model.id(),
            phase: Phase::Starting,
            state: model.state(),
            origin: model.origin(),
            pending: model.pending_count(),
            target: model.target_status(),
            target_exit_code: model.target_exit_code(),
            configuration_ready: model.configuration_ready(),
            started: false,
            reaped: false,
            exit: None,
            failure: None,
        })));
        let thread_status = status.clone();
        let abort = Arc::new(AtomicBool::new(false));
        let thread_abort = abort.clone();
        thread::Builder::new()
            .name("fe-dap-stdio".into())
            .spawn(move || {
                worker(
                    model,
                    initialize,
                    rx,
                    tx,
                    thread_status,
                    thread_abort,
                    timeouts,
                );
            })?;
        Ok(Self {
            commands,
            events,
            status,
            abort,
        })
    }
    pub fn id(&self) -> SessionId {
        self.status.snapshot().session
    }
    pub fn observer(&self) -> StatusObserver {
        self.status.clone()
    }
    pub fn snapshot(&self) -> StatusSnapshot {
        self.status.snapshot()
    }
    pub fn origin_is_current(&self, origin: Origin) -> bool {
        !self.abort.load(Ordering::Acquire) && self.snapshot().is_current(origin)
    }
    pub fn location_is_current(
        &self,
        location: &SourceLocation,
        path: &Path,
        revision: u64,
    ) -> bool {
        let snapshot = self.snapshot();
        !self.abort.load(Ordering::Acquire)
            && snapshot.is_current(snapshot.origin)
            && location.matches_origin(snapshot.origin, path, revision)
    }
    pub fn submit(&self, action: Action) -> Result<()> {
        action.bounded()?;
        if self.abort.load(Ordering::Acquire)
            || !matches!(self.snapshot().phase, Phase::Active | Phase::Starting)
        {
            return Err(TransportError::Closed);
        }
        self.commands.try_send(action).map_err(|e| match e {
            TrySendError::Full(_) => TransportError::Backpressure,
            TrySendError::Disconnected(_) => TransportError::Closed,
        })
    }
    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
    /// Abort only this adapter child's local transport. Does not request
    /// terminate on any target. Caller observes exact child reaping via status.
    pub fn abort(&self) {
        self.abort.store(true, Ordering::Release);
    }
}
impl Drop for LocalDebugSession {
    fn drop(&mut self) {
        self.abort();
    }
}

/// Nonblocking incremental decoder; no re-scan of accumulated body on each
/// fragment. Uses the same strict length/body parser as synchronous framing.
#[derive(Default)]
struct Decoder {
    header: Vec<u8>,
    expected: Option<usize>,
    body: Vec<u8>,
}
impl Decoder {
    fn feed(&mut self, mut bytes: &[u8]) -> std::result::Result<Vec<Message>, WireError> {
        let mut out = vec![];
        while !bytes.is_empty() {
            if self.expected.is_none() {
                let byte = bytes[0];
                bytes = &bytes[1..];
                self.header.push(byte);
                if self.header.len() > MAX_HEADER {
                    return Err(WireError::Invalid("oversized header"));
                }
                if self.header.ends_with(b"\r\n\r\n") {
                    let size = length(&self.header[..self.header.len() - 4])?;
                    self.expected = Some(size);
                    self.header.clear();
                }
            } else if let Some(expected) = self.expected {
                let take = (expected - self.body.len()).min(bytes.len());
                self.body.extend_from_slice(&bytes[..take]);
                bytes = &bytes[take..];
                if self.body.len() == expected {
                    if out.len() >= MAX_MESSAGES_PER_CHUNK {
                        return Err(WireError::Invalid("too many frames in one read chunk"));
                    }
                    out.push(decode_body(&self.body)?);
                    self.expected = None;
                    self.body.clear();
                }
            }
        }
        Ok(out)
    }
    fn is_empty(&self) -> bool {
        self.header.is_empty() && self.expected.is_none() && self.body.is_empty()
    }
}
struct Frame {
    request_seq: Option<u32>,
    bytes: Vec<u8>,
    offset: usize,
    deadline: Instant,
}
fn enqueue(
    queue: &mut VecDeque<Frame>,
    message: &Message,
    timeout: Duration,
) -> std::result::Result<(), String> {
    if queue.len() >= FRAME_QUEUE {
        return Err("Debug adapter wire queue overflow".into());
    }
    let mut bytes = vec![];
    write_message(&mut bytes, message).map_err(|e| e.to_string())?;
    queue.push_back(Frame {
        request_seq: match message {
            Message::Request { seq, .. } => Some(*seq),
            _ => None,
        },
        bytes,
        offset: 0,
        deadline: Instant::now() + timeout,
    });
    Ok(())
}
fn send(tx: &SyncSender<Event>, event: Event) -> std::result::Result<(), String> {
    tx.try_send(event).map_err(|e| match e {
        TrySendError::Full(_) => "Debug adapter update queue overflow".into(),
        TrySendError::Disconnected(_) => "Debug adapter consumer disconnected".into(),
    })
}
fn nonblocking(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl_getfl(&fd)?;
    fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?;
    Ok(())
}
/// Exact direct child ownership. try_wait automatically reaps successful exit;
/// all other paths kill/wait this same Child. No PID/name lookup or group kill.
struct OwnedChild {
    child: Child,
    exit: Option<ExitStatus>,
}
impl OwnedChild {
    fn poll(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.exit.is_none() {
            self.exit = self.child.try_wait()?;
        }
        Ok(self.exit)
    }
    fn stop(&mut self) -> io::Result<ExitStatus> {
        if let Some(s) = self.poll()? {
            return Ok(s);
        }
        if let Err(e) = self.child.kill() {
            if let Some(s) = self.poll()? {
                return Ok(s);
            }
            return Err(e);
        }
        let status = self.child.wait()?;
        self.exit = Some(status);
        Ok(status)
    }
}
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
enum Finish {
    Natural,
    Aborted,
    Fault(String),
}
fn snapshot_model(status: &StatusObserver, model: &Session, phase: Phase) {
    let mut s = lock(&status.0);
    s.phase = phase;
    s.state = model.state();
    s.origin = model.origin();
    s.pending = model.pending_count();
    s.target = model.target_status();
    s.target_exit_code = model.target_exit_code();
    s.configuration_ready = model.configuration_ready();
}
fn terminal(
    status: &StatusObserver,
    model: &mut Session,
    finish: Finish,
    exit: Option<ExitStatus>,
    reap_error: Option<String>,
) {
    let phase;
    let mut failure = None;
    if let Some(error) = reap_error {
        phase = Phase::Failed;
        failure = Some(format!("Unable to reap exact adapter child: {error}"));
    } else {
        match finish {
            Finish::Aborted => phase = Phase::Aborted,
            Finish::Fault(reason) => {
                phase = Phase::Failed;
                failure = Some(reason);
            }
            Finish::Natural
                if model.state() == State::Closed && exit.is_some_and(|s| s.success()) =>
            {
                phase = Phase::Exited
            }
            Finish::Natural => {
                phase = Phase::Failed;
                failure = Some("Debug adapter exited unexpectedly".into());
            }
        }
    }
    if phase == Phase::Failed {
        model.fail_transport_model();
    } else {
        model.close_transport_model();
    }
    let mut s = lock(&status.0);
    s.phase = phase;
    s.state = model.state();
    s.origin = model.origin();
    s.pending = 0;
    s.target = model.target_status();
    s.target_exit_code = model.target_exit_code();
    s.configuration_ready = model.configuration_ready();
    s.exit = exit.map(Exit::from);
    s.reaped = exit.is_some();
    s.failure = failure;
}

fn worker(
    mut model: Session,
    initialize: Message,
    rx: Receiver<Action>,
    tx: SyncSender<Event>,
    status: StatusObserver,
    abort: Arc<AtomicBool>,
    timeouts: Timeouts,
) {
    if abort.load(Ordering::Acquire) {
        terminal(&status, &mut model, Finish::Aborted, None, None);
        return;
    }
    // Review-selected native executable rechecked immediately before spawning.
    // This is not a security sandbox: a trusted binary can still use OS
    // permissions. Scratch dir is private, contains no project/user data.
    let spawn = (|| -> std::result::Result<_, String> {
        let scratch = tempfile::Builder::new()
            .prefix("fe-dap-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        model.recheck_adapter().map_err(|e| e.to_string())?;
        if abort.load(Ordering::Acquire) {
            return Err("Adapter startup cancelled".into());
        }
        let child = Command::new(model.adapter_path())
            .env_clear()
            .env("TMPDIR", scratch.path())
            .current_dir(scratch.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok((OwnedChild { child, exit: None }, scratch))
    })();
    let (mut child, _scratch) = match spawn {
        Ok(x) => x,
        Err(e) => {
            let finish = if abort.load(Ordering::Acquire) {
                Finish::Aborted
            } else {
                Finish::Fault(e)
            };
            terminal(&status, &mut model, finish, None, None);
            return;
        }
    };
    {
        lock(&status.0).started = true;
    }
    let result = (|| -> std::result::Result<Finish, String> {
        let stdin = child
            .child
            .stdin
            .take()
            .ok_or("Adapter stdin unavailable")?;
        let stdout = child
            .child
            .stdout
            .take()
            .ok_or("Adapter stdout unavailable")?;
        nonblocking(&stdin).map_err(|e| e.to_string())?;
        nonblocking(&stdout).map_err(|e| e.to_string())?;
        let mut io = PipeState::new(stdin, stdout, initialize, timeouts)?;
        snapshot_model(&status, &model, Phase::Active);
        // The typed model is owned only here: commands and replies serialize
        // on this worker, so model pause/selection checks are atomic.
        loop {
            if abort.load(Ordering::Acquire) {
                return Ok(Finish::Aborted);
            }
            let now = Instant::now();
            let expired = model.expire(now);
            if !expired.is_empty() {
                snapshot_model(
                    &status,
                    &model,
                    if io.closing.is_some() {
                        Phase::Closing
                    } else {
                        Phase::Active
                    },
                );
                for update in expired {
                    send(&tx, Event::Update(update))?;
                }
            }
            if model.state() == State::Failed {
                return Err("Debug adapter lifecycle timed out or failed".into());
            }
            io.read_frames(&mut model, &tx, &status, timeouts)?;
            if model.state() == State::Failed {
                return Err("Debug adapter protocol session failed".into());
            }
            if model.state() == State::Closed {
                io.begin_close(now, timeouts.shutdown);
                io.stdin.take();
                io.outbox.clear();
            }
            if matches!(model.state(), State::Disconnecting | State::TargetExited) {
                io.begin_close(now, timeouts.shutdown);
            }
            if child.poll().map_err(|e| e.to_string())?.is_some() {
                // Exit status is reaped. Drain UI-independent bounded tail,
                // but don't let inherited pipe handles keep worker alive.
                let deadline = *io.exit_drain.get_or_insert(now + EXIT_DRAIN);
                io.stdin.take();
                io.outbox.clear();
                if io.eof {
                    return Ok(Finish::Natural);
                }
                if now >= deadline {
                    if !io.decoder.is_empty() {
                        return Err("Truncated debug adapter frame at exit".into());
                    }
                    return Ok(Finish::Natural);
                }
                snapshot_model(&status, &model, Phase::Closing);
                thread::sleep(TICK);
                continue;
            }
            if io.eof && model.state() != State::Closed {
                return Err("Debug adapter closed stdout while session was active".into());
            }
            if io.closing.is_some_and(|deadline| now >= deadline) {
                return Err("Debug adapter did not exit before disconnect deadline".into());
            }
            if io.closing.is_none() {
                for _ in 0..FRAME_QUEUE {
                    if io.outbox.len() >= FRAME_QUEUE {
                        break;
                    }
                    let action = match rx.try_recv() {
                        Ok(a) => a,
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return Ok(Finish::Aborted),
                    };
                    let command = action.name();
                    match action.apply(&mut model, Instant::now()) {
                        Ok(request) => {
                            let seq = request.as_ref().map(Message::seq);
                            if let Some(request) = request {
                                // Do not discard already partially written
                                // frames. Flush bounded ordered bytes.
                                enqueue(
                                    &mut io.outbox,
                                    &request,
                                    if command == "disconnect" {
                                        timeouts.shutdown
                                    } else {
                                        timeouts.request
                                    },
                                )?;
                            }
                            snapshot_model(
                                &status,
                                &model,
                                if model.state() == State::Disconnecting {
                                    Phase::Closing
                                } else {
                                    Phase::Active
                                },
                            );
                            send(
                                &tx,
                                Event::ActionAccepted {
                                    command,
                                    request_seq: seq,
                                },
                            )?;
                            if model.state() == State::Disconnecting {
                                io.begin_close(Instant::now(), timeouts.shutdown);
                                break;
                            }
                        }
                        Err(e) => send(
                            &tx,
                            Event::ActionRejected {
                                command,
                                reason: e.to_string(),
                            },
                        )?,
                    }
                }
            }
            io.write_frames(&model)?;
            snapshot_model(
                &status,
                &model,
                if io.closing.is_some() {
                    Phase::Closing
                } else {
                    Phase::Active
                },
            );
            thread::sleep(TICK);
        }
    })();
    let finish = match result {
        Ok(f) => f,
        Err(_) if abort.load(Ordering::Acquire) => Finish::Aborted,
        Err(e) => Finish::Fault(e),
    };
    // Hide stale navigation/handles before any wait/kill. Never depend on a
    // UI poll for cleanup; on natural exit recover the saved wait status.
    snapshot_model(&status, &model, Phase::Closing);
    match child.stop() {
        Ok(exit) => terminal(&status, &mut model, finish, Some(exit), None),
        Err(e) => terminal(&status, &mut model, finish, None, Some(e.to_string())),
    }
}
struct PipeState {
    stdin: Option<ChildStdin>,
    stdout: ChildStdout,
    decoder: Decoder,
    outbox: VecDeque<Frame>,
    closing: Option<Instant>,
    exit_drain: Option<Instant>,
    eof: bool,
}
impl PipeState {
    fn new(
        stdin: ChildStdin,
        stdout: ChildStdout,
        initialize: Message,
        timeouts: Timeouts,
    ) -> std::result::Result<Self, String> {
        let mut outbox = VecDeque::new();
        enqueue(&mut outbox, &initialize, timeouts.initialize)?;
        Ok(Self {
            stdin: Some(stdin),
            stdout,
            decoder: Decoder::default(),
            outbox,
            closing: None,
            exit_drain: None,
            eof: false,
        })
    }
    fn begin_close(&mut self, now: Instant, timeout: Duration) {
        self.closing.get_or_insert(now + timeout);
    }
    fn read_frames(
        &mut self,
        model: &mut Session,
        tx: &SyncSender<Event>,
        status: &StatusObserver,
        timeouts: Timeouts,
    ) -> std::result::Result<(), String> {
        if self.eof {
            return Ok(());
        }
        let mut bytes = [0u8; READ_CHUNK];
        for _ in 0..IO_CHUNKS_PER_TICK {
            let n = match self.stdout.read(&mut bytes) {
                Ok(0) => {
                    self.eof = true;
                    if !self.decoder.is_empty() {
                        return Err("Truncated debug adapter output".into());
                    }
                    break;
                }
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(format!("Debug adapter read: {e}")),
            };
            for msg in self.decoder.feed(&bytes[..n]).map_err(|e| e.to_string())? {
                let update = model
                    .receive(model.id(), msg, Instant::now())
                    .map_err(|e| e.to_string())?;
                if let Update::RefusedReverseRequest { reply, .. } = &update {
                    // Deny the reverse request automatically; no callback,
                    // command replay, terminal or nested debugger execution.
                    enqueue(&mut self.outbox, reply, timeouts.request)?;
                }
                if update != Update::Ignored {
                    snapshot_model(
                        status,
                        model,
                        if matches!(
                            model.state(),
                            State::Disconnecting | State::TargetExited | State::Closed | State::Failed
                        ) {
                            Phase::Closing
                        } else {
                            Phase::Active
                        },
                    );
                    send(tx, Event::Update(update))?;
                }
            }
        }
        Ok(())
    }
    fn write_frames(&mut self, model: &Session) -> std::result::Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Ok(());
        };
        for _ in 0..IO_CHUNKS_PER_TICK {
            let Some(frame) = self.outbox.front_mut() else {
                break;
            };
            if frame
                .request_seq
                .is_some_and(|seq| !model.outgoing_request_current(seq))
            {
                if frame.offset != 0 {
                    return Err(
                        "Partially written adapter request became stale; transport stopped".into(),
                    );
                }
                self.outbox.pop_front();
                continue;
            }
            if Instant::now() >= frame.deadline {
                return Err("Debug adapter input is blocked past its deadline".into());
            }
            let end = (frame.offset + READ_CHUNK).min(frame.bytes.len());
            match stdin.write(&frame.bytes[frame.offset..end]) {
                Ok(0) => return Err("Debug adapter stdin closed".into()),
                Ok(n) => {
                    frame.offset += n;
                    if frame.offset == frame.bytes.len() {
                        self.outbox.pop_front();
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(format!("Debug adapter write: {e}")),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn incremental_decoder_accepts_every_single_byte_and_multiple_messages() {
        let first = Message::Event {
            seq: 1,
            event: "output".into(),
            body: Some(json!({"output":"é😀"})),
        };
        let second = Message::Event {
            seq: 2,
            event: "initialized".into(),
            body: None,
        };
        let mut bytes = vec![];
        write_message(&mut bytes, &first).unwrap();
        write_message(&mut bytes, &second).unwrap();
        let mut decoder = Decoder::default();
        let mut results = vec![];
        for byte in bytes {
            results.extend(decoder.feed(&[byte]).unwrap());
        }
        assert_eq!(results, [first, second]);
        assert!(decoder.is_empty());
        decoder.feed(b"Content-Length: 6\r\n\r\n{}").unwrap();
        assert!(!decoder.is_empty());
    }
}
