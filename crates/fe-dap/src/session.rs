//! Transport-independent, explicit DAP session. Only typed, allowlisted
//! requests can originate here. Reverse requests are answered with a refusal,
//! never executed. Debug adapter data is literal, bounded and scoped.
use crate::{protocol::MAX_SEQ, ApprovedAdapter, ApprovedTarget, Message, TrustError, WireError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
pub const MAX_PENDING: usize = 16;
pub const MAX_ROWS: usize = 128;
pub const MAX_THREADS: usize = 256;
pub const MAX_HANDLES: usize = 2048;
pub const MAX_BREAKPOINTS: usize = 256;
const MAX_LINE: u32 = 10_000_000;
const MAX_TEXT: usize = 4096;
const MAX_NAME: usize = 512;
/// Maximum UTF-8 bytes retained in one literal debug-console chunk.
pub const MAX_OUTPUT_BYTES: usize = 8192;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
pub const INIT_TIMEOUT: Duration = Duration::from_secs(15);
#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    pub initialize: Duration,
    pub request: Duration,
    pub shutdown: Duration,
}
impl Default for Timeouts {
    fn default() -> Self {
        Self {
            initialize: INIT_TIMEOUT,
            request: REQUEST_TIMEOUT,
            shutdown: Duration::from_secs(3),
        }
    }
}
impl Timeouts {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn bounded(self) -> Self {
        let bound = |d: Duration| d.clamp(Duration::from_millis(100), Duration::from_secs(60));
        Self {
            initialize: bound(self.initialize),
            request: bound(self.request),
            shutdown: bound(self.shutdown),
        }
    }
}

#[derive(Debug)]
pub enum Error {
    Trust(TrustError),
    Wire(WireError),
    WrongState,
    StaleHandle,
    NotApproved,
    Invalid(&'static str),
    Unsupported(&'static str),
    Limit(&'static str),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Trust(e) => e.fmt(f),
            Self::Wire(e) => e.fmt(f),
            Self::WrongState => f.write_str("Debug request not allowed in the current state"),
            Self::StaleHandle => f.write_str("Debug object reference is stale or unrecognized"),
            Self::NotApproved => f.write_str("Explicit source/action approval required"),
            Self::Invalid(s) => write!(f, "Invalid debug data: {s}"),
            Self::Unsupported(s) => write!(f, "Unsupported debug operation: {s}"),
            Self::Limit(s) => write!(f, "Debug resource limit: {s}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<TrustError> for Error {
    fn from(e: TrustError) -> Self {
        Self::Trust(e)
    }
}
impl From<WireError> for Error {
    fn from(e: WireError) -> Self {
        Self::Wire(e)
    }
}
type Result<T> = std::result::Result<T, Error>;

static SESSION_IDS: AtomicU64 = AtomicU64::new(1);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SessionId(u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Origin {
    session: SessionId,
    stop_epoch: u64,
    source_epoch: u64,
}
impl Origin {
    pub fn session(self) -> SessionId {
        self.session
    }
    pub fn stop_epoch(self) -> u64 {
        self.stop_epoch
    }
}
macro_rules! handle {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
        pub struct $name {
            origin: Origin,
            id: u32,
        }
        impl $name {
            pub fn origin(self) -> Origin {
                self.origin
            }
            pub fn id(self) -> u32 {
                self.id
            }
        }
    };
}
handle!(ThreadHandle);
handle!(FrameHandle);
handle!(VariableHandle);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    New,
    Initializing,
    AwaitingInitialized,
    Configuring,
    Running,
    Stopped,
    Resuming,
    Disconnecting,
    /// Adapter reported target exit; bounded wait for its terminal event.
    TargetExited,
    Closed,
    Failed,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TargetStatus {
    #[default]
    None,
    LaunchPending,
    AwaitingConfiguration,
    Active,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    #[serde(default, rename = "supportsConfigurationDoneRequest")]
    pub configuration_done: bool,
    #[serde(default, rename = "supportsSingleThreadExecutionRequests")]
    pub single_thread_execution: bool,
    #[serde(default, rename = "supportTerminateDebuggee")]
    pub can_express_no_terminate: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceGrant {
    session: SessionId,
    path: PathBuf,
    wire_path: String,
    revision: u64,
}
impl SourceGrant {
    /// Only explicitly selected, caller-verified canonical local source
    /// identities. No filesystem lookup, source contents or workspace root.
    pub fn confirm(
        session: SessionId,
        path: &Path,
        revision: u64,
        explicitly_approved: bool,
    ) -> Result<Self> {
        if !explicitly_approved {
            return Err(Error::NotApproved);
        }
        let wire_path = path
            .to_str()
            .filter(|p| p.len() <= 4096 && !p.chars().any(char::is_control))
            .ok_or(Error::Invalid("source path must be bounded UTF-8"))?;
        if !path.is_absolute()
            || path.file_name().is_none()
            || path
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        {
            return Err(Error::Invalid("expected verified absolute source"));
        }
        Ok(Self {
            session,
            path: path.to_owned(),
            wire_path: wire_path.to_owned(),
            revision,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct SourceBreakpoint {
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}
impl SourceBreakpoint {
    fn valid(self) -> bool {
        (1..=MAX_LINE).contains(&self.line)
            && self.column.is_none_or(|c| (1..=MAX_LINE).contains(&c))
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceLocation {
    origin: Origin,
    path: PathBuf,
    revision: u64,
    pub line: u32,
    pub column: Option<u32>,
}
impl SourceLocation {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn matches_origin(&self, origin: Origin, path: &Path, revision: u64) -> bool {
        self.origin == origin && self.path == path && self.revision == revision
    }
    /// Only an already selected exact source revision can be revealed.
    /// Caller still performs checked line/UTF-16 column-to-buffer conversion.
    pub fn is_current(&self, session: &Session, path: &Path, revision: u64) -> bool {
        session.origin() == self.origin
            && session.inspectable()
            && self.path == path
            && self.revision == revision
            && session
                .source
                .as_ref()
                .is_some_and(|g| g.path == path && g.revision == revision)
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Breakpoint {
    pub requested: SourceBreakpoint,
    pub adapter_id: Option<u32>,
    pub verified: bool,
    pub message: Option<String>,
    pub location: Option<SourceLocation>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Thread {
    pub handle: ThreadHandle,
    pub name: String,
    pub stopped: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StackFrame {
    pub handle: FrameHandle,
    pub name: String,
    pub location: Option<SourceLocation>,
    pub source_unavailable: bool,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scope {
    pub name: String,
    pub variables: Option<VariableHandle>,
    pub expensive: bool,
    pub named_variables: Option<u32>,
    pub indexed_variables: Option<u32>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub type_name: Option<String>,
    pub children: Option<VariableHandle>,
    pub named_variables: Option<u32>,
    pub indexed_variables: Option<u32>,
    /// Lazy variables may require adapter-side evaluation; not expanded here.
    pub lazy_unavailable: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariableFilter {
    Named,
    Indexed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Execution {
    Continue,
    Next,
    StepIn,
    StepOut,
}
impl Execution {
    fn command(self) -> &'static str {
        match self {
            Self::Continue => "continue",
            Self::Next => "next",
            Self::StepIn => "stepIn",
            Self::StepOut => "stepOut",
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Stopped {
    pub origin: Origin,
    pub reason: String,
    pub thread: Option<ThreadHandle>,
    pub all_threads: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputChannel {
    Console,
    Stdout,
    Stderr,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputChunk {
    pub channel: OutputChannel,
    /// Display literally: no terminal escape processing, links, or references.
    /// Only newline and tab are preserved among control characters.
    pub text: String,
    pub truncated: bool,
}
#[derive(Debug, PartialEq)]
pub enum Update {
    Initialized(Capabilities),
    ConfigurationReady,
    Configured,
    LaunchAccepted,
    PauseAccepted,
    Output(OutputChunk),
    /// Adapter-reported debuggee code (not the OS exit of the adapter).
    TargetExited { code: i32 },
    Stopped(Stopped),
    Continued {
        origin: Origin,
        still_stopped: bool,
    },
    Threads {
        origin: Origin,
        rows: Vec<Thread>,
    },
    Stack {
        origin: Origin,
        thread: ThreadHandle,
        start: u32,
        rows: Vec<StackFrame>,
        total: Option<u32>,
    },
    Scopes {
        origin: Origin,
        frame: FrameHandle,
        rows: Vec<Scope>,
    },
    Variables {
        origin: Origin,
        reference: VariableHandle,
        start: u32,
        rows: Vec<Variable>,
    },
    Breakpoints {
        origin: Origin,
        path: PathBuf,
        revision: u64,
        rows: Vec<Breakpoint>,
    },
    RefusedReverseRequest {
        command: String,
        reply: Message,
    },
    RequestFailed {
        command: &'static str,
        message: String,
    },
    TimedOut {
        command: &'static str,
    },
    InspectionInvalidated,
    Closed,
    Ignored,
}
#[derive(Debug)]
enum Kind {
    Initialize,
    Launch,
    ConfigurationDone,
    Pause,
    Threads,
    Stack {
        thread: ThreadHandle,
        start: u32,
        levels: u32,
    },
    Scopes(FrameHandle),
    Variables {
        reference: VariableHandle,
        start: u32,
        count: u32,
    },
    Breakpoints {
        source: SourceGrant,
        requested: Vec<SourceBreakpoint>,
    },
    Resume {
        thread: u32,
        action: Execution,
        single: bool,
    },
    Disconnect,
}
impl Kind {
    fn command(&self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::Launch => "launch",
            Self::Pause => "pause",
            Self::ConfigurationDone => "configurationDone",
            Self::Threads => "threads",
            Self::Stack { .. } => "stackTrace",
            Self::Scopes(_) => "scopes",
            Self::Variables { .. } => "variables",
            Self::Breakpoints { .. } => "setBreakpoints",
            Self::Resume { action, .. } => action.command(),
            Self::Disconnect => "disconnect",
        }
    }
    fn inspection(&self) -> bool {
        matches!(
            self,
            Self::Threads | Self::Stack { .. } | Self::Scopes(_) | Self::Variables { .. }
        )
    }
    fn critical(&self) -> bool {
        matches!(
            self,
            Self::Initialize | Self::Launch | Self::Pause | Self::ConfigurationDone | Self::Resume { .. } | Self::Disconnect
        )
    }
}
struct Pending {
    kind: Kind,
    origin: Origin,
    deadline: Instant,
}
pub struct Session {
    id: SessionId,
    adapter: ApprovedAdapter,
    state: State,
    next: u32,
    last_adapter_seq: u32,
    initialized_event: bool,
    target_requested: bool,
    launch_acknowledged: bool,
    configuration_requested: bool,
    configuration_complete: bool,
    target_exit_code: Option<i32>,
    target_terminated: bool,
    timeouts: Timeouts,
    capabilities: Option<Capabilities>,
    epoch: u64,
    source_epoch: u64,
    source: Option<SourceGrant>,
    pending: BTreeMap<u32, Pending>,
    known_threads: BTreeSet<u32>,
    // DAP stop state can apply to all threads or only specific ones.
    all_stopped: bool,
    stopped_threads: BTreeSet<u32>,
    running_exceptions: BTreeSet<u32>,
    unlocated_stop: bool,
    frames: BTreeMap<u32, u32>,
    refs: BTreeSet<u32>,
}
impl Session {
    /// Start only the protocol model, not any native process or transport.
    /// Approval is single-use and rechecked against reviewed executable.
    pub fn new(adapter: ApprovedAdapter) -> Result<Self> {
        adapter.recheck()?;
        let id = SESSION_IDS
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| Error::Limit("session identity"))?;
        Ok(Self {
            id: SessionId(id),
            adapter,
            state: State::New,
            next: 1,
            last_adapter_seq: 0,
            initialized_event: false,
            target_requested: false,
            launch_acknowledged: false,
            configuration_requested: false,
            configuration_complete: false,
            target_exit_code: None,
            target_terminated: false,
            timeouts: Timeouts::default(),
            capabilities: None,
            epoch: 0,
            source_epoch: 0,
            source: None,
            pending: BTreeMap::new(),
            known_threads: BTreeSet::new(),
            all_stopped: false,
            stopped_threads: BTreeSet::new(),
            running_exceptions: BTreeSet::new(),
            unlocated_stop: false,
            frames: BTreeMap::new(),
            refs: BTreeSet::new(),
        })
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn recheck_adapter(&self) -> Result<()> {
        self.adapter.recheck()?;
        Ok(())
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn outgoing_request_current(&self, seq: u32) -> bool {
        self.pending.contains_key(&seq)
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn set_timeouts(&mut self, timeouts: Timeouts) {
        debug_assert_eq!(self.state, State::New);
        self.timeouts = timeouts.bounded();
    }
    pub fn id(&self) -> SessionId {
        self.id
    }
    pub fn state(&self) -> State {
        self.state
    }
    pub fn adapter_path(&self) -> &Path {
        self.adapter.executable()
    }
    pub fn origin(&self) -> Origin {
        Origin {
            session: self.id,
            stop_epoch: self.epoch,
            source_epoch: self.source_epoch,
        }
    }
    pub fn is_current(&self, origin: Origin) -> bool {
        origin == self.origin() && self.inspectable()
    }
    pub fn capabilities(&self) -> Option<Capabilities> {
        self.capabilities
    }
    pub fn pending_count(&self) -> usize { self.pending.len() }
    /// Adapter-reported target outcome remains separate from adapter cleanup.
    pub fn target_exit_code(&self) -> Option<i32> { self.target_exit_code }
    pub fn target_status(&self) -> TargetStatus {
        if !self.target_requested || matches!(self.state, State::TargetExited | State::Closed | State::Failed | State::Disconnecting) { TargetStatus::None }
        else if !self.launch_acknowledged { TargetStatus::LaunchPending }
        else if self.capabilities.is_some_and(|caps| caps.configuration_done) && !self.configuration_complete {
            TargetStatus::AwaitingConfiguration
        } else { TargetStatus::Active }
    }
    pub fn configuration_ready(&self) -> bool {
        self.target_requested && self.initialized_event && matches!(self.state,State::Configuring|State::Stopped)
            && self.capabilities.is_some_and(|caps| caps.configuration_done)
            && !self.configuration_requested
            && !self.pending.values().any(|p| matches!(p.kind, Kind::Breakpoints { .. }))
    }
    fn target_active(&self) -> bool { self.target_status() == TargetStatus::Active }
    fn inspectable(&self) -> bool {
        matches!(
            self.state,
            State::Configuring | State::Running | State::Stopped
        )
    }
    fn seq(&mut self) -> Result<u32> {
        if self.next > MAX_SEQ {
            return Err(Error::Limit("message sequence"));
        }
        let seq = self.next;
        self.next += 1;
        Ok(seq)
    }
    fn can_issue(&self) -> Result<()> {
        if self.pending.len() >= MAX_PENDING {
            return Err(Error::Limit("in-flight requests"));
        }
        if self.next > MAX_SEQ {
            return Err(Error::Limit("message sequence"));
        }
        Ok(())
    }
    fn issue(&mut self, kind: Kind, arguments: Option<Value>, now: Instant) -> Result<Message> {
        self.can_issue()?;
        let seq = self.seq()?;
        let command = kind.command().to_owned();
        let timeout = match kind {
            Kind::Initialize => self.timeouts.initialize,
            // The launch response may legitimately wait for explicit user\n            // configurationDone. The request still has a bounded deadline.\n            Kind::Launch => Duration::from_secs(60),
            Kind::Disconnect => self.timeouts.shutdown,
            _ => self.timeouts.request,
        };
        self.pending.insert(
            seq,
            Pending {
                kind,
                origin: self.origin(),
                deadline: now + timeout,
            },
        );
        Ok(Message::Request {
            seq,
            command,
            arguments,
        })
    }
    pub fn initialize(&mut self, adapter_id: &str, now: Instant) -> Result<Message> {
        if self.state != State::New {
            return Err(Error::WrongState);
        }
        if adapter_id.is_empty()
            || adapter_id.len() > 128
            || !adapter_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(Error::Invalid("adapter ID"));
        }
        let request = self.issue(
            Kind::Initialize,
            Some(
                json!({"clientID":"fe-code","clientName":"Fe Code","adapterID":adapter_id,
            "linesStartAt1":true,"columnsStartAt1":true,"pathFormat":"path",
            "supportsVariableType":true,"supportsVariablePaging":true,
            "supportsRunInTerminalRequest":false,"supportsStartDebuggingRequest":false,
            "supportsArgsCanBeInterpretedByShell":false,"supportsMemoryReferences":false,
            "supportsInvalidatedEvent":true,"supportsANSIStyling":false}),
            ),
            now,
        )?;
        self.state = State::Initializing;
        Ok(request)
    }
    /// Send a single common DAP local launch profile only after the exact
    /// reviewed target has been separately approved for this session.
    pub fn launch_target(&mut self, target: ApprovedTarget, now: Instant) -> Result<Message> {
        if !matches!(self.state, State::AwaitingInitialized | State::Configuring)
            || self.capabilities.is_none() || self.target_requested
            || self.pending.values().any(|p| matches!(p.kind, Kind::Breakpoints { .. }))
        { return Err(Error::WrongState); }
        let arguments = target.launch_arguments(self.id)?;
        let request = self.issue(Kind::Launch, Some(arguments), now)?;
        self.target_requested = true;
        Ok(request)
    }
    pub fn configuration_done(&mut self, explicitly_requested: bool, now: Instant) -> Result<Message> {
        if !explicitly_requested || !self.target_requested { return Err(Error::NotApproved); }
        if !self.capabilities.is_some_and(|c| c.configuration_done) {
            return Err(Error::Unsupported("configurationDone capability"));
        }
        if !self.configuration_ready() { return Err(Error::WrongState); }
        let request = self.issue(Kind::ConfigurationDone, None, now)?;
        self.configuration_requested = true;
        Ok(request)
    }
    /// Changing source selection never automatically transmits an old/new
    /// source path. A caller must explicitly request breakpoints separately.
    pub fn set_source(&mut self, source: SourceGrant) -> Result<()> {
        if matches!(
            self.state,
            State::TargetExited | State::Closed | State::Failed | State::Disconnecting
        ) {
            return Err(Error::WrongState);
        }
        if source.session != self.id {
            return Err(Error::NotApproved);
        }
        if self.source.as_ref() == Some(&source) {
            return Ok(());
        }
        self.bump_source()?;
        self.source = Some(source);
        Ok(())
    }
    pub fn clear_source(&mut self) -> Result<()> {
        if self.source.is_some() {
            self.bump_source()?;
            self.source = None;
        }
        Ok(())
    }
    fn bump_source(&mut self) -> Result<()> {
        self.source_epoch = self
            .source_epoch
            .checked_add(1)
            .ok_or(Error::Limit("source epoch"))?;
        self.frames.clear();
        self.refs.clear();
        self.pending
            .retain(|_, p| !p.kind.inspection() && !matches!(p.kind, Kind::Breakpoints { .. }));
        Ok(())
    }
    pub fn set_breakpoints(
        &mut self,
        path: &Path,
        revision: u64,
        breakpoints: &[SourceBreakpoint],
        now: Instant,
    ) -> Result<Message> {
        if !self.inspectable()
            || self
                .pending
                .values()
                .any(|p| matches!(p.kind, Kind::ConfigurationDone))
        {
            return Err(Error::WrongState);
        }
        let source = self
            .source
            .as_ref()
            .filter(|s| s.path == path && s.revision == revision)
            .ok_or(Error::NotApproved)?
            .clone();
        if breakpoints.len() > MAX_BREAKPOINTS {
            return Err(Error::Limit("breakpoints"));
        }
        if breakpoints.iter().any(|b| !b.valid()) {
            return Err(Error::Invalid("breakpoint coordinates"));
        }
        // Each replacement invalidates earlier breakpoint results (and,
        // conservatively, the source-dependent inspection handles). Never
        // accept or navigate an older displayed location as the new list.
        if self.next > MAX_SEQ {
            return Err(Error::Limit("message sequence"));
        }
        self.bump_source()?;
        let args = json!({"source":{"path":source.wire_path},"breakpoints":breakpoints});
        self.issue(
            Kind::Breakpoints {
                source,
                requested: breakpoints.to_vec(),
            },
            Some(args),
            now,
        )
    }
    pub fn threads(&mut self, now: Instant) -> Result<Message> {
        if !self.inspectable() {
            return Err(Error::WrongState);
        }
        // Latest snapshot per session/stop; late older lists cannot replace it.
        self.pending.retain(|_, p| !matches!(p.kind, Kind::Threads));
        self.issue(Kind::Threads, None, now)
    }
    fn thread_stopped(&self, id: u32) -> bool {
        self.stopped_threads.contains(&id)
            || (self.all_stopped && !self.running_exceptions.contains(&id))
    }
    fn any_stopped(&self) -> bool {
        self.all_stopped || self.unlocated_stop || !self.stopped_threads.is_empty()
    }
    fn valid_thread(&self, thread: ThreadHandle) -> bool {
        self.state == State::Stopped
            && thread.origin == self.origin()
            && self.known_threads.contains(&thread.id)
            && self.thread_stopped(thread.id)
    }
    pub fn stack_trace(
        &mut self,
        thread: ThreadHandle,
        start: u32,
        levels: u32,
        now: Instant,
    ) -> Result<Message> {
        if !self.valid_thread(thread) {
            return Err(Error::StaleHandle);
        }
        check_page(start, levels)?;
        self.issue(
            Kind::Stack {
                thread,
                start,
                levels,
            },
            Some(json!({"threadId":thread.id,"startFrame":start,"levels":levels})),
            now,
        )
    }
    pub fn scopes(&mut self, frame: FrameHandle, now: Instant) -> Result<Message> {
        if self.state != State::Stopped
            || frame.origin != self.origin()
            || !self.frames.contains_key(&frame.id)
        {
            return Err(Error::StaleHandle);
        }
        self.issue(Kind::Scopes(frame), Some(json!({"frameId":frame.id})), now)
    }
    pub fn variables(
        &mut self,
        reference: VariableHandle,
        filter: Option<VariableFilter>,
        start: u32,
        count: u32,
        now: Instant,
    ) -> Result<Message> {
        if self.state != State::Stopped
            || reference.origin != self.origin()
            || !self.refs.contains(&reference.id)
        {
            return Err(Error::StaleHandle);
        }
        check_page(start, count)?;
        let mut args = json!({"variablesReference":reference.id,"start":start,"count":count});
        if let Some(filter) = filter {
            args["filter"] = json!(match filter {
                VariableFilter::Named => "named",
                VariableFilter::Indexed => "indexed",
            });
        }
        self.issue(
            Kind::Variables {
                reference,
                start,
                count,
            },
            Some(args),
            now,
        )
    }
    /// Caller invokes only after a direct user action in a trusted debug
    /// session. No automated resume/step, restart, reverse or evaluate.
    pub fn resume(
        &mut self,
        thread: ThreadHandle,
        action: Execution,
        single_thread: bool,
        explicitly_requested: bool,
        now: Instant,
    ) -> Result<Message> {
        if !explicitly_requested || !self.target_active() {
            return Err(Error::NotApproved);
        }
        if !self.valid_thread(thread) {
            return Err(Error::StaleHandle);
        }
        if single_thread && !self.capabilities.is_some_and(|c| c.single_thread_execution) {
            return Err(Error::Unsupported("single-thread execution"));
        }
        self.can_issue()?;
        self.invalidate_execution()?;
        self.state = State::Resuming;
        let mut args = json!({"threadId":thread.id});
        if single_thread {
            args["singleThread"] = json!(true);
        }
        self.issue(
            Kind::Resume {
                thread: thread.id,
                action,
                single: single_thread,
            },
            Some(args),
            now,
        )
    }
    /// Pause only an actual reported running thread of the reviewed target.
    /// An acknowledgment is NOT a stopped event and never creates handles.
    pub fn pause(&mut self, thread: ThreadHandle, explicitly_requested: bool, now: Instant) -> Result<Message> {
        if !explicitly_requested || !self.target_active() { return Err(Error::NotApproved); }
        if self.state != State::Running || thread.origin != self.origin()
            || !self.known_threads.contains(&thread.id) || self.thread_stopped(thread.id)
        { return Err(Error::StaleHandle); }
        if self.pending.values().any(|p| matches!(p.kind, Kind::Pause)) { return Err(Error::WrongState); }
        self.issue(Kind::Pause, Some(json!({"threadId":thread.id})), now)
    }
    /// Explicit detach request only when the adapter advertises that it can
    /// honor terminateDebuggee=false. No process controls supplied here.
    pub fn disconnect(&mut self, approved: bool, now: Instant) -> Result<Message> {
        if !approved {
            return Err(Error::NotApproved);
        }
        if !matches!(
            self.state,
            State::AwaitingInitialized
                | State::Configuring
                | State::Running
                | State::Stopped
                | State::Resuming
        ) {
            return Err(Error::WrongState);
        }
        if !self
            .capabilities
            .is_some_and(|c| c.can_express_no_terminate)
        {
            return Err(Error::Unsupported(
                "adapter cannot promise to honor nonterminating disconnect",
            ));
        }
        if self.next > MAX_SEQ {
            return Err(Error::Limit("message sequence"));
        }
        self.pending.clear();
        self.clear_stopped();
        self.invalidate_execution()?;
        self.state = State::Disconnecting;
        self.issue(
            Kind::Disconnect,
            Some(json!({"restart":false,"terminateDebuggee":false})),
            now,
        )
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn fail_transport_model(&mut self) {
        self.end(State::Failed);
    }
    pub fn close_transport_model(&mut self) {
        self.end(State::Closed);
    }
    fn end(&mut self, state: State) {
        self.state = state;
        self.pending.clear();
        self.known_threads.clear();
        self.frames.clear();
        self.refs.clear();
        self.clear_stopped();
        self.source = None;
    }
    fn clear_stopped(&mut self) {
        self.all_stopped = false;
        self.stopped_threads.clear();
        self.running_exceptions.clear();
        self.unlocated_stop = false;
    }
    fn invalidate_execution(&mut self) -> Result<()> {
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or(Error::Limit("pause epoch"))?;
        self.frames.clear();
        self.refs.clear();
        self.pending.retain(|_, p| {
            !p.kind.inspection() && !matches!(p.kind, Kind::Resume { .. } | Kind::Pause)
        });
        Ok(())
    }
    /// Bounded timer bookkeeping. Failure of a state-changing request leaves
    /// execution unknown; fail closed instead of guessing the target state.
    pub fn expire(&mut self, now: Instant) -> Vec<Update> {
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter_map(|(id, p)| (now >= p.deadline).then_some(*id))
            .collect();
        let mut updates = vec![];
        let mut fatal = false;
        for id in expired {
            if let Some(p) = self.pending.remove(&id) {
                updates.push(Update::TimedOut {
                    command: p.kind.command(),
                });
                fatal |= p.kind.critical();
            }
        }
        if fatal {
            self.end(State::Failed);
        }
        updates
    }
    /// Incoming stream is scoped by a session ID from its owner. Stale
    /// sessions, duplicated adapter sequence numbers and superseded replies
    /// are ignored. Structurally invalid data fail closed.
    pub fn receive(
        &mut self,
        session: SessionId,
        message: Message,
        now: Instant,
    ) -> Result<Update> {
        if session != self.id || self.state == State::Failed {
            return Ok(Update::Ignored);
        }
        // Adapters may publish termination before the target exit code or
        // trailing console output. While the bounded transport drains, accept
        // only those observations from a naturally terminated reviewed target;
        // never reopen the session or dispatch another request.
        if self.state == State::Closed && !(self.target_terminated
            && matches!(&message, Message::Event { event, .. } if matches!(event.as_str(), "exited" | "output")))
        {
            return Ok(Update::Ignored);
        }
        if let Err(e) = message.validate() {
            self.end(State::Failed);
            return Err(e.into());
        }
        if message.seq() <= self.last_adapter_seq {
            return Ok(Update::Ignored);
        }
        self.last_adapter_seq = message.seq();
        let result = match message {
            Message::Request { seq, command, .. } => self.deny_reverse(seq, command),
            Message::Response {
                request_seq,
                command,
                success,
                message,
                body,
                ..
            } => self.response(request_seq, &command, success, message, body, now),
            Message::Event { event, body, .. } => self.event(&event, body),
        };
        if result.is_err() {
            self.end(State::Failed);
        }
        result
    }
    fn deny_reverse(&mut self, request_seq: u32, command: String) -> Result<Update> {
        let reply = Message::Response {
            seq: self.seq()?,
            request_seq,
            command: command.clone(),
            success: false,
            message: Some("Fe Code does not execute reverse adapter requests".into()),
            body: None,
        };
        Ok(Update::RefusedReverseRequest { command, reply })
    }
    fn response(
        &mut self,
        request: u32,
        command: &str,
        success: bool,
        message: Option<String>,
        body: Option<Value>,
        now: Instant,
    ) -> Result<Update> {
        let Some(p) = self.pending.remove(&request) else {
            return Ok(Update::Ignored);
        };
        if p.kind.command() != command {
            return Err(Error::Invalid("response command does not match request"));
        }
        if now >= p.deadline {
            if p.kind.critical() {
                self.end(State::Failed);
            }
            return Ok(Update::TimedOut {
                command: p.kind.command(),
            });
        }
        if p.kind.inspection() && !self.is_current(p.origin) {
            return Ok(Update::Ignored);
        }
        if matches!(p.kind, Kind::Breakpoints { .. }) && p.origin.source_epoch != self.source_epoch
        {
            return Ok(Update::Ignored);
        }
        if matches!(p.kind, Kind::Resume { .. } | Kind::Pause)
            && p.origin.stop_epoch != self.epoch
        {
            return Ok(Update::Ignored);
        }
        if !success {
            let command = p.kind.command();
            match p.kind {
                Kind::Resume { .. } => self.state = State::Stopped,
                Kind::Initialize | Kind::Launch | Kind::ConfigurationDone | Kind::Disconnect => self.end(State::Failed),
                _ => {}
            }
            return Ok(Update::RequestFailed {
                command,
                message: literal(
                    message.as_deref().unwrap_or("Adapter rejected request"),
                    MAX_TEXT,
                )?,
            });
        }
        let current = self.origin();
        match p.kind {
            Kind::Initialize => {
                let caps: Capabilities = serde_json::from_value(body.unwrap_or_else(|| json!({})))
                    .map_err(|_| Error::Invalid("initialize capabilities"))?;
                self.capabilities = Some(caps);
                self.state = if self.initialized_event {
                    State::Configuring
                } else {
                    State::AwaitingInitialized
                };
                Ok(Update::Initialized(caps))
            }
            Kind::Launch => {
                self.launch_acknowledged = true;
                if self.target_active() && matches!(self.state, State::AwaitingInitialized | State::Configuring) {
                    self.state = State::Running;
                }
                Ok(Update::LaunchAccepted)
            }
            Kind::ConfigurationDone => {
                self.configuration_complete = true;
                if self.state == State::Configuring { self.state = State::Running; }
                Ok(Update::Configured)
            }
            Kind::Pause => Ok(Update::PauseAccepted),
            Kind::Threads => self.parse_threads(body, current),
            Kind::Stack {
                thread,
                start,
                levels,
            } => self.parse_stack(body, current, thread, start, levels),
            Kind::Scopes(frame) => self.parse_scopes(body, current, frame),
            Kind::Variables {
                reference,
                start,
                count,
            } => self.parse_variables(body, current, reference, start, count),
            Kind::Breakpoints { source, requested } => {
                self.parse_breakpoints(body, current, source, requested)
            }
            Kind::Resume {
                thread,
                action,
                single,
            } => {
                let all = if action == Execution::Continue {
                    optional_bool(body.as_ref(), "allThreadsContinued")?.unwrap_or(true)
                } else {
                    !single
                };
                self.continued(thread, all)
            }
            Kind::Disconnect => {
                self.end(State::Closed);
                Ok(Update::Closed)
            }
        }
    }
    fn event(&mut self, event: &str, body: Option<Value>) -> Result<Update> {
        match event {
            "initialized"
                if matches!(
                    self.state,
                    State::Initializing | State::AwaitingInitialized | State::Configuring
                ) =>
            {
                self.initialized_event = true;
                if self.capabilities.is_some() {
                    self.state = State::Configuring;
                    Ok(Update::ConfigurationReady)
                } else {
                    Ok(Update::Ignored)
                }
            }
            "stopped"
                if matches!(
                    self.state,
                    State::Configuring | State::Running | State::Stopped | State::Resuming
                ) =>
            {
                let b = body.as_ref().ok_or(Error::Invalid("stopped body"))?;
                let reason = string(b, "reason", MAX_NAME)?;
                let thread = optional_id(b, "threadId")?;
                let all = optional_bool(Some(b), "allThreadsStopped")?.unwrap_or(false);
                if let Some(id) = thread {
                    if !self.known_threads.contains(&id) && self.known_threads.len() >= MAX_THREADS
                    {
                        return Err(Error::Limit("threads"));
                    }
                    if !self.stopped_threads.contains(&id)
                        && self.stopped_threads.len() >= MAX_THREADS
                    {
                        return Err(Error::Limit("stopped threads"));
                    }
                    self.known_threads.insert(id);
                    self.stopped_threads.insert(id);
                    self.running_exceptions.remove(&id);
                }
                if all {
                    self.all_stopped = true;
                    self.running_exceptions.clear();
                }
                self.unlocated_stop |= thread.is_none() && !all;
                self.invalidate_execution()?;
                self.state = State::Stopped;
                let origin = self.origin();
                Ok(Update::Stopped(Stopped {
                    origin,
                    reason,
                    thread: thread.map(|id| ThreadHandle { origin, id }),
                    all_threads: all,
                }))
            }
            "continued"
                if matches!(
                    self.state,
                    State::Running | State::Stopped | State::Resuming
                ) =>
            {
                let b = body.as_ref().ok_or(Error::Invalid("continued body"))?;
                self.continued(
                    id(b, "threadId")?,
                    optional_bool(Some(b), "allThreadsContinued")?.unwrap_or(true),
                )
            }
            "output" if self.target_requested && self.state != State::Disconnecting => {
                self.output(body)
            }
            "exited" if self.target_requested && self.state != State::Disconnecting => {
                let code = body.as_ref().and_then(|b| b.get("exitCode")).and_then(Value::as_i64)
                    .and_then(|n| i32::try_from(n).ok()).ok_or(Error::Invalid("target exit code"))?;
                if let Some(prior) = self.target_exit_code {
                    if prior != code {
                        return Err(Error::Invalid("conflicting target exit code"));
                    }
                    return Ok(Update::Ignored);
                }
                self.target_exit_code = Some(code);
                // Preserve a preceding terminated event; a late exit-code
                // report cannot restore active state or any handle.
                if self.state != State::Closed {
                    self.end(State::TargetExited);
                }
                Ok(Update::TargetExited { code })
            }
            "terminated" => {
                self.target_terminated = self.target_requested && self.state != State::Disconnecting;
                self.end(State::Closed);
                Ok(Update::Closed)
            }
            "invalidated" if self.inspectable() => {
                self.invalidate_execution()?;
                Ok(Update::InspectionInvalidated)
            }
            "thread" if self.inspectable() => {
                let data = body.as_ref().ok_or(Error::Invalid("thread event body"))?;
                let thread = id(data, "threadId")?;
                match data.get("reason").and_then(Value::as_str) {
                    Some("exited") => {
                        self.known_threads.remove(&thread);
                        self.stopped_threads.remove(&thread);
                        self.running_exceptions.remove(&thread);
                    }
                    Some("started") => {
                        if self.known_threads.len() >= MAX_THREADS
                            && !self.known_threads.contains(&thread)
                        {
                            return Err(Error::Limit("threads"));
                        }
                        self.known_threads.insert(thread);
                        // A thread starting after an all-thread stop is not
                        // known to be stopped without a new stop event.
                        if self.all_stopped {
                            if self.running_exceptions.len() >= MAX_THREADS
                                && !self.running_exceptions.contains(&thread)
                            {
                                return Err(Error::Limit("running threads"));
                            }
                            self.running_exceptions.insert(thread);
                        }
                    }
                    _ => return Ok(Update::Ignored),
                }
                self.invalidate_execution()?;
                if self.state == State::Stopped && !self.any_stopped() {
                    self.state = State::Running;
                }
                Ok(Update::InspectionInvalidated)
            }
            // No automatic processing of links, terminal escape sequences,
            // capability changes or unsolicited breakpoint events. No
            // source/readMemory/evaluate/attach requests.
            _ => Ok(Update::Ignored),
        }
    }
    fn output(&self, body: Option<Value>) -> Result<Update> {
        let value = body.as_ref().ok_or(Error::Invalid("output event body"))?;
        let channel = match value.get("category") {
            None => OutputChannel::Console,
            Some(category) => match category.as_str() {
                Some("stdout") => OutputChannel::Stdout,
                Some("stderr") => OutputChannel::Stderr,
                Some("console" | "important") => OutputChannel::Console,
                // Telemetry/unknown categories are never forwarded, displayed
                // or interpreted as real target stdout.
                Some(_) => return Ok(Update::Ignored),
                None => return Err(Error::Invalid("output category")),
            },
        };
        let raw = value.get("output").and_then(Value::as_str)
            .ok_or(Error::Invalid("output text"))?;
        let mut text = String::with_capacity(raw.len().min(MAX_OUTPUT_BYTES));
        let mut truncated = false;
        for c in raw.chars() {
            let escape = (c.is_control() && c != '\n' && c != '\t')
                || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}');
            if escape {
                let escaped = c.escape_unicode();
                // escape_unicode is at most 10 ASCII bytes (no allocation).
                if text.len() + escaped.clone().count() > MAX_OUTPUT_BYTES {
                    truncated = true;
                    break;
                }
                text.extend(escaped);
            } else {
                if text.len() + c.len_utf8() > MAX_OUTPUT_BYTES {
                    truncated = true;
                    break;
                }
                text.push(c);
            }
        }
        if text.is_empty() && !truncated {
            return Ok(Update::Ignored);
        }
        // Ignore source metadata, groups, locations, data payload and object
        // references. Nothing here can acquire handles or navigate/execute.
        Ok(Update::Output(OutputChunk { channel, text, truncated }))
    }
    fn continued(&mut self, thread: u32, all: bool) -> Result<Update> {
        if all {
            self.clear_stopped();
        } else {
            self.stopped_threads.remove(&thread);
            if self.all_stopped {
                if !self.running_exceptions.contains(&thread)
                    && self.running_exceptions.len() >= MAX_THREADS
                {
                    return Err(Error::Limit("running threads"));
                }
                self.running_exceptions.insert(thread);
            }
        }
        self.invalidate_execution()?;
        let still = self.any_stopped();
        self.state = if still {
            State::Stopped
        } else {
            State::Running
        };
        Ok(Update::Continued {
            origin: self.origin(),
            still_stopped: still,
        })
    }
    fn parse_threads(&mut self, body: Option<Value>, origin: Origin) -> Result<Update> {
        let rows = array(body.as_ref(), "threads", MAX_THREADS)?;
        let mut ids = BTreeSet::new();
        let mut names = Vec::with_capacity(rows.len());
        for row in rows {
            let id = id(row, "id")?;
            if !ids.insert(id) {
                return Err(Error::Invalid("duplicate thread ID"));
            }
            names.push((id, string(row, "name", MAX_NAME)?));
        }
        let origin = if !self.known_threads.is_subset(&ids) {
            // The authoritative new list removed a thread. Invalidate frame
            // and variable handles (even for unaffected threads) to prevent
            // old handles becoming valid if IDs are reused after an exit.
            self.stopped_threads.retain(|id| ids.contains(id));
            self.running_exceptions.retain(|id| ids.contains(id));
            self.invalidate_execution()?;
            self.origin()
        } else {
            origin
        };
        self.known_threads = ids;
        let parsed = names
            .into_iter()
            .map(|(id, name)| Thread {
                handle: ThreadHandle { origin, id },
                name,
                stopped: self.thread_stopped(id),
            })
            .collect();
        Ok(Update::Threads {
            origin,
            rows: parsed,
        })
    }
    fn parse_stack(
        &mut self,
        body: Option<Value>,
        origin: Origin,
        thread: ThreadHandle,
        start: u32,
        levels: u32,
    ) -> Result<Update> {
        if !self.valid_thread(thread) {
            return Ok(Update::Ignored);
        }
        let rows = array(body.as_ref(), "stackFrames", levels as usize)?;
        let total = body
            .as_ref()
            .map(|b| optional_id(b, "totalFrames"))
            .transpose()?
            .flatten();
        if total.is_some_and(|t| t < start.saturating_add(rows.len() as u32)) {
            return Err(Error::Invalid("inconsistent stack total"));
        }
        let mut frame_ids = BTreeSet::new();
        let mut parsed = Vec::with_capacity(rows.len());
        for row in rows {
            let frame_id = id(row, "id")?;
            if !frame_ids.insert(frame_id)
                || self
                    .frames
                    .get(&frame_id)
                    .is_some_and(|old| *old != thread.id)
            {
                return Err(Error::Invalid("duplicate/conflicting frame ID"));
            }
            let line = id(row, "line")?;
            let column = id(row, "column")?;
            let location = self.location(row.get("source"), line, Some(column), origin, false)?;
            parsed.push(StackFrame {
                handle: FrameHandle {
                    origin,
                    id: frame_id,
                },
                name: string(row, "name", MAX_NAME)?,
                source_unavailable: location.is_none(),
                location,
            });
        }
        let additions = frame_ids
            .iter()
            .filter(|id| !self.frames.contains_key(id))
            .count();
        self.check_handles(additions)?;
        self.frames
            .extend(frame_ids.into_iter().map(|id| (id, thread.id)));
        Ok(Update::Stack {
            origin,
            thread,
            start,
            rows: parsed,
            total,
        })
    }
    fn parse_scopes(
        &mut self,
        body: Option<Value>,
        origin: Origin,
        frame: FrameHandle,
    ) -> Result<Update> {
        if !self.frames.contains_key(&frame.id) {
            return Ok(Update::Ignored);
        }
        let rows = array(body.as_ref(), "scopes", MAX_ROWS)?;
        let mut ids = BTreeSet::new();
        let mut parsed = Vec::with_capacity(rows.len());
        for row in rows {
            let reference = id(row, "variablesReference")?;
            let variables = (reference > 0).then_some(VariableHandle {
                origin,
                id: reference,
            });
            if reference > 0 {
                ids.insert(reference);
            }
            parsed.push(Scope {
                name: string(row, "name", MAX_NAME)?,
                variables,
                expensive: bool_field(row, "expensive")?,
                named_variables: optional_id(row, "namedVariables")?,
                indexed_variables: optional_id(row, "indexedVariables")?,
            });
        }
        self.register_refs(ids)?;
        Ok(Update::Scopes {
            origin,
            frame,
            rows: parsed,
        })
    }
    fn parse_variables(
        &mut self,
        body: Option<Value>,
        origin: Origin,
        reference: VariableHandle,
        start: u32,
        count: u32,
    ) -> Result<Update> {
        if !self.refs.contains(&reference.id) {
            return Ok(Update::Ignored);
        }
        let rows = array(body.as_ref(), "variables", count as usize)?;
        let mut ids = BTreeSet::new();
        let mut parsed = Vec::with_capacity(rows.len());
        for row in rows {
            let child = id(row, "variablesReference")?;
            let lazy = optional_bool(row.get("presentationHint"), "lazy")?.unwrap_or(false);
            let children = (child > 0 && !lazy).then_some(VariableHandle { origin, id: child });
            if children.is_some() {
                ids.insert(child);
            }
            parsed.push(Variable {
                name: string(row, "name", MAX_NAME)?,
                value: string(row, "value", MAX_TEXT)?,
                type_name: optional_string(row, "type", MAX_NAME)?,
                children,
                named_variables: optional_id(row, "namedVariables")?,
                indexed_variables: optional_id(row, "indexedVariables")?,
                lazy_unavailable: lazy,
            });
        }
        self.register_refs(ids)?;
        Ok(Update::Variables {
            origin,
            reference,
            start,
            rows: parsed,
        })
    }
    fn check_handles(&self, additions: usize) -> Result<()> {
        if self.frames.len() + self.refs.len() + additions > MAX_HANDLES {
            return Err(Error::Limit("pause handles"));
        }
        Ok(())
    }
    fn register_refs(&mut self, ids: BTreeSet<u32>) -> Result<()> {
        self.check_handles(ids.difference(&self.refs).count())?;
        self.refs.extend(ids);
        Ok(())
    }
    fn parse_breakpoints(
        &self,
        body: Option<Value>,
        origin: Origin,
        source: SourceGrant,
        requested: Vec<SourceBreakpoint>,
    ) -> Result<Update> {
        if self.source.as_ref() != Some(&source) {
            return Ok(Update::Ignored);
        }
        let rows = array(body.as_ref(), "breakpoints", MAX_BREAKPOINTS)?;
        if rows.len() != requested.len() {
            return Err(Error::Invalid("breakpoint response count"));
        }
        let mut parsed = Vec::with_capacity(rows.len());
        for (row, requested) in rows.iter().zip(requested) {
            let line = optional_id(row, "line")?;
            let column = optional_id(row, "column")?;
            let location = line
                .map(|l| self.location(row.get("source"), l, column, origin, true))
                .transpose()?
                .flatten();
            parsed.push(Breakpoint {
                requested,
                adapter_id: optional_id(row, "id")?,
                verified: bool_field(row, "verified")?,
                message: optional_string(row, "message", MAX_TEXT)?,
                location,
            });
        }
        Ok(Update::Breakpoints {
            origin,
            path: source.path,
            revision: source.revision,
            rows: parsed,
        })
    }
    fn location(
        &self,
        source: Option<&Value>,
        line: u32,
        column: Option<u32>,
        origin: Origin,
        allow_missing_source: bool,
    ) -> Result<Option<SourceLocation>> {
        let Some(grant) = self.source.as_ref() else {
            return Ok(None);
        };
        if line == 0 || line > MAX_LINE || column.is_some_and(|c| c == 0 || c > MAX_LINE) {
            return Ok(None);
        }
        let same = match source {
            None => allow_missing_source,
            Some(value) => {
                optional_id(value, "sourceReference")?.unwrap_or(0) == 0
                    && value.get("path").and_then(Value::as_str) == Some(grant.wire_path.as_str())
            }
        };
        if !same {
            return Ok(None);
        }
        Ok(Some(SourceLocation {
            origin,
            path: grant.path.clone(),
            revision: grant.revision,
            line,
            column,
        }))
    }
}
fn check_page(start: u32, count: u32) -> Result<()> {
    if start > MAX_SEQ
        || count == 0
        || count as usize > MAX_ROWS
        || start.checked_add(count).is_none_or(|end| end > MAX_SEQ)
    {
        return Err(Error::Limit("inspection page"));
    }
    Ok(())
}
fn array<'a>(body: Option<&'a Value>, name: &str, max: usize) -> Result<&'a [Value]> {
    let items = body
        .and_then(|b| b.get(name))
        .and_then(Value::as_array)
        .ok_or(Error::Invalid("expected response array"))?;
    if items.len() > max {
        return Err(Error::Limit("response rows"));
    }
    Ok(items)
}
fn id(value: &Value, key: &str) -> Result<u32> {
    optional_id(value, key)?.ok_or(Error::Invalid("missing numeric field"))
}
fn optional_id(value: &Value, key: &str) -> Result<Option<u32>> {
    value
        .get(key)
        .map(|v| {
            v.as_u64()
                .filter(|n| *n <= MAX_SEQ as u64)
                .map(|n| n as u32)
                .ok_or(Error::Invalid("invalid numeric field"))
        })
        .transpose()
}
fn optional_bool(value: Option<&Value>, key: &str) -> Result<Option<bool>> {
    value
        .and_then(|b| b.get(key))
        .map(|v| v.as_bool().ok_or(Error::Invalid("invalid boolean field")))
        .transpose()
}
fn bool_field(value: &Value, key: &str) -> Result<bool> {
    optional_bool(Some(value), key)?.ok_or(Error::Invalid("missing boolean field"))
}
fn literal(s: &str, max: usize) -> Result<String> {
    if s.len() > max {
        return Err(Error::Limit("display string"));
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control()
            || matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
        if out.len() > max {
            return Err(Error::Limit("escaped display string"));
        }
    }
    Ok(out)
}
fn string(value: &Value, key: &str, max: usize) -> Result<String> {
    optional_string(value, key, max)?.ok_or(Error::Invalid("missing display string"))
}
fn optional_string(value: &Value, key: &str, max: usize) -> Result<Option<String>> {
    value
        .get(key)
        .map(|v| {
            literal(
                v.as_str().ok_or(Error::Invalid("invalid string field"))?,
                max,
            )
        })
        .transpose()
}
