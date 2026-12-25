//! One explicitly reviewed saved source and bounded read-only DAP inspection.
//! Source grants are UI-local capabilities for the exact working copy, not
//! authority to open adapter-provided paths or launch/control a debug target.
use super::native::unsafe_display_char;
use crate::model::Tab;
use eframe::egui;
use fe_buffer::Snapshot;
use fe_dap::{
    Action, Breakpoint, Event, Execution, FrameHandle, LocalDebugSession, Origin, Phase, Scope,
    SessionId, SourceBreakpoint, SourceGrant, StackFrame, State, Thread, ThreadHandle,
    TargetStatus, Update, Variable, VariableHandle, MAX_BREAKPOINTS, MAX_ROWS,
};
use fe_workspace::Workspace;
use std::{
    path::{Component, PathBuf},
    sync::{mpsc::{self, Receiver, TryRecvError}, Arc},
    thread,
};

#[derive(Clone)]
struct Source {
    workspace: Arc<Workspace>,
    path: PathBuf,
    relative: PathBuf,
    tab: u64,
    instance: u64,
    epoch: u64,
    identity: (u64, u64),
    saved: Arc<Snapshot>,
    lines: usize,
}
impl Source {
    fn capture(tab: &Tab, root: &Arc<Workspace>) -> Option<Self> {
        let path = tab.path.as_ref()?;
        let relative = path.strip_prefix(root.root()).ok()?;
        let doc = &tab.model.doc;
        let identity = tab.file_identity?;
        let saved = tab.saved.as_ref()?;
        if doc.is_dirty() || tab.disk_state.is_some()
            || !path.is_absolute()
            || !path.to_str().is_some_and(|p| p.len() <= 4096 && !p.chars().any(unsafe_display_char))
            || relative.as_os_str().is_empty()
            || !relative.components().all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }
        Some(Self {
            workspace: root.clone(), path: path.clone(), relative: relative.into(),
            tab: tab.id, instance: doc.instance_id(), epoch: doc.change_epoch(),
            identity, saved: saved.clone(), lines: doc.line_count(),
        })
    }
    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.workspace, &other.workspace)
            && self.path == other.path && self.tab == other.tab && self.instance == other.instance
            && self.epoch == other.epoch && self.identity == other.identity
            && Arc::ptr_eq(&self.saved, &other.saved)
    }
    fn verify_saved(&self) -> Result<(), String> {
        // The held descriptor can still read its old file after the selected
        // workspace pathname is replaced. The adapter receives an absolute
        // pathname, so revalidate that physical root before disclosure.
        super::launch_catalog::verify_root(&self.workspace)?;
        let root = self.workspace.root_identity().map_err(|e| e.to_string())?;
        let stamp = self.workspace.file_stamp(&self.relative).map_err(|e| e.to_string())?;
        if root.0 != self.identity.0 || stamp.file_identity() != self.identity {
            return Err("Selected source identity changed; reopen and review its current revision.".into());
        }
        let opened = self.workspace.read_document_matching(&self.relative, &stamp)
            .map_err(|e| e.to_string())?;
        super::launch_catalog::verify_root(&self.workspace)?;
        if opened.stamp != stamp || self.workspace.root_identity().ok() != Some(root)
            || self.workspace.file_stamp(&self.relative).ok() != Some(stamp)
            || !self.saved.matches(&opened.text)
        {
            return Err("Selected source bytes changed on disk; review a current saved copy.".into());
        }
        Ok(())
    }
}
fn parse_lines(text: &str, line_count: usize) -> Result<Vec<SourceBreakpoint>, &'static str> {
    if text.trim().is_empty() { return Ok(Vec::new()); }
    if text.len() > 4096 { return Err("Breakpoint line list exceeds its bounded input."); }
    let mut out = Vec::new();
    for token in text.split(',') {
        if out.len() == MAX_BREAKPOINTS { return Err("Too many breakpoints."); }
        let token = token.trim();
        if token.is_empty() || !token.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Enter comma-separated positive line numbers.");
        }
        let line = token.parse::<u32>().map_err(|_| "Invalid breakpoint line.")?;
        if line == 0 || line > 10_000_000 || line as usize > line_count {
            return Err("A breakpoint line is outside the selected saved document.");
        }
        out.push(SourceBreakpoint { line, column: None });
    }
    out.sort_unstable_by_key(|b| b.line);
    out.dedup_by_key(|b| b.line);
    Ok(out)
}

#[derive(Clone)]
struct Review {
    source: Source,
    breakpoints: Vec<SourceBreakpoint>,
    session: SessionId,
}
struct Verification {
    review: Review,
    result: Receiver<Result<(), String>>,
}
#[derive(Clone)]
struct Grant {
    source: Source,
    session: SessionId,
    revision: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    Threads,
    Stack(ThreadHandle),
    Scopes(FrameHandle),
    Variables(VariableHandle),
}
impl Request {
    fn command(self) -> &'static str {
        match self {
            Self::Threads => "threads",
            Self::Stack(_) => "stackTrace",
            Self::Scopes(_) => "scopes",
            Self::Variables(_) => "variables",
        }
    }
}
#[derive(Default)]
struct Inspection {
    origin: Option<Origin>,
    pending: Option<Request>,
    threads: Vec<Thread>,
    selected_thread: Option<ThreadHandle>,
    stack: Vec<StackFrame>,
    scopes: Vec<Scope>,
    variables: Vec<Variable>,
}
impl Inspection {
    fn reset(&mut self) { *self = Self::default(); }
    fn invalidate_if_stale(&mut self, session: &LocalDebugSession) {
        let snapshot = session.snapshot();
        let state_ok = snapshot.state == State::Stopped
            || (snapshot.state == State::Running && snapshot.target == TargetStatus::Active);
        if self.origin.is_some_and(|origin| !session.origin_is_current(origin)) || !state_ok {
            self.reset();
        }
    }
}

#[derive(Default)]
pub(super) struct SourcePanel {
    current: Option<Source>,
    lines_input: String,
    draft_lines: Arc<[u32]>,
    review: Option<Review>,
    verifying: Option<Verification>,
    discard_verification: bool,
    grant: Option<Grant>,
    revision: u64,
    clear_pending: bool,
    clear_inflight: bool,
    awaiting_grant: Option<(Grant, Vec<SourceBreakpoint>)>,
    awaiting_breakpoints: bool,
    breakpoint_rows: Vec<Breakpoint>,
    breakpoint_origin: Option<Origin>,
    inspection: Inspection,
    status: String,
    dialog_open: bool,
    execution_pending: bool,
}
impl SourcePanel {
    pub(super) fn sync(&mut self, current: Option<&Tab>, root: Option<&Arc<Workspace>>) {
        let next = current.zip(root).and_then(|(tab, ws)| Source::capture(tab, ws));
        let unchanged = match (&self.current, &next) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same(b),
            _ => false,
        };
        if unchanged { return; }
        self.invalidate();
        self.current = next;
        self.lines_input.clear();
        self.draft_lines=Arc::default();
    }

    /// Editor F9/glyph margin changes only this exact saved source's local
    /// draft. No adapter action, path disclosure or execution originates here.
    pub(super) fn toggle_draft_line(&mut self,line:usize)->Result<bool,String>{
        if self.busy(){return Err("Wait for the current source breakpoint operation.".into());}
        let Some(current)=&self.current else{return Err("Select an unchanged saved source in the approved folder.".into());};
        if line==0||line>current.lines||line>10_000_000{return Err("Breakpoint line is outside the saved source.".into());}
        let line=line as u32;
        let mut next:Vec<u32>=parse_lines(&self.lines_input,current.lines).map_err(str::to_owned)?.into_iter().map(|bp|bp.line).collect();
        let added=match next.binary_search(&line){
            Ok(index)=>{next.remove(index);false}
            Err(index)=>{
                if next.len()>=MAX_BREAKPOINTS{return Err("Too many local breakpoints.".into());}
                next.insert(index,line);true
            }
        };
        self.lines_input=next.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
        self.draft_lines=next.into();
        self.review=None;
        self.status="Local breakpoint draft updated. Review and apply the exact source to share it.".into();
        Ok(added)
    }
    /// Paint only the exact active document/source generation. No reads,
    /// allocations, adapter responses or remote paths are used for rendering.
    #[cfg(test)]
    pub(super) fn draft_for(&self,copy:u64,instance:u64,epoch:u64)->&[u32]{
        if self.current.as_ref().is_some_and(|source|source.tab==copy&&source.instance==instance&&source.epoch==epoch){&self.draft_lines}else{&[]}
    }
    pub(super) fn gutter_source(&self)->Option<crate::breakpoint_gutter::Source>{
        let source=self.current.as_ref()?;
        Some(crate::breakpoint_gutter::Source{copy:source.tab,instance:source.instance,epoch:source.epoch,line_count:source.lines,lines:self.draft_lines.clone(),enabled:!self.busy()})
    }
    fn invalidate(&mut self) {
        self.review = None;
        self.discard_verification |= self.verifying.is_some();
        if self.grant.take().is_some() || self.awaiting_grant.take().is_some()
            || self.awaiting_breakpoints
        {
            // Cancel locally immediately; no further commands can use old rows.
            // ClearSource does not send path data or remove remote breakpoints.
            self.clear_pending = true;
        }
        self.awaiting_grant = None;
        self.awaiting_breakpoints = false;
        self.breakpoint_rows.clear();
        self.breakpoint_origin = None;
        self.inspection.reset();
        self.execution_pending = false;
        self.status.clear();
    }

    pub(super) fn reset_session(&mut self) {
        self.invalidate();
        self.clear_pending = false;
        self.clear_inflight = false;
    }
    pub(super) fn configuration_ready(&self) -> bool { !self.busy() && self.review.is_none() }
    fn can_inspect(&self, session: &LocalDebugSession) -> bool {
        self.grant.is_some() || session.snapshot().target == TargetStatus::Active
    }
    fn eligible(&self, session: &LocalDebugSession) -> bool {
        let state = session.snapshot();
        state.phase == Phase::Active && matches!(state.state, State::Configuring | State::Running | State::Stopped)
            && !self.clear_pending && !self.clear_inflight
    }
    pub(super) fn has_work(&self) -> bool { self.verifying.is_some() || self.clear_pending || self.clear_inflight }
    fn busy(&self) -> bool {
        self.verifying.is_some() || self.awaiting_grant.is_some() || self.awaiting_breakpoints
            || self.clear_pending || self.clear_inflight
    }
    fn review(&mut self, session: &LocalDebugSession) {
        if self.busy() || !self.eligible(session) { return; }
        let Some(source) = &self.current else { return };
        match parse_lines(&self.lines_input, source.lines) {
            Ok(breakpoints) => {
                self.draft_lines=breakpoints.iter().map(|bp|bp.line).collect::<Vec<_>>().into();
                self.review = Some(Review { source: source.clone(), breakpoints, session: session.id() });
                self.status.clear();
            }
            Err(e) => { self.review = None; self.status = e.into(); }
        }
    }
    fn confirm(&mut self, session: &LocalDebugSession) {
        if self.busy() || !self.eligible(session) { return; }
        let Some(review) = self.review.take() else { return };
        if review.session != session.id() || !self.current.as_ref().is_some_and(|s| s.same(&review.source)) { return; }
        let checked = review.source.clone();
        let (tx, result) = mpsc::sync_channel(1);
        match thread::Builder::new().name("fe-dap-source-verify".into()).spawn(move || {
            let _ = tx.send(checked.verify_saved());
        }) {
            Ok(_) => {
                self.verifying = Some(Verification { review, result });
                self.discard_verification = false;
                self.status = "Checking reviewed source against its saved bytes…".into();
            }
            Err(e) => self.status = format!("Source verification could not start: {e}"),
        }
    }
    fn install(&mut self, review: Review, session: &LocalDebugSession) {
        if !self.eligible(session) || review.session != session.id()
            || !self.current.as_ref().is_some_and(|s| s.same(&review.source)) {
            return;
        }
        let Some(revision) = self.revision.checked_add(1) else {
            self.status = "Source revision limit reached.".into();
            return;
        };
        self.revision = revision;
        let source = match SourceGrant::confirm(session.id(), &review.source.path, revision, true) {
            Ok(source) => source,
            Err(e) => { self.status = e.to_string(); return; }
        };
        let grant = Grant { source: review.source, session: session.id(), revision };
        self.inspection.reset();
        self.breakpoint_rows.clear();
        self.breakpoint_origin = None;
        match session.submit(Action::SetSource(source)) {
            Ok(()) => {
                self.grant = None;
                self.awaiting_grant = Some((grant, review.breakpoints));
                self.status = "Installing local source grant…".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    pub(super) fn tick(&mut self, session: Option<&LocalDebugSession>) -> bool {
        let mut changed = false;
        if let Some(verification) = &self.verifying {
            let result = match verification.result.try_recv() {
                Ok(r) => Some(r),
                Err(TryRecvError::Disconnected) => Some(Err("Source verification stopped.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                let verification = self.verifying.take().unwrap();
                changed = true;
                if !std::mem::take(&mut self.discard_verification) {
                    match (result, session) {
                        (Ok(()), Some(s)) => self.install(verification.review, s),
                        (Err(e), _) => self.status = super::native::message_literal(&e),
                        _ => {}
                    }
                }
            }
        }
        if let Some(s) = session {
            if self.clear_pending && !self.clear_inflight {
                match s.submit(Action::ClearSource) {
                    Ok(()) => { self.clear_inflight = true; changed = true; }
                    Err(fe_dap::TransportError::Backpressure) => {}
                    Err(_) => { self.clear_pending = false; }
                }
            }
            self.inspection.invalidate_if_stale(s);
            if self.breakpoint_origin.is_some_and(|origin| !s.origin_is_current(origin)) {
                self.breakpoint_origin = None;
                for breakpoint in &mut self.breakpoint_rows { breakpoint.location = None; }
            }
        }
        changed
    }
    fn send_breakpoints(&mut self, session: &LocalDebugSession) {
        let Some((grant, breakpoints)) = self.awaiting_grant.take() else { return };
        if !self.eligible(session) || grant.session != session.id()
            || !self.current.as_ref().is_some_and(|s| s.same(&grant.source)) {
            self.clear_pending = true;
            return;
        }
        let request = Action::SetBreakpoints { path: grant.source.path.clone(), revision: grant.revision, breakpoints };
        match session.submit(request) {
            Ok(()) => {
                self.grant = Some(grant);
                self.awaiting_breakpoints = true;
                self.status = "Sending approved path and breakpoint line list…".into();
            }
            Err(e) => {
                self.clear_pending = true;
                self.status = e.to_string();
            }
        }
    }
    pub(super) fn event(&mut self, session: &LocalDebugSession, event: &Event) {
        match event {
            Event::ActionAccepted { command: "setSource", .. } => self.send_breakpoints(session),
            Event::ActionAccepted { command: "clearSource", .. } => {
                self.clear_inflight = false;
                self.clear_pending = false;
            }
            Event::ActionRejected { command: "clearSource", .. } => {
                // A rejected local grant revocation cannot be treated as permission to continue.
                self.clear_inflight = false;
                self.clear_pending = false;
                session.abort();
                self.status = "Unable to revoke source; closing adapter transport.".into();
            }
            Event::ActionRejected { command: "setSource", reason } => {
                self.awaiting_grant = None;
                self.clear_pending = true;
                self.status = super::native::message_literal(reason);
            }
            Event::ActionRejected { command: "setBreakpoints", reason }
            | Event::Update(Update::RequestFailed { command: "setBreakpoints", message: reason }) => {
                self.awaiting_breakpoints = false;
                self.status = super::native::message_literal(reason);
            }
            Event::Update(Update::TimedOut { command: "setBreakpoints" }) => {
                self.awaiting_breakpoints = false;
                self.status = "Breakpoint request timed out; remote list is unconfirmed.".into();
            }
            Event::Update(Update::Breakpoints { origin, path, revision, rows }) => {
                if self.grant.as_ref().is_some_and(|g| g.session == session.id() && g.source.path == *path && g.revision == *revision) {
                    self.awaiting_breakpoints = false;
                    self.breakpoint_rows = rows.clone();
                    if session.origin_is_current(*origin) {
                        self.breakpoint_origin = Some(*origin);
                    } else {
                        self.breakpoint_origin = None;
                        for breakpoint in &mut self.breakpoint_rows { breakpoint.location = None; }
                    }
                    self.status = "Adapter returned breakpoint verification.".into();
                }
            }
            Event::Update(Update::Threads { origin, rows }) if self.accept_inspection(session, *origin, Request::Threads) => {
                self.inspection.threads = rows.clone();
            }
            Event::Update(Update::Stack { origin, thread, rows, .. }) if self.accept_inspection(session, *origin, Request::Stack(*thread)) => {
                self.inspection.stack = rows.clone();
            }
            Event::Update(Update::Scopes { origin, frame, rows }) if self.accept_inspection(session, *origin, Request::Scopes(*frame)) => {
                self.inspection.scopes = rows.clone();
            }
            Event::Update(Update::Variables { origin, reference, rows, .. }) if self.accept_inspection(session, *origin, Request::Variables(*reference)) => {
                self.inspection.variables = rows.clone();
            }
            Event::ActionRejected { command, reason }
            | Event::Update(Update::RequestFailed { command, message: reason })
                if self.inspection.pending.is_some_and(|r| r.command() == *command) =>
            {
                self.inspection.pending = None;
                self.status = super::native::message_literal(reason);
            }
            Event::Update(Update::TimedOut { command })
                if self.inspection.pending.is_some_and(|r| r.command() == *command) =>
            {
                self.inspection.pending = None;
                self.status = format!("{command} timed out.");
            }
            Event::Update(Update::Continued { .. } | Update::Stopped(_) | Update::PauseAccepted) => {
                self.execution_pending = false;
                self.inspection.invalidate_if_stale(session);
            }
            Event::Update(Update::InspectionInvalidated) => self.inspection.invalidate_if_stale(session),
            Event::ActionRejected { command, reason }
            | Event::Update(Update::RequestFailed { command, message: reason })
                if matches!(*command,"pause"|"continue"|"next"|"stepIn"|"stepOut") => {
                self.execution_pending=false;
                self.status=super::native::message_literal(reason);
            }
            _ => {}
        }
    }
    fn accept_inspection(&mut self, session: &LocalDebugSession, origin: Origin, expected: Request) -> bool {
        if self.inspection.pending == Some(expected) && self.inspection.origin == Some(origin)
            && self.can_inspect(session) && session.origin_is_current(origin)
        {
            self.inspection.pending = None;
            true
        } else {
            false
        }
    }
    fn inspect(&mut self, session: &LocalDebugSession, request: Request) {
        let snapshot = session.snapshot();
        if !self.eligible(session) || self.busy() || !self.can_inspect(session)
            || self.execution_pending || self.inspection.pending.is_some()
            || !(snapshot.state == State::Stopped || (snapshot.state == State::Running
                && snapshot.target == TargetStatus::Active && request == Request::Threads))
        { return; }
        let available = match request {
            Request::Threads => true,
            Request::Stack(handle) => self.inspection.threads.iter().any(|t| t.handle == handle && t.stopped)
                && session.origin_is_current(handle.origin()),
            Request::Scopes(handle) => self.inspection.stack.iter().any(|f| f.handle == handle)
                && session.origin_is_current(handle.origin()),
            Request::Variables(handle) => session.origin_is_current(handle.origin()) &&
                (self.inspection.scopes.iter().any(|s| s.variables == Some(handle) && !s.expensive)
                    || self.inspection.variables.iter().any(|v| v.children == Some(handle) && !v.lazy_unavailable)),
        };
        if !available { return; }
        let action = match request {
            Request::Threads => {
                self.inspection.reset();
                Action::Threads
            }
            Request::Stack(thread) => {
                self.inspection.selected_thread=Some(thread);
                self.inspection.stack.clear();
                self.inspection.scopes.clear();
                self.inspection.variables.clear();
                Action::Stack { thread, start: 0, levels: 32 }
            }
            Request::Scopes(frame) => {
                self.inspection.scopes.clear();
                self.inspection.variables.clear();
                Action::Scopes(frame)
            }
            Request::Variables(reference) => {
                // The selected child remains available as a scoped handle on
                // the worker; display a bounded replacement page, not a tree.
                self.inspection.variables.clear();
                Action::Variables { reference, filter: None, start: 0, count: 64 }
            }
        };
        self.inspection.origin = Some(snapshot.origin);
        match session.submit(action) {
            Ok(()) => self.inspection.pending = Some(request),
            Err(e) => self.status = e.to_string(),
        }
    }

    /// Current selected thread, exact target/session and stop epoch required.
    /// No command originates from stale rows or an unreviewed adapter stop.
    pub(super) fn control_enabled(&self, session: &LocalDebugSession) -> (bool,bool) {
        let snapshot=session.snapshot();
        let Some(handle)=self.inspection.selected_thread else { return (false,false) };
        let Some(thread)=self.inspection.threads.iter().find(|t|t.handle==handle) else { return (false,false) };
        let safe=self.eligible(session) && !self.busy() && !self.execution_pending
            && self.inspection.pending.is_none() && snapshot.target==TargetStatus::Active
            && session.origin_is_current(handle.origin());
        (safe && snapshot.state==State::Stopped && thread.stopped,
         safe && snapshot.state==State::Running && !thread.stopped)
    }
    pub(super) fn control(&mut self,session:&LocalDebugSession,operation:Option<Execution>) {
        let (resume,pause)=self.control_enabled(session);
        let Some(thread)=self.inspection.selected_thread else { return };
        let action=match operation {
            Some(action) if resume=>Action::Resume { thread,action,single_thread:false,explicitly_requested:true },
            None if pause=>Action::Pause {thread,explicitly_requested:true},
            _=>return,
        };
        match session.submit(action) {
            Ok(())=>{ self.execution_pending=true; self.status="Explicit target control requested.".into(); }
            Err(e)=>self.status=e.to_string(),
        }
    }
    pub(super) fn execution_toolbar(&mut self,ui:&mut egui::Ui,session:&LocalDebugSession) {
        self.inspection.invalidate_if_stale(session);
        let (resume,pause)=self.control_enabled(session);
        ui.horizontal(|ui| {
            for (icon,tip,operation) in [
                ("debug-continue","Continue selected stopped thread",Some(Execution::Continue)),
                ("debug-pause","Pause selected running thread",None),
                ("debug-step-over","Step Over",Some(Execution::Next)),
                ("debug-step-into","Step Into",Some(Execution::StepIn)),
                ("debug-step-out","Step Out",Some(Execution::StepOut)),
            ] {
                let enabled=if operation.is_some(){resume}else{pause};
                if super::ui::icon_action(ui,icon,tip,enabled) { self.control(session,operation); }
            }
            if !resume && !pause { ui.weak("Select a current target thread"); }
        });
    }
    pub(super) fn show_sections(&mut self, ui: &mut egui::Ui, session: Option<&LocalDebugSession>) {
        use super::ui::{row, section};
        if let Some(s) = session { self.inspection.invalidate_if_stale(s); }
        let inspect_enabled = session.is_some_and(|s| {
            let snapshot=s.snapshot();
            (snapshot.state==State::Stopped || (snapshot.state==State::Running && snapshot.target==TargetStatus::Active))
            && self.eligible(s) && self.can_inspect(s) && !self.busy()
            && !self.execution_pending && self.inspection.pending.is_none()
        });
        let mut action = None;
        section(ui, "VARIABLES");
        if self.inspection.scopes.is_empty() && self.inspection.variables.is_empty() {
            row(ui, None, "No variables", false, false);
        }
        for scope in &self.inspection.scopes {
            if let Some(handle) = scope.variables {
                if row(ui, Some("chevron-right"), &scope.name, false, inspect_enabled && !scope.expensive).clicked() {
                    action = Some(Request::Variables(handle));
                }
            } else { row(ui, None, &scope.name, false, false); }
        }
        for variable in self.inspection.variables.iter().take(MAX_ROWS) {
            let label = format!("{}: {}", variable.name, variable.value);
            let expand = variable.children.filter(|_| !variable.lazy_unavailable);
            if row(ui, Some(if expand.is_some() { "chevron-right" } else {"symbol-variable"}), &label, false, inspect_enabled && expand.is_some()).on_hover_text(&label).clicked() {
                if let Some(handle) = expand { action = Some(Request::Variables(handle)); }
            }
        }
        section(ui, "WATCH");
        row(ui, None, "Expression evaluation unavailable", false, false);
        section(ui, "CALL STACK");
        if inspect_enabled && row(ui, Some("refresh"), "Inspect reported threads", false, true).clicked() {
            action = Some(Request::Threads);
        } else if self.inspection.threads.is_empty() {
            row(ui, None, "Not paused / no inspected threads", false, false);
        }
        for thread in &self.inspection.threads {
            let label = format!("{}: {}", thread.handle.id(), thread.name);
            if row(ui, Some("chevron-right"), &label, self.inspection.selected_thread==Some(thread.handle), inspect_enabled).on_hover_text(&label).clicked() {
                self.inspection.selected_thread=Some(thread.handle);
                if thread.stopped { action=Some(Request::Stack(thread.handle)); }
            }
        }
        for frame in &self.inspection.stack {
            let label = if let Some(location) = &frame.location { format!("{} · line {}", frame.name, location.line) }
                else { frame.name.clone() };
            if row(ui, Some("symbol-function"), &label, false, inspect_enabled).on_hover_text(&label).clicked() {
                action = Some(Request::Scopes(frame.handle));
            }
        }
        section(ui, "BREAKPOINTS");
        let enabled = self.current.is_some() && session.is_some_and(|s| self.eligible(s)) && !self.busy();
        if row(ui, Some("add"), "Set source breakpoints…", false, enabled).clicked() {
            self.dialog_open = true;
        }
        let differs=self.draft_lines.len()!=self.breakpoint_rows.len()||self.draft_lines.iter().zip(&self.breakpoint_rows).any(|(line,bp)|*line!=bp.requested.line);
        if differs {
            row(ui,None,if self.draft_lines.is_empty(){"Local draft empty · review to clear"}else{"Local draft · review to apply"},false,false);
            for line in self.draft_lines.iter() {
                let label=format!("Line {line} (local)");
                row(ui,Some("circle-outline"),&label,false,false).on_hover_text("Local only; not sent to the adapter.");
            }
        }
        if self.breakpoint_rows.is_empty() && self.draft_lines.is_empty() { row(ui, None, "No breakpoint list", false, false); }
        for bp in &self.breakpoint_rows {
            let label = format!("Line {}{}", bp.requested.line, if bp.verified { "" } else { " (unverified)" });
            let response = row(ui, Some(if bp.verified { "circle-filled" } else { "circle-outline" }), &label, false, false);
            if let Some(message) = &bp.message { response.on_hover_text(message); }
        }
        if self.grant.is_some() && row(ui, Some("close"), "Revoke local source", false, true).clicked() {
            self.invalidate();
        }
        if !self.status.is_empty() { ui.weak(&self.status); }
        if let Some(session) = session {
            if let Some(request) = action { self.inspect(session, request); }
        }
    }

    pub(super) fn show_dialog(&mut self, ctx: &egui::Context, session: Option<&LocalDebugSession>) {
        if !self.dialog_open { return; }
        let Some(session) = session else { self.dialog_open = false; self.review = None; return };
        let mut open = true;
        egui::Window::new("Review Source Breakpoints").open(&mut open)
            .collapsible(false).resizable(false).default_width(420.)
            .show(ctx, |ui| self.show_review(ui, session));
        if !open {
            self.dialog_open = false;
            self.review = None;
            self.discard_verification |= self.verifying.is_some();
        }
    }
    fn show_review(&mut self, ui: &mut egui::Ui, session: &LocalDebugSession) {
        ui.label("Select exact saved source and breakpoint lines.");
        if let Some(current) = &self.current {
            ui.monospace(current.path.to_string_lossy());
            ui.weak(format!("{} lines · saved working copy", current.lines));
        } else {
            ui.label("Select an unchanged saved file in the approved single folder.");
        }
        let enabled = self.current.is_some() && self.eligible(session) && !self.busy();
        let old = self.lines_input.clone();
        ui.add_enabled(enabled, egui::TextEdit::singleline(&mut self.lines_input)
            .hint_text("2, 5, 8 (empty clears list)").desired_width(f32::INFINITY).char_limit(4096));
        if self.lines_input != old {
            self.review=None;
            self.draft_lines=self.current.as_ref().and_then(|source|parse_lines(&self.lines_input,source.lines).ok()).map(|lines|lines.into_iter().map(|bp|bp.line).collect::<Vec<_>>().into()).unwrap_or_default();
        }
        if super::ui::primary(ui, "Review path and breakpoint lines", enabled) { self.review(session); }
        if let Some(review) = &self.review {
            ui.separator();
            ui.label("Approve disclosure of this exact source path and line list?");
            ui.monospace(review.source.path.to_string_lossy());
            ui.monospace(format!("{:?}", review.breakpoints.iter().map(|b| b.line).collect::<Vec<_>>()));
            ui.weak("The protocol does not send file contents, but a native adapter has normal OS access. An empty list removes this source’s breakpoints.");
            if super::ui::primary(ui, "Share path and apply breakpoints", enabled) {
                self.confirm(session);
                self.dialog_open = false;
            }
        }
        ui.weak("Revocation or editor changes clear local results, not already installed adapter breakpoints. Apply an empty list while the source is selected to clear the adapter's list.");
        if !self.status.is_empty() { ui.weak(&self.status); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn source_fixture() -> (tempfile::TempDir, Arc<Workspace>, Tab) {
        let dir = tempfile::tempdir().unwrap();
        let root = Arc::new(Workspace::open(dir.path()).unwrap());
        let path = root.root().join("source.rs");
        fs::write(&path, "fn main() {}\n// fixture\n").unwrap();
        let tab = Tab::open(1, path).unwrap();
        (dir, root, tab)
    }

    #[test]
    fn exact_source_approval_requires_clean_stamped_current_copy() {
        let (_dir, root, mut tab) = source_fixture();
        let source = Source::capture(&tab, &root).unwrap();
        assert!(source.verify_saved().is_ok());
        assert!(parse_lines("2, 1, 2", source.lines).is_ok_and(|lines| lines.len() == 2 && lines[0].line == 1));
        for input in ["0", "1,999", "1,,2", "1:2", "-1", "😀"] {
            assert!(parse_lines(input, source.lines).is_err());
        }
        assert!(parse_lines("", source.lines).unwrap().is_empty());
        tab.model.doc.replace_text("changed");
        assert!(Source::capture(&tab, &root).is_none());
        fs::write(&source.path, "replaced bytes").unwrap();
        assert!(source.verify_saved().is_err());
    }

    #[test]
    fn local_breakpoint_draft_is_exact_saved_generation_only_and_never_installs_grant() {
        let (_dir,root,mut tab)=source_fixture();let mut panel=SourcePanel::default();
        assert!(panel.toggle_draft_line(1).is_err());
        panel.sync(Some(&tab),Some(&root));
        assert_eq!(panel.toggle_draft_line(2),Ok(true));assert_eq!(panel.toggle_draft_line(1),Ok(true));
        let instance=tab.model.doc.instance_id();let epoch=tab.model.doc.change_epoch();
        assert_eq!(panel.draft_for(tab.id,instance,epoch),&[1,2]);
        assert_eq!(panel.lines_input,"1, 2");assert_eq!(panel.toggle_draft_line(2),Ok(false));
        assert_eq!(panel.draft_for(tab.id,instance,epoch),&[1]);
        assert!(panel.draft_for(tab.id+1,instance,epoch).is_empty());
        assert!(panel.draft_for(tab.id,instance,epoch+1).is_empty());
        assert!(panel.toggle_draft_line(999).is_err());
        assert!(panel.grant.is_none()&&panel.review.is_none()&&panel.awaiting_grant.is_none()&&panel.breakpoint_rows.is_empty());
        panel.reset_session();assert_eq!(panel.draft_for(tab.id,instance,epoch),&[1]);
        tab.model.doc.replace_text("dirty");panel.sync(Some(&tab),Some(&root));
        assert!(panel.draft_for(tab.id,instance,epoch).is_empty()&&panel.lines_input.is_empty());
        assert!(panel.toggle_draft_line(1).is_err());
    }
    #[test]
    fn buffer_or_root_replacement_invalidates_review_even_with_same_path_and_text() {
        let (_dir, root, tab) = source_fixture();
        let original = Source::capture(&tab, &root).unwrap();
        let replacement = Tab::open(tab.id, original.path.clone()).unwrap();
        assert!(!original.same(&Source::capture(&replacement, &root).unwrap()));
        let reopened_root = Arc::new(Workspace::open(root.root()).unwrap());
        assert!(!original.same(&Source::capture(&tab, &reopened_root).unwrap()));
        let mut panel = SourcePanel::default();
        panel.sync(Some(&tab), Some(&root));
        panel.lines_input = "2".into();
        panel.sync(Some(&replacement), Some(&root));
        assert!(panel.lines_input.is_empty());
        panel.sync(None, None);
        assert!(panel.current.is_none());
    }

    #[test]
    fn physical_workspace_replacement_refuses_saved_source_disclosure() {
        let parent=tempfile::tempdir().unwrap();let selected=parent.path().join("selected");
        fs::create_dir(&selected).unwrap();
        let root=Arc::new(Workspace::open(&selected).unwrap());
        let path=root.root().join("source.rs");
        fs::write(&path,"fn main() {}\n").unwrap();
        let tab=Tab::open(1,path.clone()).unwrap();
        let source=Source::capture(&tab,&root).unwrap();
        assert!(source.verify_saved().is_ok());
        let held_identity=root.root_identity().unwrap();
        fs::rename(&selected,parent.path().join("replaced")).unwrap();
        fs::create_dir(&selected).unwrap();fs::write(&path,"fn main() {}\n").unwrap();
        // Cached descriptor still belongs to the old approved file, but
        // sending the same absolute spelling would now refer to another root.
        assert_eq!(root.root_identity().unwrap(),held_identity);
        assert_eq!(root.read_text("source.rs").unwrap(),"fn main() {}\n");
        assert!(source.verify_saved().is_err());
    }
    #[cfg(feature = "debug-fixture")]
    #[test]
    fn reviewed_saved_source_breakpoints_and_bounded_paused_inspection_use_real_fixture() {
        use std::{env, path::Path, time::{Duration, Instant}};
        use fe_dap::{AdapterSelection, Timeouts};
        let (_dir, root, mut tab) = source_fixture();
        let bin = env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("fe-dap-fixture");
        let selection = AdapterSelection::inspect_selected(Path::new(&bin)).unwrap();
        let shown = selection.canonical_path().to_owned();
        let session = LocalDebugSession::start(selection.confirm(&shown, true).unwrap(), "inspection-only", true, Timeouts::default()).unwrap();
        let mut panel = SourcePanel::default();
        let wait = |panel: &mut SourcePanel, predicate: &dyn Fn(&SourcePanel) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(25);
            while !predicate(panel) {
                panel.tick(Some(&session));
                while let Some(event) = session.try_event() { panel.event(&session, &event); }
                assert!(Instant::now() < deadline, "source bridge timeout: {}, {:?}", panel.status, session.snapshot());
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut panel, &|_| session.snapshot().state == State::Configuring);
        panel.sync(Some(&tab), Some(&root));
        panel.lines_input = "2".into();
        panel.review(&session);
        assert!(panel.review.is_some());
        assert!(panel.grant.is_none() && panel.awaiting_grant.is_none());
        // No source disclosure before the separate exact approval.
        panel.confirm(&session);
        wait(&mut panel, &|p| p.breakpoint_rows.len() == 1 && session.snapshot().state == State::Stopped);
        assert!(panel.breakpoint_rows[0].verified);
        assert_eq!(panel.breakpoint_rows[0].requested.line, 2);
        panel.inspect(&session, Request::Threads);
        wait(&mut panel, &|p| !p.inspection.threads.is_empty());
        let thread = panel.inspection.threads[0].handle;
        panel.inspect(&session, Request::Stack(thread));
        wait(&mut panel, &|p| !p.inspection.stack.is_empty());
        let frame = panel.inspection.stack[0].handle;
        panel.inspect(&session, Request::Scopes(frame));
        wait(&mut panel, &|p| !p.inspection.scopes.is_empty());
        let reference = panel.inspection.scopes[0].variables.unwrap();
        panel.inspect(&session, Request::Variables(reference));
        wait(&mut panel, &|p| !p.inspection.variables.is_empty());
        assert_eq!(panel.inspection.variables[0].value, "42");
        tab.model.doc.replace_text("changed");
        panel.sync(Some(&tab), Some(&root));
        assert!(panel.grant.is_none() && panel.breakpoint_rows.is_empty() && panel.inspection.variables.is_empty());
        panel.inspect(&session, Request::Scopes(frame));
        assert!(panel.inspection.pending.is_none());
        wait(&mut panel, &|p| !p.clear_pending && !p.clear_inflight);
        assert!(!session.origin_is_current(frame.origin()));
        session.abort();
        wait(&mut panel, &|_| session.snapshot().phase.terminal());
        assert!(session.snapshot().reaped);
    }
}

#[cfg(all(test,feature="debug-fixture"))]
mod target_control_tests {
    use super::*;
    use fe_dap::{AdapterSelection,TargetSelection,Timeouts};
    use std::{env,fs,io::Read,os::unix::fs::PermissionsExt,time::{Duration,Instant}};
    #[test]
    fn reviewed_target_controls_require_current_explicit_thread_and_pause_epoch() {
        let temp=tempfile::tempdir().unwrap();
        let target=temp.path().join("header-only-target");
        let mut magic=[0;4];
        fs::File::open(env::current_exe().unwrap()).unwrap().read_exact(&mut magic).unwrap();
        fs::write(&target,magic).unwrap();
        fs::set_permissions(&target,fs::Permissions::from_mode(0o700)).unwrap();
        let fixture=env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("fe-dap-fixture");
        let selection=AdapterSelection::inspect_selected(&fixture).unwrap();
        let shown=selection.canonical_path().to_owned();
        let session=LocalDebugSession::start(selection.confirm(&shown,true).unwrap(),"launch-target",true,Timeouts::default()).unwrap();
        let mut panel=SourcePanel::default();
        let wait=|panel:&mut SourcePanel,condition:&dyn Fn(&SourcePanel)->bool| {
            let deadline=Instant::now()+Duration::from_secs(20);
            loop {
                panel.tick(Some(&session));
                while let Some(event)=session.try_event(){panel.event(&session,&event);}
                if condition(panel) { break; }
                assert!(Instant::now()<deadline,"control timeout: {} {:?}",panel.status,session.snapshot());
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut panel,&|_|session.snapshot().state==State::AwaitingInitialized);
        assert_eq!(panel.control_enabled(&session),(false,false));
        let reviewed=TargetSelection::inspect_selected(&target,temp.path(),vec![]).unwrap();
        let shown=reviewed.executable().to_owned();
        let cwd=reviewed.directory().to_owned();
        session.submit(Action::LaunchTarget(reviewed.confirm(session.id(),&shown,&cwd,&[],true).unwrap())).unwrap();
        wait(&mut panel,&|_|session.snapshot().configuration_ready);
        session.submit(Action::ConfigurationDone {explicitly_requested:true}).unwrap();
        wait(&mut panel,&|_|session.snapshot().target==TargetStatus::Active);
        // A launched target may inspect threads without providing a source
        // file path. Unknown stack paths remain unavailable.
        panel.inspect(&session,Request::Threads);
        wait(&mut panel,&|p|!p.inspection.threads.is_empty());
        assert_eq!(panel.control_enabled(&session),(false,false));
        let first=panel.inspection.threads[0].handle;
        panel.inspection.selected_thread=Some(first);
        assert_eq!(panel.control_enabled(&session),(true,false));
        panel.control(&session,Some(Execution::Next));
        wait(&mut panel,&|p|session.snapshot().state==State::Stopped && session.snapshot().origin!=first.origin() && !p.execution_pending);
        panel.inspection.invalidate_if_stale(&session);
        assert_eq!(panel.control_enabled(&session),(false,false));
        panel.inspect(&session,Request::Threads);
        wait(&mut panel,&|p|!p.inspection.threads.is_empty());
        panel.inspection.selected_thread=Some(panel.inspection.threads[0].handle);
        panel.control(&session,Some(Execution::Continue));
        wait(&mut panel,&|p|session.snapshot().state==State::Running && !p.execution_pending);
        panel.inspection.invalidate_if_stale(&session);
        panel.inspect(&session,Request::Threads);
        wait(&mut panel,&|p|!p.inspection.threads.is_empty());
        panel.inspection.selected_thread=Some(panel.inspection.threads[0].handle);
        assert_eq!(panel.control_enabled(&session),(false,true));
        panel.control(&session,None);
        wait(&mut panel,&|p|session.snapshot().state==State::Stopped && !p.execution_pending);
        session.abort();
        wait(&mut panel,&|_|session.snapshot().phase.terminal());
        assert!(session.snapshot().reaped);
    }
}
