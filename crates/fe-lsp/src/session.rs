//! One explicitly approved local server. This is a transport and lifecycle
//! boundary, not an OS sandbox for arbitrary programs.
use crate::{
    initialize, read_message, write_message, Diagnostic, DiagnosticStore, Message, Position,
    PublishDiagnostics, PublishOutcome, RequestId, RpcError, QueryFailure, QueryReply, ReplyOrigin, CompletionEdit, DefinitionLocation,
};
use fe_buffer::Document;
use crate::semantic;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, Metadata},
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

const MAX_QUEUE: usize = 8;
const MAX_PENDING: usize = 32;
const MAX_DOC_BYTES: usize = 512 * 1024;
const MAX_TEXT_TOTAL: usize = 8 * 1024 * 1024;
const INIT_ID: i32 = 1;

#[derive(Debug)]
pub struct SessionError(String);
impl fmt::Display for SessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for SessionError {}
fn err(message: impl Into<String>) -> SessionError { SessionError(message.into()) }
impl From<io::Error> for SessionError {
    fn from(e: io::Error) -> Self { err(e.to_string()) }
}
impl From<crate::Error> for SessionError {
    fn from(e: crate::Error) -> Self { err(e.to_string()) }
}
impl From<crate::StoreError> for SessionError {
    fn from(e: crate::StoreError) -> Self { err(e.to_string()) }
}
impl From<fe_buffer::EditError> for SessionError {
    fn from(e: fe_buffer::EditError) -> Self { err(e.to_string()) }
}
type Result<T> = std::result::Result<T, SessionError>;

#[derive(Debug, PartialEq, Eq)]
struct Fingerprint {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    mode: u32,
    #[cfg(unix)]
    ctime: (i64,i64),
}
impl Fingerprint {
    fn new(m: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: m.len(), modified: m.modified().ok(),
            #[cfg(unix)] dev: m.dev(),
            #[cfg(unix)] ino: m.ino(),
            #[cfg(unix)] mode: m.mode(),
            #[cfg(unix)] ctime: (m.ctime(),m.ctime_nsec()),
        }
    }
}

/// Construct only from an explicit user approval of the *canonical* native
/// language-server executable. No argument, workspace config, PATH search, or
/// script input is accepted. A trusted executable is still a native OS program
/// with the user's permissions. This token is not a sandbox or signature check.
#[derive(Debug)]
pub struct ApprovedServer {
    executable: PathBuf,
    fingerprint: Fingerprint,
}
impl ApprovedServer {
    pub fn from_user_selection(executable: impl AsRef<Path>) -> Result<Self> {
        let executable = executable.as_ref();
        if !executable.is_absolute() {
            return Err(err("Choose an absolute local language-server executable; no PATH lookup."));
        }
        let path = fs::canonicalize(executable)?;
        // A native executable header alone also describes common shells and
        // interpreters. Refuse those explicit selections; this is a misuse
        // guard, not a proof that an arbitrary binary implements LSP.
        let name=path.file_name().and_then(|n|n.to_str()).unwrap_or("").to_ascii_lowercase();
        let name=name.strip_suffix(".exe").unwrap_or(&name);
        if matches!(name,"sh"|"bash"|"zsh"|"dash"|"fish"|"ksh"|"csh"|"tcsh"|"pwsh"|"powershell"|"cmd"|"busybox"|"node"|"deno"|"bun"|"perl"|"ruby"|"lua"|"swift")
            || name.starts_with("python")&&name[6..].chars().all(|c|c.is_ascii_digit()||c=='.') {
            return Err(err("Select a real native language-server binary, not a shell or interpreter."));
        }
        let fingerprint = inspect_binary(&path)?;
        Ok(Self { executable:path, fingerprint })
    }
    pub fn executable(&self) -> &Path { &self.executable }
    fn recheck(&self) -> Result<()> {
        if fs::canonicalize(&self.executable)? != self.executable
            || inspect_binary(&self.executable)? != self.fingerprint {
            return Err(err("Selected executable changed; ask for a fresh approval."));
        }
        Ok(())
    }
}
fn inspect_binary(path: &Path) -> Result<Fingerprint> {
    if !fs::metadata(path)?.is_file() {
        return Err(err("Language server must be a regular native executable."));
    }
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(err("Language server must be a regular native executable."));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 == 0 {
            return Err(err("Selected file lacks executable permission."));
        }
    }
    let mut header=[0;4];
    file.read_exact(&mut header)?;
    let native = if cfg!(target_os="macos") {
        matches!(header, [0xcf,0xfa,0xed,0xfe] | [0xce,0xfa,0xed,0xfe] | [0xfe,0xed,0xfa,0xcf] | [0xfe,0xed,0xfa,0xce] | [0xca,0xfe,0xba,0xbe] | [0xbe,0xba,0xfe,0xca] | [0xca,0xfe,0xba,0xbf] | [0xbf,0xba,0xfe,0xca])
    } else if cfg!(target_os="linux") {
        header==[0x7f,b'E',b'L',b'F']
    } else if cfg!(target_os="windows") {
        header[..2]==[b'M',b'Z']
    } else { false };
    if !native {
        return Err(err("Only native executable files are supported; scripts are not accepted."));
    }
    Ok(Fingerprint::new(&metadata))
}

#[derive(Clone, Copy, Debug)]
pub struct Timeouts {
    pub initialize: Duration,
    pub request: Duration,
    pub shutdown: Duration,
}
impl Default for Timeouts {
    fn default() -> Self {
        Self { initialize:Duration::from_secs(15), request:Duration::from_secs(5), shutdown:Duration::from_secs(3) }
    }
}
impl Timeouts {
    fn bounded(self) -> Self {
        let bound=|v:Duration|v.clamp(Duration::from_millis(100),Duration::from_secs(60));
        Self{initialize:bound(self.initialize), request:bound(self.request), shutdown:bound(self.shutdown)}
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncKind { None, Full, Incremental }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerCapabilities {
    pub open_close: bool,
    pub sync: SyncKind,
    pub hover: bool,
    pub definition: bool,
    pub completion: bool,
    pub references: bool,
    pub document_symbol: bool,
    pub signature_help: bool,
    pub prepare_rename:bool,
    pub quick_fix:bool,
    pub formatting:bool,
    pub navigation:crate::NavigationCapabilities,
}
impl ServerCapabilities {
    fn parse(value: &Value) -> Result<Self> {
        let caps=value.get("capabilities").and_then(Value::as_object).ok_or_else(||err("Initialize response lacks capabilities."))?;
        if let Some(encoding)=caps.get("positionEncoding") {
            if encoding.as_str()!=Some("utf-16") {
                return Err(err("Server requires an unsupported position encoding (UTF-16 only)."));
            }
        }
        let sync=caps.get("textDocumentSync");
        let number=sync.and_then(Value::as_u64);
        let open_close=number.map_or_else(||sync.and_then(|x|x.get("openClose")).and_then(Value::as_bool).unwrap_or(false),|n|n>0);
        let kind=number.or_else(||sync.and_then(|x|x.get("change")).and_then(Value::as_u64)).unwrap_or(0);
        let sync=match kind {0=>SyncKind::None,1=>SyncKind::Full,2=>SyncKind::Incremental,_=>return Err(err("Unsupported document synchronization capability."))};
        let provider=|name:&str|caps.get(name).is_some_and(|x|x.as_bool()==Some(true)||x.is_object());
        // Respect an explicitly advertised kind list; methods with no list can
        // still be manually queried using context.only = quickfix.
        let quick_fix=match caps.get("codeActionProvider"){
            Some(Value::Bool(true))=>true,
            Some(Value::Object(o))=>o.get("codeActionKinds").is_none_or(|ks|ks.as_array().is_some_and(|ks|ks.iter()
                .any(|k|k.as_str().is_some_and(|v|v=="quickfix"||v.starts_with("quickfix."))))),
            _=>false,
        };
        Ok(Self { open_close,sync,quick_fix,navigation:crate::NavigationCapabilities::parse(caps),formatting:provider("documentFormattingProvider"),hover:provider("hoverProvider"),definition:provider("definitionProvider"),completion:provider("completionProvider"),references:provider("referencesProvider"),document_symbol:provider("documentSymbolProvider"),signature_help:caps.get("signatureHelpProvider").is_some_and(Value::is_object),prepare_rename:caps.get("renameProvider").and_then(|v|v.get("prepareProvider")).and_then(Value::as_bool)==Some(true) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryKind { Hover, Definition, Completion, References, DocumentSymbol, SignatureHelp, PrepareRename, Rename, QuickFix, Format, Navigation(crate::NavigationProvider) }
impl QueryKind {
    fn method(self) -> &'static str {
        match self {Self::Navigation(provider)=>provider.method(),Self::Format=>"textDocument/formatting",Self::QuickFix=>"textDocument/codeAction",Self::Hover=>"textDocument/hover",Self::Definition=>"textDocument/definition",Self::Completion=>"textDocument/completion",Self::References=>"textDocument/references",Self::DocumentSymbol=>"textDocument/documentSymbol",Self::SignatureHelp=>"textDocument/signatureHelp",Self::PrepareRename=>"textDocument/prepareRename",Self::Rename=>"textDocument/rename"}
    }
    fn supported(self, c:ServerCapabilities)->bool {
        match self {Self::Navigation(provider)=>c.navigation.supports(provider),Self::Format=>c.formatting,Self::QuickFix=>c.quick_fix,Self::Hover=>c.hover,Self::Definition=>c.definition,Self::Completion=>c.completion,Self::References=>c.references,Self::DocumentSymbol=>c.document_symbol,Self::SignatureHelp=>c.signature_help,Self::PrepareRename|Self::Rename=>c.prepare_rename}
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionState { Initializing, Ready, ShuttingDown, Exiting, Closed, Failed }
#[derive(Debug)]
pub enum SessionEvent {
    Ready(ServerCapabilities),
    Diagnostics(PublishDiagnostics),
    IgnoredDiagnostics(PublishOutcome),
    Response { id:i32, method:QueryKind, origin:ReplyOrigin, outcome:std::result::Result<QueryReply,QueryFailure> },
    RequestTimedOut { id:i32, method:QueryKind },
    DiscardedResponse { id:i32 },
    ServerRequestDenied { method:String },
    Closed { success:bool },
    Failed(String),
}
struct OpenInfo { version:i32, snapshot:String, approval:crate::SharedRevision, language:String, share_epoch:u64, diagnostic_epoch:Option<u64> }
impl OpenInfo {
    fn matches_document(&self, doc:&Document)->bool {
        self.approval == crate::SharedRevision::of(doc)
    }
}
enum QueryOptions {
    Plain, ReferenceUses,
    Format(crate::FormatOptions), Rename(Box<(crate::PreparedName,String)>),
}
struct Pending { initial_reference_query:bool,format:Option<crate::FormatOptions>,generation:Option<u64>,origin:ReplyOrigin, deadline:Instant,epoch:u64,rename:Option<Box<(crate::PreparedName,String)>> }
#[derive(Default)]
struct SemanticLane{
    legend:Option<Arc<semantic::Legend>>,
    capability_error:Option<semantic::Failure>,
    latest:Option<Arc<semantic::Origin>>,
    pending:Option<(Arc<semantic::Origin>,Instant)>,
    response:Option<semantic::Response>,
}


/// Trim shared text without placing an LSP range boundary inside a UTF-8
/// scalar or a CRLF. Both ends address the previous transmitted document.
fn incremental_change(previous: &str, current: &str) -> Result<Value> {
    let old = previous.as_bytes();
    let new = current.as_bytes();
    let mut start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    while !previous.is_char_boundary(start) {
        start -= 1;
    }
    if start > 0 && old[start - 1] == b'\r' && old.get(start) == Some(&b'\n') {
        start -= 1;
    }

    let mut suffix = old[start..].iter().rev().zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b).count();
    while !previous.is_char_boundary(old.len() - suffix) {
        suffix -= 1;
    }
    let end = old.len() - suffix;
    if end > 0 && old[end - 1] == b'\r' && old.get(end) == Some(&b'\n') {
        suffix -= 1;
    }

    let document = Document::from(previous);
    let range = crate::Range {
        start: Position::from_byte(&document, start)?,
        end: Position::from_byte(&document, old.len() - suffix)?,
    };
    Ok(json!({"range":range,"text":&current[start..new.len() - suffix]}))
}

#[derive(Default)]
struct Control {
    abort: AtomicBool,
    eof: AtomicBool,
    deadline: Mutex<Option<Instant>>,
    fault: Mutex<Option<String>>,
    terminal: Mutex<Option<std::result::Result<ExitStatus,String>>>,
}
fn lock<T>(m:&Mutex<T>)->std::sync::MutexGuard<'_,T> { m.lock().unwrap_or_else(|e|e.into_inner()) }
impl Control {
    fn fail(&self, reason:impl Into<String>) {
        let mut fault=lock(&self.fault);
        if fault.is_none() { *fault=Some(reason.into()); }
        self.abort.store(true,Ordering::Release);
    }
    fn deadline(&self,duration:Option<Duration>) { *lock(&self.deadline)=duration.map(|d|Instant::now()+d); }
}
fn supervise(mut child:Child, control:Arc<Control>, _scratch:tempfile::TempDir) {
    let mut eof_at=None;
    loop {
        match child.try_wait() {
            Ok(Some(status))=>{
                let fault=lock(&control.fault).take();
                *lock(&control.terminal)=Some(fault.map_or(Ok(status),Err));
                return;
            }
            Err(e)=>control.fail(format!("Unable to query language-server process: {e}")),
            Ok(None)=>{}
        }
        if lock(&control.deadline).is_some_and(|at|Instant::now()>=at) {
            control.fail("Language-server lifecycle timed out.");
        }
        if control.eof.load(Ordering::Acquire) {
            let since=eof_at.get_or_insert_with(Instant::now);
            if since.elapsed()>Duration::from_millis(250) {
                control.fail("Language server closed stdout but did not exit.");
            }
        }
        if control.abort.load(Ordering::Acquire) {
            // This is the exact started Child, not a process-name/global kill.
            let _=child.kill();
            let result=child.wait().map_err(|e|e.to_string());
            let fault=lock(&control.fault).take();
            *lock(&control.terminal)=Some(fault.map_or(result,Err));
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Main-side session handle. Child ownership and reaping are delegated to a
/// supervisor. Pipe IO never blocks the workbench event loop. A bounded,
/// serialized outbox and bounded message inbox enforce backpressure; overflow
/// on the incoming side fails the session, rather than silently dropping data.
pub struct LocalSession {
    session_identity:Arc<()>,
    state:SessionState,
    control:Arc<Control>,
    outgoing:Option<SyncSender<Vec<u8>>>,
    incoming:Receiver<Message>,
    timeouts:Timeouts,
    caps:Option<ServerCapabilities>,
    next_id:i32,
    next_version:i32,
    shutdown_id:Option<i32>,
    docs:BTreeMap<String,OpenInfo>,
    diagnostics:DiagnosticStore,
    pending:BTreeMap<i32,Pending>,
    semantic:SemanticLane,
}
impl LocalSession {
    pub fn start(approval:ApprovedServer)->Result<Self> {
        Self::start_with_timeouts(approval,Timeouts::default())
    }
    pub fn start_with_timeouts(approval:ApprovedServer,timeouts:Timeouts)->Result<Self> {
        let timeouts=timeouts.bounded();
        approval.recheck()?;
        let scratch=tempfile::Builder::new().prefix("fe-lsp-").tempdir()?;
        // Empty environment, neutral private cwd, no PATH discovery or shell.
        // No rootUri/workspace configuration or source file is sent at startup.
        // The approved native program can still access OS resources; this is
        // process isolation for lifecycle, not a security sandbox.
        let mut child=Command::new(&approval.executable)
            .env_clear()
            .env("TMPDIR",scratch.path())
            .current_dir(scratch.path())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
            .spawn()?;
        let stdin=child.stdin.take().expect("piped stdin");
        let stdout=child.stdout.take().expect("piped stdout");
        let (outgoing,rx_out)=mpsc::sync_channel::<Vec<u8>>(MAX_QUEUE);
        let (tx_in,incoming)=mpsc::sync_channel::<Message>(MAX_QUEUE);
        let control=Arc::new(Control::default());
        control.deadline(Some(timeouts.initialize));
        let writer_control=control.clone();
        if let Err(e)=thread::Builder::new().name("fe-lsp-write".into()).spawn(move|| {
            let mut stdin=stdin;
            while let Ok(frame)=rx_out.recv() {
                if writer_control.abort.load(Ordering::Acquire) {break;}
                if let Err(e)=stdin.write_all(&frame).and_then(|_|stdin.flush()) {
                    writer_control.fail(format!("Language-server write failed: {e}"));
                    break;
                }
            }
        }) {
            let _=child.kill(); let _=child.wait();
            return Err(e.into());
        }
        let reader_control=control.clone();
        if let Err(e)=thread::Builder::new().name("fe-lsp-read".into()).spawn(move|| {
            let mut reader=BufReader::new(stdout);
            loop {
                if reader_control.abort.load(Ordering::Acquire) {break;}
                match read_message(&mut reader) {
                    Ok(Some(msg))=>match tx_in.try_send(msg) {
                        Ok(())=>{},
                        Err(TrySendError::Full(_))=>{reader_control.fail("Language-server inbox exceeded its bounded queue.");break;}
                        Err(TrySendError::Disconnected(_))=>break,
                    },
                    Ok(None)=>{reader_control.eof.store(true,Ordering::Release);break;},
                    Err(e)=>{reader_control.fail(format!("Language-server read failed: {e}"));break;}
                }
            }
        }) {
            control.abort.store(true,Ordering::Release);
            let _=child.kill();let _=child.wait();
            return Err(e.into());
        }
        // Put the child in a recoverable startup slot; thread creation failure
        // must not drop a live std::process::Child without terminating it.
        let slot=Arc::new(Mutex::new(Some((child,scratch))));
        let thread_slot=slot.clone();
        let thread_control=control.clone();
        if let Err(e)=thread::Builder::new().name("fe-lsp-supervisor".into()).spawn(move|| {
            if let Some((child,scratch))=lock(&thread_slot).take() {
                supervise(child,thread_control,scratch);
            }
        }) {
            control.abort.store(true,Ordering::Release);
            if let Some((mut child,_))=lock(&slot).take() {let _=child.kill();let _=child.wait();}
            return Err(e.into());
        }
        let session=Self {
            session_identity:Arc::new(()),
            state:SessionState::Initializing,control,outgoing:Some(outgoing),incoming,timeouts,caps:None,next_id:INIT_ID+1,next_version:0,
            shutdown_id:None,docs:BTreeMap::new(),diagnostics:DiagnosticStore::new(),pending:BTreeMap::new(),semantic:SemanticLane::default(),
        };
        session.send(initialize(RequestId::Integer(INIT_ID)))?;
        Ok(session)
    }
    pub fn state(&self)->SessionState { self.state }
    pub fn capabilities(&self)->Option<ServerCapabilities> { self.caps }
    fn send(&self,message:Message)->Result<()> {
        let tx=self.outgoing.as_ref().ok_or_else(||err("Language server is closing."))?;
        let mut frame=Vec::new();
        write_message(&mut frame,&message)?;
        tx.try_send(frame).map_err(|e|match e {
            TrySendError::Full(_)=>err("Language-server outbox is full; try again."),
            TrySendError::Disconnected(_)=>err("Language-server writer stopped."),
        })
    }
    fn notify(&self,method:&str,params:Option<Value>)->Result<()> {
        self.send(Message::Notification{method:method.into(),params})
    }
    fn ready(&self)->Result<ServerCapabilities> {
        if self.state!=SessionState::Ready {return Err(err("Language server is not ready."));}
        self.caps.ok_or_else(||err("Missing server capabilities."))
    }
    fn next_doc_version(&mut self)->Result<i32>{
        self.next_version=self.next_version.checked_add(1).ok_or_else(||err("Document version limit; restart session."))?;
        Ok(self.next_version)
    }
    fn id(&mut self)->Result<i32>{
        let id=self.next_id;
        self.next_id=self.next_id.checked_add(1).ok_or_else(||err("Request ID limit; restart session."))?;
        Ok(id)
    }
    fn checked_text(&self,doc:&Document,old_bytes:usize)->Result<String>{
        let len=doc.len_bytes();
        let total:usize=self.docs.values().map(|d|d.snapshot.len()).sum();
        if len>MAX_DOC_BYTES || total.saturating_sub(old_bytes).saturating_add(len)>MAX_TEXT_TOTAL {
            return Err(err("Language sync exceeds bounded document size (512 KiB/file, 8 MiB/session)."));
        }
        Ok(doc.to_string())
    }
    /// Explicitly open an approved document URI, sending only this document.
    /// Version numbers are generated session-wide; exact synchronized text is tracked
    /// so a stale query cannot be issued against edited-but-unsent text.
    pub fn did_open(&mut self,uri:String,language_id:&str,doc:&Document)->Result<i32>{
        let caps=self.ready()?;
        if !caps.open_close || caps.sync==SyncKind::None {return Err(err("Server does not support document synchronization."));}
        if language_id.is_empty()||language_id.len()>128 {return Err(err("Invalid language identifier."));}
        let text=self.checked_text(doc,0)?;
        let version=self.next_doc_version()?;
        self.diagnostics.open(uri.clone(),version)?;
        let params=json!({"textDocument":{"uri":uri,"languageId":language_id,"version":version,"text":text.clone()}});
        if let Err(e)=self.notify("textDocument/didOpen",Some(params)) {
            self.diagnostics.close(&uri);
            return Err(e);
        }
        self.invalidate_semantic_uri(&uri);
        self.docs.insert(uri,OpenInfo{diagnostic_epoch:None,version,snapshot:text,approval:crate::SharedRevision::of(doc),language:language_id.into(),share_epoch:doc.change_epoch()});
        Ok(version)
    }
    /// Compute one replacement against the last successfully queued snapshot
    /// for incremental servers, including edits grouped between manual syncs.
    pub fn did_change(&mut self,uri:&str,doc:&Document)->Result<i32>{
        let caps=self.ready()?;
        let old=self.docs.get(uri).ok_or_else(||err("Document is not open on this server."))?;
        if old.matches_document(doc) {
            let version=old.version;
            // Explicit re-approval of the same text after undo needs no wire
            // edit, but must not revive a semantic receipt from an older
            // local edit epoch.
            if old.share_epoch!=doc.change_epoch(){
                self.invalidate_semantic_uri(uri);
                self.docs.get_mut(uri).expect("open document").share_epoch=doc.change_epoch();
            }
            return Ok(version);
        }
        let language=old.language.clone();
        let text=self.checked_text(doc,old.snapshot.len())?;
        let change=match caps.sync {
            SyncKind::Full=>json!({"text":text}),
            SyncKind::Incremental=>incremental_change(&old.snapshot,&text)?,
            SyncKind::None=>return Err(err("Server does not support change synchronization.")),
        };
        let version=self.next_doc_version()?;
        self.notify("textDocument/didChange",Some(json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[change]})))?;
        self.diagnostics.change(uri,version)?;
        self.invalidate_semantic_uri(uri);
        self.docs.insert(uri.into(),OpenInfo{diagnostic_epoch:None,version,snapshot:text,approval:crate::SharedRevision::of(doc),language,share_epoch:doc.change_epoch()});
        Ok(version)
    }
    pub fn did_close(&mut self,uri:&str)->Result<()>{
        self.ready()?;
        if !self.docs.contains_key(uri) {return Err(err("Document is not open on this server."));}
        self.notify("textDocument/didClose",Some(json!({"textDocument":{"uri":uri}})))?;
        self.docs.remove(uri);self.diagnostics.close(uri);self.invalidate_semantic_uri(uri);
        Ok(())
    }
    /// Full-only semantic provider capability, negotiated independently of
    /// the interactive providers. Invalid optional legend metadata never
    /// disables an otherwise usable language server.
    pub fn semantic_tokens_legend(&self)->Option<&semantic::Legend>{
        (self.state==SessionState::Ready).then_some(self.semantic.legend.as_deref()).flatten()
    }
    pub fn semantic_tokens_unavailable_reason(&self)->Option<&'static str>{
        if self.state!=SessionState::Ready{Some("Language server is not ready.")}
        else if self.semantic.capability_error.is_some(){Some("Invalid full semantic token capability or legend.")}
        else if self.semantic.legend.is_none(){Some("No full semantic token provider advertised.")}
        else{None}
    }
    /// Start one full document query for exact already shared bytes. No
    /// implicit didOpen/didChange, caret, resultId, or workspace path. Replaces
    /// this separate semantic request only, never hover/rename/etc.
    pub fn request_semantic_tokens_full(&mut self,uri:&str,doc:&Document)->Result<i32>{
        self.ready()?;
        let legend=self.semantic.legend.clone().ok_or_else(||err("Server does not advertise a supported full semantic token provider."))?;
        let info=self.docs.get(uri).filter(|d|d.matches_document(doc)&&d.share_epoch==doc.change_epoch())
            .ok_or_else(||err("Explicitly share this current document revision before requesting semantic tokens."))?;
        if !uri.starts_with("file://"){return Err(err("Semantic tokens require the exact shared local file URI."));}
        let (version,approval,language,source)=(info.version,info.approval,info.language.clone(),Arc::<str>::from(info.snapshot.as_str()));
        self.cancel_semantic_tokens()?;
        let id=self.id()?;
        let origin=Arc::new(semantic::Origin{session:self.session_identity.clone(),uri:uri.into(),version,approval,
            epoch:doc.change_epoch(),id,language,source,legend});
        self.send(Message::Request{id:RequestId::Integer(id),method:"textDocument/semanticTokens/full".into(),
            params:Some(json!({"textDocument":{"uri":uri}}))})?;
        self.semantic.latest=Some(origin.clone());
        self.semantic.pending=Some((origin,Instant::now()+self.timeouts.request));
        Ok(id)
    }
    /// Read the independent semantic-lane response after ordinary poll().
    /// Decode the job on a bounded worker, then check exact live session,
    /// document and receipt again before exposing a batch to any renderer.
    pub fn take_semantic_tokens_response(&mut self)->Option<semantic::Response>{
        self.semantic.response.take()
    }
    fn semantic_origin_current(&self,origin:&Arc<semantic::Origin>,uri:&str,doc:&Document)->bool{
        self.state==SessionState::Ready
            && self.semantic.latest.as_ref().is_some_and(|o|Arc::ptr_eq(o,origin))
            && Arc::ptr_eq(&self.session_identity,&origin.session)
            && self.semantic.legend.as_ref().is_some_and(|l|Arc::ptr_eq(l,&origin.legend))
            && origin.uri==uri && origin.epoch==doc.change_epoch()
            && self.docs.get(uri).is_some_and(|d|d.version==origin.version && d.share_epoch==origin.epoch
                && d.approval==origin.approval && d.language==origin.language && d.matches_document(doc))
    }
    pub fn semantic_job_current(&self,job:&semantic::DecodeJob,uri:&str,doc:&Document)->bool{
        self.semantic_origin_current(&job.origin,uri,doc)
    }
    pub fn semantic_tokens_current(&self,batch:&semantic::Batch,uri:&str,doc:&Document)->bool{
        self.semantic_origin_current(&batch.origin,uri,doc)
    }
    /// Revoke the local receipt first even if the cancellation cannot enter
    /// the bounded outbox. Any late response is discarded. The app must
    /// separately clear its visible semantic spans on edit/revoke.
    pub fn cancel_semantic_tokens(&mut self)->Result<bool>{
        let had=self.semantic.latest.take().is_some();
        self.semantic.response=None;
        if let Some((origin,_))=self.semantic.pending.take(){
            self.notify("$/cancelRequest",Some(json!({"id":origin.id})))?;
        }
        Ok(had)
    }
    fn invalidate_semantic_uri(&mut self,uri:&str){
        if self.semantic.latest.as_ref().is_some_and(|o|o.uri==uri){
            let _=self.cancel_semantic_tokens();
        }
    }

    pub fn document_version(&self,uri:&str)->Option<i32>{self.docs.get(uri).map(|d|d.version)}
    pub fn diagnostic_generation(&self,uri:&str)->Option<u64>{self.diagnostics.generation(uri)}
    pub fn diagnostics(&self,uri:&str)->Option<&[Diagnostic]>{self.diagnostics.diagnostics(uri)}
    pub fn apply_diagnostics(&mut self,update:PublishDiagnostics,doc:&Document)->Result<PublishOutcome>{
        if self.docs.get(&update.uri).is_some_and(|d|!d.matches_document(doc)){
            return Ok(PublishOutcome::IgnoredStaleOrFuture);
        }
        let info=self.docs.get_mut(&update.uri);
        let outcome=self.diagnostics.publish(update,doc)?;
        if outcome==PublishOutcome::Applied{
            if let Some(info)=info{info.diagnostic_epoch=Some(doc.change_epoch());}
        }
        Ok(outcome)
    }
    /// Only known read/query operations; workspace/executeCommand, applyEdit,
    /// extension commands and arbitrary protocol requests are not exposed.
    pub fn request(&mut self,kind:QueryKind,uri:&str,position:Position,doc:&Document)->Result<i32>{
        if kind==QueryKind::Rename{return Err(err("Use a current prepared symbol and an explicit new name."));}
        if kind==QueryKind::Format{return Err(err("Format Document requires explicit current editor options."));}
        self.query_request(kind,uri,position,doc,QueryOptions::Plain)
    }
    pub fn request_format(&mut self,uri:&str,position:Position,doc:&Document,options:crate::FormatOptions)->Result<i32>{
        if !options.valid(){return Err(err("Invalid editor formatting options."));}
        self.query_request(QueryKind::Format,uri,position,doc,QueryOptions::Format(options))
    }
    pub fn checked_format<'a>(&self,p:&'a crate::FormatPlan,doc:&Document,options:crate::FormatOptions)->Result<&'a crate::AtomicFormat>{
        if !self.reply_is_current(p.origin(),doc){return Err(err("Format preview does not match the shared revision."));}
        p.verified(&self.session_identity,doc.change_epoch(),options).ok_or_else(||err("Format preview no longer matches this session, buffer or formatting options."))
    }
    /// Return only editor-reviewed changes from a live diagnostic publication.
    pub fn quick_fix_current(&self,actions:&crate::FixActions,doc:&Document)->bool{
        let origin=actions.origin();
        self.reply_is_current(origin,doc)
            && self.docs.get(&origin.uri).is_some_and(|d|d.diagnostic_epoch==Some(doc.change_epoch()))
            && self.diagnostic_generation(&origin.uri).is_some_and(|g|actions.granted(&self.session_identity,doc.change_epoch(),g))
    }
    pub fn checked_quick_fix(&self,actions:&crate::FixActions,index:usize,doc:&Document)->Result<crate::AtomicFix>{
        if !self.quick_fix_current(actions,doc){return Err(err("Quick fix is no longer current for this diagnostic, session or buffer."));}
        actions.atomic_edit(index,doc).map_err(|e|err(e.to_string()))
    }
    fn rename_target_current(&self,t:&crate::RenameTarget,doc:&Document)->bool{
        self.state==SessionState::Ready&&self.docs.get(&t.uri).is_some_and(|d|d.version==t.version&&d.matches_document(doc))&&t.position.to_byte(doc).is_ok()
    }
    pub fn prepared_rename_current(&self,prepared:&crate::PreparedName,doc:&Document)->bool{
        prepared.leased_to(&self.session_identity,doc.change_epoch())&&self.rename_target_current(prepared.target(),doc)
    }
    /// Request a preview, not an edit. A pure parser result or another server's
    /// prepared name cannot authorize transmission or commit in this session.
    pub fn request_rename(&mut self,prepared:&crate::PreparedName,name:&str,doc:&Document)->Result<i32>{
        if !self.prepared_rename_current(prepared,doc)||!crate::valid_rename_name(name)||name==prepared.original(){
            return Err(err("Rename needs a current prepared symbol and a different valid new name."));
        }
        let t=prepared.target();
        self.query_request(QueryKind::Rename,&t.uri,t.position,doc,QueryOptions::Rename(Box::new((prepared.clone(),name.into()))))
    }
    /// Recheck the exact session, document revision/version, and intervening
    /// edit epoch at acceptance. Returns a validated delta; never writes.
    pub fn checked_rename<'a>(&self,edits:&'a crate::RenameEdits,doc:&Document)->Result<&'a crate::AtomicRename>{
        if !self.rename_target_current(edits.target(),doc){return Err(err("Rename no longer matches the current shared document."));}
        edits.verified(&self.session_identity,doc.change_epoch()).ok_or_else(||err("Stale or unapproved rename preview."))
    }
    /// Code-OSS's Go to References compaction is a second references request
    /// without declarations, never a file read. Refuse incomplete, duplicate,
    /// edited or foreign-session pairs; the UI still owns the selection intent.
    pub fn request_reference_uses(&mut self,origin:&ReplyOrigin,pair:&crate::DefinitionDisplay,doc:&Document)->Result<i32>{
        let [a,b]=pair.locations.as_slice()else{return Err(err("Need exactly two reference locations."));};
        if origin.kind!=QueryKind::References || pair.blocked_external!=0 || pair.invalid_count!=0 || pair.truncated || !a.is_original_pair_with(b)
            || self.definition_target(origin,a,doc)?==self.definition_target(origin,b,doc)?{
            return Err(err("Need two distinct current shared-document references."));
        }
        self.query_request(QueryKind::References,&origin.uri,origin.position,doc,QueryOptions::ReferenceUses)
    }
    fn query_request(&mut self,kind:QueryKind,uri:&str,position:Position,doc:&Document,options:QueryOptions)->Result<i32>{
        let include_declaration=!matches!(options,QueryOptions::ReferenceUses);
        let (rename,format)=match options{
            QueryOptions::Format(f)=>(None,Some(f)),QueryOptions::Rename(r)=>(Some(r),None),_=>(None,None),
        };
        let caps=self.ready()?;
        if !kind.supported(caps) {return Err(err("Server did not advertise that language feature."));}
        let info=self.docs.get(uri).ok_or_else(||err("Document is not open on this server."))?;
        if !info.matches_document(doc) {return Err(err("Synchronize the edited document before query."));}
        let version=info.version;
        if self.pending.len()>=MAX_PENDING {return Err(err("Too many pending language requests."));}
        let mut params=json!({"textDocument":{"uri":uri}});
        position.to_byte(doc)?; // Local view origin, even for a document-wide request.
        let mut generation=None;
        if let Some(opts)=format{
            params["options"]=json!({"tabSize":opts.tab_size,"insertSpaces":opts.insert_spaces});
        }else if kind==QueryKind::QuickFix{
            if self.docs.get(uri).is_none_or(|d|d.diagnostic_epoch!=Some(doc.change_epoch())){
                return Err(err("No current accepted diagnostic publication for this buffer."));
            }
            let ds=self.diagnostics(uri).unwrap_or_default().iter().filter(|d|d.range.start<=position&&position<=d.range.end).collect::<Vec<_>>();
            if ds.is_empty()||ds.len()>16{return Err(err("Quick Fix requires one to sixteen current diagnostics at the caret."));}
            generation=self.diagnostic_generation(uri);
            params["range"]=json!({"start":position,"end":position});
            params["context"]=json!({"diagnostics":ds,"only":["quickfix"],"triggerKind":1});
        }else if kind!=QueryKind::DocumentSymbol {
            params["position"]=serde_json::to_value(position).map_err(|e|err(e.to_string()))?;
        }
        if let Some((_,name))=rename.as_deref(){params["newName"]=json!(name);}
        if kind==QueryKind::SignatureHelp {params["context"]=json!({"triggerKind":1,"isRetrigger":false});}
        if kind==QueryKind::References {params["context"]=json!({"includeDeclaration":include_declaration});}
        let id=self.id()?;
        self.send(Message::Request{id:RequestId::Integer(id),method:kind.method().into(),params:Some(params)})?;
        self.pending.insert(id,Pending{initial_reference_query:kind==QueryKind::References&&include_declaration,format,generation,origin:ReplyOrigin{kind,uri:uri.into(),version,position},deadline:Instant::now()+self.timeouts.request,epoch:doc.change_epoch(),rename});
        Ok(id)
    }
    /// Check both the exact synchronized version and current caller buffer.
    /// UI must recheck when displaying/accepting a typed response; an edited
    /// but unsent document and a newly opened tab both invalidate old replies.
    pub fn reply_is_current(&self,origin:&ReplyOrigin,doc:&Document)->bool{
        self.state==SessionState::Ready && self.docs.get(&origin.uri)
            .is_some_and(|d|d.version==origin.version&&d.matches_document(doc))
            && origin.position.to_byte(doc).is_ok()
    }
    /// Prepare a safe same-document text replacement for an explicit user
    /// selection. Never writes the document; caller verifies current URI and
    /// cursor position and invokes its own normal undoable editing operation.
    pub fn completion_edit<'a>(&self,origin:&ReplyOrigin,edit:&'a CompletionEdit,doc:&Document)->Result<(std::ops::Range<usize>,&'a str)>{
        let range=edit.range();
        if origin.kind!=QueryKind::Completion||!edit.matches_origin(origin)||!self.reply_is_current(origin,doc)||range.start.line!=range.end.line
            ||!(range.start<=origin.position&&origin.position<=range.end){
            return Err(err("Completion is not valid for this current shared document/version."));
        }
        Ok((range.to_bytes(doc)?,edit.text()))
    }
    /// Prepare same-document navigation selection only. No target URI or path
    /// supplied by the server is opened; caller checks current tab URI.
    pub fn definition_target(&self,origin:&ReplyOrigin,location:&DefinitionLocation,doc:&Document)->Result<std::ops::Range<usize>>{
        if !matches!(origin.kind,QueryKind::Definition|QueryKind::References|QueryKind::Navigation(_))||!location.matches_origin(origin)||!self.reply_is_current(origin,doc)
            ||!location.current_receipt(&self.session_identity,doc.change_epoch())
            ||location.target().start>location.selection().start||location.selection().end>location.target().end{
            return Err(err("Definition is not valid for this current shared document/version."));
        }
        location.target().to_bytes(doc)?;
        Ok(location.selection().to_bytes(doc)?)
    }
    /// Read only bounded lines in the already shared, exact receiving document.
    /// No provider URI is resolved or used for disk access.
    pub fn definition_excerpt(&self,origin:&ReplyOrigin,location:&DefinitionLocation,doc:&Document)->Result<crate::PeekExcerpt>{
        let bytes=self.definition_target(origin,location,doc)?;
        crate::query::checked_excerpt(doc,bytes).ok_or_else(||err("Peek location can no longer be displayed."))
    }
    /// Resolve a display-only symbol against the original shared revision.
    /// No URI from a server response is used to open a file.
    pub fn symbol_target(&self,origin:&ReplyOrigin,symbol:&crate::DocumentSymbol,doc:&Document)->Result<std::ops::Range<usize>>{
        if origin.kind!=QueryKind::DocumentSymbol || !symbol.matches_origin(origin) || !self.reply_is_current(origin,doc) {
            return Err(err("Symbol does not belong to the current shared document/version."));
        }
        Ok(symbol.selection().to_bytes(doc)?)
    }
    pub fn cancel_request(&mut self,id:i32)->Result<bool>{
        if !self.pending.contains_key(&id){return Ok(false);}
        self.notify("$/cancelRequest",Some(json!({"id":id})))?;
        self.pending.remove(&id);
        Ok(true)
    }
    /// Initiate asynchronous shutdown. Poll until Closed or Failed. Drop is an
    /// emergency cancellation path; supervisor always reaps the direct child.
    pub fn shutdown(&mut self)->Result<()> {
        match self.state {
            SessionState::Ready=>{
                let id=self.id()?;
                self.send(Message::Request{id:RequestId::Integer(id),method:"shutdown".into(),params:None})?;
                self.shutdown_id=Some(id);self.state=SessionState::ShuttingDown;
                self.pending.clear();self.semantic=SemanticLane::default();self.control.deadline(Some(self.timeouts.shutdown));
            }
            SessionState::Initializing=>{
                self.state=SessionState::Exiting;self.control.abort.store(true,Ordering::Release);
            }
            _=>{}
        }
        Ok(())
    }
    fn clear(&mut self) {
        self.outgoing.take();
        self.pending.clear();
        self.semantic=SemanticLane::default();
        self.docs.clear();
        self.diagnostics=DiagnosticStore::new();
    }
    fn fail(&mut self,why:impl Into<String>)->SessionEvent{
        let why=why.into();
        self.control.fail(why.clone());
        self.state=SessionState::Failed;
        self.clear();
        SessionEvent::Failed(why)
    }
    /// Nonblocking receive. Caller should poll in the UI/background service
    /// loop. Initialization/shutdown deadline and child cleanup are supervised
    /// independently of polling. Requests also carry per-request deadlines.
    pub fn poll(&mut self)->Option<SessionEvent>{
        if matches!(self.state,SessionState::Closed|SessionState::Failed) {return None;}
        if self.state==SessionState::Ready {
            if self.semantic.pending.as_ref().is_some_and(|(_,deadline)|Instant::now()>=*deadline){
                let (origin,_)=self.semantic.pending.take().expect("timed semantic request");
                let _=self.notify("$/cancelRequest",Some(json!({"id":origin.id})));
                self.semantic.latest=None;
                self.semantic.response=Some(semantic::Response{id:origin.id,outcome:Err(semantic::Failure::TimedOut)});
            }
            let timed=self.pending.iter().find(|(_,p)|Instant::now()>=p.deadline).map(|(&id,_)|id);
            if let Some(id)=timed {
                let p=self.pending.remove(&id).expect("pending ID");
                let _=self.notify("$/cancelRequest",Some(json!({"id":id})));
                return Some(SessionEvent::RequestTimedOut{id,method:p.origin.kind});
            }
        }
        // Consume the bounded inbox before an exit observation so the final
        // shutdown response is not lost behind a concurrently detected EOF.
        match self.incoming.try_recv() {
            Ok(message)=>return self.handle(message),
            Err(TryRecvError::Empty|TryRecvError::Disconnected)=>{}
        }
        let terminal=lock(&self.control.terminal).take();
        if let Some(terminal)=terminal {
            return Some(match terminal {
                Ok(status) if self.state==SessionState::Exiting=>{
                    self.state=SessionState::Closed;self.clear();SessionEvent::Closed{success:status.success()}
                }
                Ok(status)=>self.fail(format!("Language server exited unexpectedly: {status}")),
                Err(e)=>self.fail(e),
            });
        }
        None
    }
    fn handle(&mut self,message:Message)->Option<SessionEvent>{
        match message {
            Message::Response{id:Some(RequestId::Integer(id)),outcome} if self.state==SessionState::Initializing&&id==INIT_ID=>{
                let caps=match outcome {Ok(v)=>{
                    match semantic::negotiated_legend(&v){
                        Ok(legend)=>self.semantic.legend=legend.map(Arc::new),
                        Err(error)=>self.semantic.capability_error=Some(error),
                    }
                    ServerCapabilities::parse(&v)
                },Err(e)=>Err(err(format!("Initialize rejected ({})",e.code)))};
                match caps {
                    Ok(caps)=>{
                        if let Err(e)=self.notify("initialized",Some(json!({}))) {return Some(self.fail(e.to_string()));}
                        self.caps=Some(caps);self.state=SessionState::Ready;self.control.deadline(None);Some(SessionEvent::Ready(caps))
                    }
                    Err(e)=>Some(self.fail(e.to_string())),
                }
            }
            Message::Response{id:Some(RequestId::Integer(id)),outcome} if self.state==SessionState::ShuttingDown&&self.shutdown_id==Some(id)=>{
                if outcome.is_err(){return Some(self.fail("Language server refused shutdown."));}
                if let Err(e)=self.notify("exit",None){return Some(self.fail(e.to_string()));}
                self.state=SessionState::Exiting;self.control.deadline(Some(self.timeouts.shutdown));
                None
            }
            Message::Response{id:Some(RequestId::Integer(id)),outcome}
                if self.semantic.pending.as_ref().is_some_and(|(r,_)|r.id==id)=>{
                let (origin,_)=self.semantic.pending.take().expect("matching semantic request");
                if !self.docs.get(&origin.uri).is_some_and(|d|d.version==origin.version
                    && d.share_epoch==origin.epoch && d.approval==origin.approval){
                    self.semantic.latest=None;return None;
                }
                let outcome=match outcome{
                    Ok(result)=>Ok(semantic::DecodeJob{origin,result}),
                    Err(error)=>{self.semantic.latest=None;Err(semantic::Failure::Server(error.code))}
                };
                self.semantic.response=Some(semantic::Response{id,outcome});
                None
            }
            Message::Response{id:Some(RequestId::Integer(id)),outcome}=>{
                let Some(p)=self.pending.remove(&id) else {return Some(SessionEvent::DiscardedResponse{id});};
                let Some(info)=self.docs.get(&p.origin.uri).filter(|d|d.version==p.origin.version) else {return Some(SessionEvent::DiscardedResponse{id});};
                let outcome=match outcome {
                    Ok(value)=>{
                        let snapshot=Document::from(info.snapshot.as_str());
                        super::query::parse_result(value,&p.origin,&snapshot).and_then(|mut reply|{
                            match &mut reply{
                                QueryReply::Definition(list)|QueryReply::References(list) if !list.locations.is_empty()=>{
                                    let complete_pair=p.initial_reference_query && list.locations.len()==2 && list.invalid_count==0 && list.blocked_external==0 && !list.truncated
                                        && list.locations[0].selection()!=list.locations[1].selection();
                                    let receipt=crate::query::LocationReceipt::new(&self.session_identity,p.epoch,complete_pair);
                                    for location in &mut list.locations{location.bind(&receipt);}
                                }
                                QueryReply::Format(Some(plan))=>{
                                    let options=p.format.ok_or(QueryFailure::InvalidPayload("formatting result has no requested options"))?;
                                    plan.bind(&self.session_identity,p.epoch,options);
                                }
                                QueryReply::QuickFix(xs)=>{
                                    let generation=p.generation.filter(|g|Some(*g)==self.diagnostic_generation(&p.origin.uri))
                                        .ok_or(QueryFailure::InvalidPayload("diagnostic publication changed before quick fix arrived"))?;
                                    xs.bind(&self.session_identity,p.epoch,generation);
                                }
                                QueryReply::PreparedRename(Some(prepared))=>prepared.bind(&self.session_identity,p.epoch),
                                QueryReply::Rename(Some(edits))=>{
                                    let Some((prepared,name))=p.rename.as_deref()else{return Err(QueryFailure::InvalidPayload("rename lacks its explicit prepared request"));};
                                    edits.bind(&self.session_identity,p.epoch,prepared,name,&snapshot)?;
                                }
                                _=>{}
                            }
                            Ok(reply)
                        })
                    },
                    Err(error)=>Err(QueryFailure::from(error)),
                };
                Some(SessionEvent::Response{id,method:p.origin.kind,origin:p.origin,outcome})
            }
            Message::Request{id,method,..}=>{
                // No inbound method executes commands, applies edits or
                // installs/configures anything. Return a standard RPC error.
                let rejected=Message::Response{id:Some(id),outcome:Err(RpcError{code:-32601,message:"Server request unsupported by Fe Code".into(),data:None})};
                if let Err(e)=self.send(rejected){return Some(self.fail(e.to_string()));}
                Some(SessionEvent::ServerRequestDenied{method})
            }
            Message::Notification{method,params:Some(params)} if method=="textDocument/publishDiagnostics"&&self.state==SessionState::Ready=>{
                let update:PublishDiagnostics=match serde_json::from_value(params) {Ok(u)=>u,Err(_)=>return Some(self.fail("Invalid publishDiagnostics payload."))};
                let outcome=match (self.document_version(&update.uri),update.version) {
                    (None,_)=>Some(PublishOutcome::IgnoredClosed),
                    (_,None)=>Some(PublishOutcome::IgnoredUnversioned),
                    (Some(a),Some(b)) if a!=b=>Some(PublishOutcome::IgnoredStaleOrFuture),
                    _=>None,
                };
                if let Some(outcome)=outcome {Some(SessionEvent::IgnoredDiagnostics(outcome))}
                else {Some(SessionEvent::Diagnostics(update))}
            }
            _=>None,
        }
    }
}
impl Drop for LocalSession {
    fn drop(&mut self){
        self.outgoing.take();
        if !matches!(self.state,SessionState::Closed|SessionState::Failed) {
            self.control.abort.store(true,Ordering::Release);
        }
    }
}

#[cfg(test)]
mod incremental_tests {
    use super::*;

    #[test]
    fn range_and_replacement_exclude_unchanged_text() {
        let previous = "unchanged\r\n😀 item\r\nunchanged\n";
        let change = incremental_change(previous, "unchanged\r\n😀 value\r\nunchanged\n").unwrap();
        assert_eq!(change, json!({
            "range":{"start":{"line":1,"character":3},"end":{"line":1,"character":7}},
            "text":"value"
        }));
    }

    #[test]
    fn server_can_replay_edits_at_unicode_and_line_ending_boundaries() {
        let cases = [
            ("", "🦀"), ("🦀", ""), ("😀a", "😁a"), ("e\u{301}", "e\u{308}"),
            ("\r\n", "\r"), ("\r\n", "\n"), ("\r", "\r\n"), ("\n", "\r\n"),
            ("a\r\nb", "a\rX\nb"), ("\r\n\r\n", "\rX\n"),
            ("a\nb\nc", "A\nb\nC"), ("aaaa", "aa"), ("aa", "aaaa"),
        ];
        for (previous, current) in cases {
            let change = incremental_change(previous, current).unwrap();
            let range: crate::Range = serde_json::from_value(change["range"].clone()).unwrap();
            let mut server = Document::from(previous);
            let offsets = range.to_bytes(&server).unwrap();
            server.replace_bytes(offsets, change["text"].as_str().unwrap()).unwrap();
            assert_eq!(server.to_string(), current, "{previous:?} -> {current:?}");
        }
    }
}

#[cfg(test)]
mod signature_capabilities {
    use super::*;
    #[test]
    fn quick_fix_requires_provider_and_honors_declared_kind_families(){
        for (wire,expected) in [
            (Value::Null,false),(json!(false),false),(json!(true),true),(json!({}),true),
            (json!({"codeActionKinds":[]}),false),(json!({"codeActionKinds":["refactor"]}),false),
            (json!({"codeActionKinds":"quickfix"}),false),(json!({"codeActionKinds":["quickfix.test"]}),true),
        ]{
            let caps=ServerCapabilities::parse(&json!({"capabilities":{"codeActionProvider":wire}})).unwrap();
            assert_eq!(QueryKind::QuickFix.supported(caps),expected);
        }
    }
    #[test]
    fn rename_requires_an_explicit_prepare_provider_option() {
        for (wire,expected) in [
            (Value::Null,false),(json!(true),false),(json!({}),false),
            (json!({"prepareProvider":"true"}),false),(json!({"prepareProvider":false}),false),
            (json!({"prepareProvider":true}),true),
        ] {
            let caps=ServerCapabilities::parse(&json!({"capabilities":{"renameProvider":wire}})).unwrap();
            assert_eq!(QueryKind::PrepareRename.supported(caps),expected);
            assert_eq!(QueryKind::Rename.supported(caps),expected);
        }
    }
    #[test]
    fn parameter_hints_require_the_registered_lsp_option_object() {
        for (caps,expected) in [
            (json!({}),false), (json!({"signatureHelpProvider":true}),false),
            (json!({"signatureHelpProvider":false}),false), (json!({"signatureHelpProvider":[]}),false),
            (json!({"signatureHelpProvider":{"triggerCharacters":["("]}}),true),
        ]{
            let actual=ServerCapabilities::parse(&json!({"capabilities":caps})).unwrap();
            assert_eq!(QueryKind::SignatureHelp.supported(actual),expected);
        }
    }
}
