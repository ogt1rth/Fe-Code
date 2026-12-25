use eframe::egui::{self, Color32};
use fe_dap::{
    Action, AdapterSelection, Capabilities, Event, LocalDebugSession, Phase, State,
    OutputChannel, OutputChunk, StatusSnapshot, Timeouts, Update,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread,
    time::Duration,
};

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const MAX_PATH_BYTES: usize = 4096;
const MAX_MESSAGE_BYTES: usize = 4096;
const MAX_CONSOLE_BYTES: usize = 128 * 1024;
const MAX_CONSOLE_CHUNKS: usize = 256;
/// Literal output retained independently from transient adapter status.
/// Eviction is oldest-first and explicitly visible to the user.
#[derive(Default)]
struct ConsoleHistory {
    rows: VecDeque<OutputChunk>,
    bytes: usize,
    dropped: usize,
}
impl ConsoleHistory {
    fn push(&mut self, row: OutputChunk) {
        let len = row.text.len();
        if len > MAX_CONSOLE_BYTES {
            self.dropped = self.dropped.saturating_add(1);
            return;
        }
        while self.rows.len() >= MAX_CONSOLE_CHUNKS || self.bytes.saturating_add(len) > MAX_CONSOLE_BYTES {
            let Some(old) = self.rows.pop_front() else { break };
            self.bytes = self.bytes.saturating_sub(old.text.len());
            self.dropped = self.dropped.saturating_add(1);
        }
        self.bytes += len;
        self.rows.push_back(row);
    }
    fn clear(&mut self) { *self = Self::default(); }
}


struct Reviewed {
    selection: AdapterSelection,
    adapter_id: String,
}
struct Startup {
    result: Receiver<Result<LocalDebugSession, String>>,
    cancelled: Arc<AtomicBool>,
}
#[derive(Default)]
pub struct DebugPanel {
    path_input: String,
    adapter_id: String,
    review: Option<Receiver<Result<Reviewed, String>>>,
    discard_review: bool,
    reviewed: Option<Reviewed>,
    startup: Option<Startup>,
    session: Option<LocalDebugSession>,
    adapter_description: Option<(PathBuf, String)>,
    capabilities: Option<Capabilities>,
    close_requested: bool,
    abort_requested: bool,
    last_exit: Option<StatusSnapshot>,
    console: ConsoleHistory,
    status: String,
    source: super::inspection::SourcePanel,
    config_open: bool,
    target: super::target::TargetPanel,
}
impl Drop for DebugPanel {
    fn drop(&mut self) {
        if let Some(start) = &self.startup {
            start.cancelled.store(true, Ordering::Release);
        }
        // LocalDebugSession::Drop aborts only its owned child. A late
        // startup result drops its session too if the receiver is gone.
    }
}

pub(super) fn unsafe_display_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}
fn review_path(path: &str, adapter_id: &str) -> Result<Reviewed, String> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES || path.chars().any(unsafe_display_char) {
        return Err("Enter a complete absolute local adapter path without control characters.".into());
    }
    if adapter_id.is_empty() || adapter_id.len() > 128
        || !adapter_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("Enter an adapter ID: 1–128 ASCII letters, numbers, dots, underscores or dashes.".into());
    }
    let selection = AdapterSelection::inspect_selected(&PathBuf::from(path))
        .map_err(|e| e.to_string())?;
    // The path shown for approval must be exact, not lossy or visually reordered.
    if !selection.canonical_path().to_str().is_some_and(|p| {
        p.len() <= MAX_PATH_BYTES && !p.chars().any(unsafe_display_char)
    }) {
        return Err("Canonical adapter path cannot be displayed unambiguously.".into());
    }
    Ok(Reviewed { selection, adapter_id: adapter_id.into() })
}
pub(super) fn message_literal(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(MAX_MESSAGE_BYTES));
    for c in input.chars() {
        if unsafe_display_char(c) {
            let escaped = c.escape_unicode();
            if out.len() + escaped.len() > MAX_MESSAGE_BYTES - 3 {
                out.push('…');
                break;
            }
            out.extend(escaped);
        } else {
            if out.len() + c.len_utf8() > MAX_MESSAGE_BYTES - 3 {
                out.push('…');
                break;
            }
            out.push(c);
        }
    }
    out
}
fn state_text(state: State) -> &'static str {
    match state {
        State::New => "Not initialized",
        State::Initializing => "Initializing adapter",
        State::AwaitingInitialized => "Initialize response received",
        State::Configuring => "Adapter initialized",
        // An unsolicited debug state does not prove we launched or control a target.
        State::Running | State::Resuming | State::Stopped => "Adapter reports execution state",
        State::Disconnecting => "Disconnecting",
        State::TargetExited => "Target exited; awaiting adapter close",
        State::Closed => "Closed",
        State::Failed => "Failed",
    }
}
fn can_disconnect(snapshot: &StatusSnapshot, capabilities: Option<Capabilities>) -> bool {
    snapshot.phase == Phase::Active
        && capabilities.is_some_and(|caps| caps.can_express_no_terminate)
        && matches!(snapshot.state, State::AwaitingInitialized | State::Configuring
            | State::Running | State::Stopped | State::Resuming)
}
impl DebugPanel {
    pub fn sync_source(&mut self, current: Option<&crate::model::Tab>, root: Option<&Arc<fe_workspace::Workspace>>) {
        self.source.sync(current, root);
        self.target.sync(root);
    }
    /// Local editor breakpoint intent: synchronize exact active saved source
    /// and toggle a bounded draft, without any DAP transmission.
    pub fn toggle_local_breakpoint(&mut self,current:Option<&crate::model::Tab>,root:Option<&Arc<fe_workspace::Workspace>>,line:usize)->Result<bool,String>{
        self.sync_source(current,root);self.source.toggle_draft_line(line)
    }
    #[cfg(test)]
    pub fn draft_breakpoint_lines(&self,copy:u64,instance:u64,epoch:u64)->&[u32]{self.source.draft_for(copy,instance,epoch)}
    pub(crate) fn gutter_source(&self)->Option<crate::breakpoint_gutter::Source>{self.source.gutter_source()}
    /// Menu launch is still the existing explicit adapter/target review.
    #[cfg(target_os="macos")]
    pub(crate) fn menu_start_available(&self)->bool{
        !self.abort_requested&&!self.close_requested&&self.startup.is_none()
            &&self.session.as_ref().is_none_or(|session|self.target.can_review(session))
    }
    #[cfg(target_os="macos")]
    pub(crate) fn menu_start_review(&mut self){
        if !self.menu_start_available(){return;}
        if self.session.is_some(){self.target.open_review();}else{self.config_open=true;}
    }
    #[cfg(target_os="macos")]
    pub(crate) fn menu_blocks_actions(&self)->bool {
        self.config_open || self.review.is_some() || self.reviewed.is_some() ||
            self.startup.is_some() || self.target.menu_blocks_actions() ||
            !self.source.configuration_ready() || self.close_requested || self.abort_requested
    }
    fn busy(&self) -> bool {
        self.review.is_some() || self.startup.is_some() || self.session.is_some()
    }
    fn begin_review(&mut self) {
        if self.busy() { return; }
        self.reviewed = None;
        self.source.reset_session();
        self.target.reset_session();
        self.last_exit = None;
        self.adapter_description = None;
        self.capabilities = None;
        let path = self.path_input.clone();
        let id = self.adapter_id.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        match thread::Builder::new()
            .name("fe-dap-review".into())
            .spawn(move || { let _ = tx.send(review_path(&path, &id)); })
        {
            Ok(_) => {
                self.review = Some(rx);
                self.discard_review = false;
                self.status = "Inspecting selected executable (not starting it)…".into();
            }
            Err(e) => self.status = format!("Could not start executable review: {e}"),
        }
    }
    fn cancel_review(&mut self) {
        self.reviewed = None;
        self.discard_review = self.review.is_some();
        self.status = "Review cancelled. No adapter started.".into();
    }
    fn start_reviewed(&mut self) {
        if self.busy() { return; }
        let Some(reviewed) = self.reviewed.take() else { return };
        let path = reviewed.selection.canonical_path().to_owned();
        let shown = path.clone();
        let id = reviewed.adapter_id;
        let selected_id = id.clone();
        let (tx, result) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancelled);
        match thread::Builder::new().name("fe-dap-start".into()).spawn(move || {
            let opened = (|| {
                let approved = reviewed.selection.confirm(&shown, true).map_err(|e| e.to_string())?;
                if flag.load(Ordering::Acquire) {
                    return Err("Adapter start cancelled.".into());
                }
                let session = LocalDebugSession::start(approved, &id, true, Timeouts::default())
                    .map_err(|e| e.to_string())?;
                if flag.load(Ordering::Acquire) { session.abort(); }
                Ok(session)
            })();
            // Dropping a successfully opened session on send failure aborts it.
            let _ = tx.send(opened);
        }) {
            Ok(_) => {
                self.startup = Some(Startup { result, cancelled });
                self.adapter_description = Some((path, selected_id));
                self.capabilities = None;
                self.last_exit = None;
                self.console.clear();
                self.close_requested = false;
                self.abort_requested = false;
                self.status = "Starting the reviewed adapter. No target requested.".into();
            }
            Err(e) => self.status = format!("Could not start adapter worker: {e}"),
        }
    }
    fn disconnect(&mut self) {
        let Some(session) = &self.session else { return };
        if self.close_requested || self.abort_requested || !can_disconnect(&session.snapshot(), self.capabilities) {
            return;
        }
        match session.submit(Action::Disconnect { explicitly_requested: true }) {
            Ok(()) => {
                self.close_requested = true;
                self.status = "Disconnect requested with terminateDebuggee: false.".into();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn abort(&mut self) {
        if let Some(start) = &self.startup {
            start.cancelled.store(true, Ordering::Release);
            self.abort_requested = true;
            self.status = "Cancelling adapter startup…".into();
        } else if let Some(session) = &self.session {
            session.abort();
            self.abort_requested = true;
            self.status = "Aborting local adapter process; awaiting cleanup…".into();
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        let mut changed = false;
        if let Some(review) = &self.review {
            let response = match review.try_recv() {
                Ok(x) => Some(x),
                Err(TryRecvError::Disconnected) => Some(Err("Adapter review stopped.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(response) = response {
                self.review = None;
                changed = true;
                if !std::mem::take(&mut self.discard_review) {
                    match response {
                        Ok(reviewed) => {
                            self.reviewed = Some(reviewed);
                            self.status = "Review the exact canonical path before explicitly starting.".into();
                        }
                        Err(e) => self.status = message_literal(&e),
                    }
                }
            }
        }
        if let Some(startup) = &self.startup {
            let response = match startup.result.try_recv() {
                Ok(x) => Some(x),
                Err(TryRecvError::Disconnected) => Some(Err("Adapter startup worker stopped.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(response) = response {
                let cancelled = startup.cancelled.load(Ordering::Acquire);
                self.startup = None;
                changed = true;
                match response {
                    Ok(session) => {
                        if cancelled {
                            session.abort();
                        } else {
                            self.status = "Waiting for DAP initialization…".into();
                        }
                        self.session = Some(session);
                    }
                    Err(e) => {
                        self.abort_requested = false;
                        self.adapter_description = None;
                        self.status = message_literal(&e);
                    }
                }
            }
        }
        changed |= self.target.poll(self.session.as_ref());
        changed |= self.source.tick(self.session.as_ref());
        if let Some(session) = &self.session {
            // Drain the entire fixed-size queue per tick, including while hidden.
            for _ in 0..fe_dap::UPDATE_QUEUE {
                let Some(event) = session.try_event() else { break };
                changed = true;
                self.source.event(session, &event);
                self.target.event(&event);
                match event {
                    Event::Update(Update::Initialized(caps)) => {
                        self.capabilities = Some(caps);
                        if !self.close_requested && !self.abort_requested {
                            self.status = "Initialize response received. No debug target requested.".into();
                        }
                    }
                    Event::Update(Update::ConfigurationReady) => {
                        if !self.close_requested && !self.abort_requested {
                            self.status = "Adapter is ready for configuration.".into();
                        }
                    }
                    Event::Update(Update::LaunchAccepted) => self.status = "Adapter acknowledged reviewed native launch.".into(),
                    Event::Update(Update::Configured) => self.status = "Adapter acknowledged target configuration.".into(),
                    Event::Update(Update::Output(row)) => self.console.push(row),
                    Event::Update(Update::TargetExited { code }) => {
                        self.status = format!("Adapter reports target exit code {code}; awaiting adapter close.");
                    }

                    Event::Update(Update::PauseAccepted) => self.status = "Adapter acknowledged pause request; awaiting stopped event.".into(),
                    Event::Update(Update::Stopped(stop)) => self.status = message_literal(&format!("Adapter reports stopped: {}",stop.reason)),
                    Event::Update(Update::Continued { .. }) => self.status = "Adapter reports continued.".into(),
                    Event::Update(Update::RefusedReverseRequest { .. }) => {
                        self.status = "Denied an adapter-initiated request; nothing was executed.".into();
                    }
                    Event::Update(Update::RequestFailed { command, message }) => {
                        self.status = message_literal(&format!("{command}: {message}"));
                    }
                    Event::Update(Update::TimedOut { command }) => {
                        self.status = format!("{command} timed out.");
                    }
                    Event::ActionRejected { command, reason } => {
                        if command == "disconnect" { self.close_requested = false; }
                        self.status = message_literal(&format!("{command} rejected: {reason}"));
                    }
                    Event::ActionAccepted { .. } | Event::Update(_) => {}
                }
            }
            let snapshot = session.snapshot();
            if snapshot.phase.terminal() {
                self.status = if let Some(error) = &snapshot.failure {
                    message_literal(error)
                } else {
                    match snapshot.phase {
                        Phase::Exited => "Adapter exited.".into(),
                        Phase::Aborted => "Local adapter aborted.".into(),
                        _ => "Adapter transport failed.".into(),
                    }
                };
                self.last_exit = Some(snapshot);
                self.source.reset_session();
                self.target.reset_session();
                self.session = None;
                self.close_requested = false;
                self.abort_requested = false;
                changed = true;
            }
        }
        if changed { ctx.request_repaint(); }
        if self.busy() || self.source.has_work() || self.target.has_work() { ctx.request_repaint_after(POLL_INTERVAL); }
    }
    /// VS Code Run and Debug activity view; the adapter confirmation is
    /// intentionally a distinct dialog, never a fake F5 target launch.
    pub fn show_sidebar(&mut self, ui: &mut egui::Ui) {
        let palette = crate::chrome::paint_palette(ui.ctx());
        ui.spacing_mut().item_spacing = egui::vec2(0., 0.);
        ui.horizontal(|ui| {
            super::ui::icon_action(ui, "play", "Review target in connected adapter view", false);
            let name = if self.session.is_some() { "Local adapter" } else { "No debug configuration" };
            let r = ui.label(egui::RichText::new(name).color(palette.sidebar_fg).size(12.));
            r.on_hover_text("Fe Code never automatically runs launch.json or starts a target.");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if super::ui::icon_action(ui, "gear", "Configure trusted adapter", true) { self.config_open = true; }
            });
        });
        if self.session.is_some() {
            ui.horizontal(|ui| {
                if super::ui::icon_action(ui, "debug-disconnect", "Disconnect without terminating a target", self.session.as_ref().is_some_and(|s| can_disconnect(&s.snapshot(), self.capabilities)) && !self.close_requested && !self.abort_requested) {
                    self.disconnect();
                }
                if super::ui::icon_action(ui, "debug-stop", "Abort the local adapter process", !self.abort_requested) { self.abort(); }
                ui.label(egui::RichText::new("Connected adapter").size(12.).color(palette.dim));
            });
        } else {
            egui::Frame::none().inner_margin(egui::Margin {left:12.,right:12.,top:12.,bottom:12.}).show(ui, |ui| {
                if super::ui::primary(ui, if self.startup.is_some() { "Connecting…" } else { "Connect to Debug Adapter…" }, self.startup.is_none()) { self.config_open = true; }
                ui.add_space(8.);
                ui.label(egui::RichText::new("Configure a trusted local adapter before reviewing a native launch target. Attach is unavailable.").size(12.).color(palette.dim));
            });
        }
        if let Some(session) = self.session.as_ref().filter(|_| !self.abort_requested && !self.close_requested) {
            self.target.show_status(ui, session, self.source.configuration_ready());
            self.source.execution_toolbar(ui,session);
        }
        self.source.show_sections(ui, self.session.as_ref().filter(|_| !self.abort_requested && !self.close_requested));
    }
    /// Called once after the workbench bodies, even if both views are visible.
    pub fn show_overlays(&mut self, ctx: &egui::Context) {
        self.show_configuration(ctx);
        let session=self.session.as_ref().filter(|_| !self.abort_requested && !self.close_requested);
        self.source.show_dialog(ctx, session);
        self.target.show_overlay(ctx,session,self.adapter_description.as_ref().map(|(_,id)|id.as_str()));
    }

    /// Debug Console is a dedicated, read-only status pane. No fake REPL,
    /// generic configuration form or target evaluation in the bottom panel.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        let palette = crate::chrome::paint_palette(ui.ctx());
        ui.spacing_mut().item_spacing.y = 0.;
        let height = (ui.available_height()-28.).max(20.);
        egui::ScrollArea::vertical().id_salt("fe-debug-console")
            .max_height(height).auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some((path, id)) = &self.adapter_description {
                    ui.label(egui::RichText::new(format!("{} · {}", id, path.display())).monospace().size(12.).color(palette.dim));
                }
                if let Some(s) = self.session.as_ref().map(LocalDebugSession::snapshot).as_ref().or(self.last_exit.as_ref()) {
                    ui.label(egui::RichText::new(format!("[DAP] {} · {:?}", state_text(s.state), s.phase)).monospace().size(13.).color(palette.editor_fg));
                    if let Some(code) = s.target_exit_code {
                        ui.label(egui::RichText::new(format!("[DAP] Target exit code {code} (adapter-reported)")).monospace().size(12.).color(palette.dim));
                    }
                    if s.phase.terminal() && s.reaped {
                        ui.label(egui::RichText::new("[DAP] Local adapter child reaped.").monospace().color(palette.dim));
                    }
                }
                if self.console.dropped > 0 {
                    ui.weak(format!("[DAP] {} earlier output chunks omitted (display limit).", self.console.dropped));
                }
                for row in &self.console.rows {
                    let channel = match row.channel {
                        OutputChannel::Console => "console",
                        OutputChannel::Stdout => "stdout",
                        OutputChannel::Stderr => "stderr",
                    };
                    let suffix = if row.truncated { " [truncated]" } else { "" };
                    // Render explicit literal labels, never markup, hyperlinks, terminal
                    // control sequences, source navigation or executable commands.
                    ui.label(egui::RichText::new(format!("[{channel}] {}{suffix}", row.text)).monospace().size(13.).color(palette.editor_fg));
                }
                if !self.status.is_empty() {
                    ui.label(egui::RichText::new(&self.status).monospace().size(13.).color(palette.editor_fg));
                } else if self.session.is_none() {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Connect a trusted adapter from Run and Debug.").size(13.).color(palette.dim));
                        if ui.link("Configure Adapter…").clicked() { self.config_open = true; }
                    });
                }
            });
        ui.separator();
        ui.add_enabled(false, egui::TextEdit::singleline(&mut String::new())
            .hint_text("Target evaluation is unavailable").frame(false).desired_width(f32::INFINITY));
    }
    fn show_configuration(&mut self, ctx: &egui::Context) {
        if !self.config_open { return; }
        let mut open = true;
        egui::Window::new("Connect to Debug Adapter")
            .collapsible(false).resizable(false).default_width(420.).open(&mut open)
            .show(ctx, |ui| self.show_content(ui));
        if !open {
            self.config_open = false;
            self.cancel_review();
        }
    }
    fn show_content(&mut self, ui: &mut egui::Ui) {
        ui.label("Local Debug Adapter · DAP connectivity pilot");
        ui.weak("This connects only to an explicitly trusted executable. Target launch and source paths require distinct later approvals. No attach, evaluation, or automatic launch.json execution.");
        let path_before = self.path_input.clone();
        let id_before = self.adapter_id.clone();
        let busy = self.busy();
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                ui.label("Adapter executable");
                ui.add(egui::TextEdit::singleline(&mut self.path_input)
                    .hint_text("/absolute/path/to/native/adapter")
                    .char_limit(MAX_PATH_BYTES));
            });
            ui.horizontal(|ui| {
                ui.label("Adapter ID");
                ui.add(egui::TextEdit::singleline(&mut self.adapter_id)
                    .hint_text("Protocol adapterID (e.g. lldb)")
                    .char_limit(128));
            });
        });
        if self.path_input != path_before || self.adapter_id != id_before {
            if self.reviewed.is_some() {
                self.cancel_review();
            } else {
                self.status.clear();
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(!busy && !self.path_input.is_empty() && !self.adapter_id.is_empty(),
                egui::Button::new("Review executable")).clicked() {
                self.begin_review();
            }
            if ui.add_enabled((self.review.is_some() && !self.discard_review) || self.reviewed.is_some(),
                egui::Button::new("Cancel review")).clicked() {
                self.cancel_review();
            }
        });
        if let Some(reviewed) = &self.reviewed {
            ui.separator();
            ui.label("Start exactly this reviewed native program?");
            ui.monospace(reviewed.selection.canonical_path().to_string_lossy());
            ui.monospace(format!("adapterID: {}", reviewed.adapter_id));
            ui.colored_label(Color32::from_rgb(225, 163, 75),
                "Runs with your OS account permissions, not in a sandbox. Header/metadata checks do not certify or constrain its behavior.");
            if super::ui::primary(ui, "Start trusted adapter", true) { self.start_reviewed(); self.config_open = false; }
        }
        if let Some((path, id)) = &self.adapter_description {
            ui.separator();
            ui.monospace(path.to_string_lossy());
            ui.monospace(format!("adapterID: {id}"));
        }
        let snapshot = self.session.as_ref().map(LocalDebugSession::snapshot);
        if let Some(s) = snapshot.as_ref().or(self.last_exit.as_ref()) {
            ui.label(format!("Transport: {:?} · {} · pending requests: {}", s.phase, state_text(s.state), s.pending));
            if s.phase.terminal() {
                ui.label(if s.reaped { "Owned adapter child reaped." }
                    else if s.started { "Adapter cleanup not confirmed." }
                    else { "No adapter child started." });
            }
        }
        if let Some(caps) = self.capabilities {
            ui.label("Advertised capabilities (not implemented target workflows):");
            ui.label(format!("Configuration done: {} · single-thread execution: {} · nonterminating disconnect: {}",
                yes_no(caps.configuration_done), yes_no(caps.single_thread_execution),
                yes_no(caps.can_express_no_terminate)));
        }
        ui.horizontal_wrapped(|ui| {
            let can_close = snapshot.as_ref().is_some_and(|s| can_disconnect(s, self.capabilities))
                && !self.close_requested && !self.abort_requested;
            if ui.add_enabled(can_close, egui::Button::new("Disconnect adapter"))
                .on_hover_text("Requests disconnect with terminateDebuggee: false. Does not request target termination.")
                .clicked() {
                self.disconnect();
            }
            let can_abort = (self.session.is_some() || self.startup.is_some()) && !self.abort_requested;
            if ui.add_enabled(can_abort, egui::Button::new("Abort local adapter"))
                .on_hover_text("Stops only the owned local adapter process. Independent descendants may continue.")
                .clicked() {
                self.abort();
            }
        });
        if !self.status.is_empty() { ui.label(&self.status); }
    }
}
fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{env, time::Instant};

    fn wait_for(panel: &mut DebugPanel, ctx: &egui::Context, condition: impl Fn(&DebugPanel) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            panel.poll(ctx);
            if condition(panel) { return; }
            assert!(Instant::now() < deadline, "debug panel timed out: {}", panel.status);
            thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn debug_review_and_inert_frames_never_start_adapter() {
        let ctx = egui::Context::default();
        crate::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let mut panel = DebugPanel::default();
        panel.path_input = env::current_exe().unwrap().to_str().unwrap().into();
        panel.adapter_id = "fixture".into();
        panel.start_reviewed(); // No review exists to confirm.
        assert!(!panel.busy());
        panel.begin_review();
        wait_for(&mut panel, &ctx, |p| p.review.is_none());
        assert!(panel.reviewed.is_some(), "{}", panel.status);
        for _ in 0..5 {
            let _ = ctx.run(egui::RawInput::default(), |c| {
                panel.poll(c);
                egui::SidePanel::left("debug-test-side").show(c, |ui| panel.show_sidebar(ui));
                egui::CentralPanel::default().show(c, |ui| panel.show(ui));
                panel.show_overlays(c);
            });
        }
        assert!(panel.reviewed.is_some());
        assert!(panel.startup.is_none() && panel.session.is_none());
        panel.cancel_review();
        panel.start_reviewed();
        assert!(panel.startup.is_none());
    }
    #[test]
    fn native_sidebar_and_console_keep_trust_form_out_of_workbench_chrome() {
        let ctx = egui::Context::default();
        crate::workbench_icons::install(&ctx, egui::FontDefinitions::default());
        let mut panel = DebugPanel::default();
        let output = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 600.))),
            ..Default::default()
        }, |c| {
            egui::SidePanel::left("run-debug-view").exact_width(240.).show(c, |ui| panel.show_sidebar(ui));
            egui::TopBottomPanel::bottom("debug-console-view").exact_height(160.).show(c, |ui| panel.show(ui));
            egui::CentralPanel::default().show(c, |_| {});
            panel.show_overlays(c);
        });
        let text: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(t) => Some(t.galley.text()),
            _ => None,
        }).collect();
        for heading in ["VARIABLES", "WATCH", "CALL STACK", "BREAKPOINTS"] {
            assert!(text.contains(&heading), "missing sidebar heading {heading}: {text:?}");
        }
        assert!(!text.contains(&"Adapter executable"));
        assert!(!panel.busy());
    }
    #[test]
    fn review_cancellation_cannot_race_into_an_approved_start() {
        let ctx = egui::Context::default();
        let mut panel = DebugPanel::default();
        panel.path_input = env::current_exe().unwrap().to_str().unwrap().into();
        panel.adapter_id = "fixture".into();
        panel.begin_review();
        panel.cancel_review();
        wait_for(&mut panel, &ctx, |p| p.review.is_none());
        assert!(panel.reviewed.is_none());
        panel.start_reviewed();
        assert!(panel.startup.is_none());
    }
    #[test]
    fn changed_binary_requires_fresh_review_before_start() {
        use std::os::unix::fs::PermissionsExt;
        let ctx = egui::Context::default();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("reviewed-test");
        // Copy a few recognizable executable header bytes from the current
        // test harness, sufficient for selection checks, never runnable.
        use std::io::Read;
        let mut header = [0; 32];
        std::fs::File::open(env::current_exe().unwrap()).unwrap().read_exact(&mut header).unwrap();
        std::fs::write(&path, header).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut panel = DebugPanel::default();
        panel.path_input = path.to_str().unwrap().into();
        panel.adapter_id = "fixture".into();
        panel.begin_review();
        wait_for(&mut panel, &ctx, |p| p.review.is_none());
        assert!(panel.reviewed.is_some(), "{}", panel.status);
        // Replace the selected file after the review without ever providing
        // a valid executable. The metadata check must reject before spawn.
        std::fs::write(&path, b"not an executable").unwrap();
        panel.start_reviewed();
        wait_for(&mut panel, &ctx, |p| p.startup.is_none());
        assert!(panel.session.is_none() && panel.reviewed.is_none());
        assert!(panel.status.contains("native adapter binary") || panel.status.contains("changed"), "{}", panel.status);
    }

    #[test]
    fn review_rejects_ambiguous_paths_and_protocol_ids() {
        for path in ["/tmp/\u{202e}exe", "relative-adapter", "", "/bin/bash"] {
            assert!(review_path(path, "fixture").is_err());
        }
        let exe = env::current_exe().unwrap();
        for id in ["", "two parts", "a/b", "x\ny", "é"] {
            assert!(review_path(exe.to_str().unwrap(), id).is_err());
        }
        let s = message_literal("adapter\u{202e}\x1b\n");
        assert_eq!(s, "adapter\\u{202e}\\u{1b}\\u{a}");
        assert!(message_literal(&"😀".repeat(3000)).len() <= MAX_MESSAGE_BYTES);
    }
    #[cfg(feature = "debug-fixture")]
    #[test]
    fn explicitly_reviewed_fixture_connection_disconnect_and_abort_reap() {
        // Only the project-built feature-gated synthetic DAP fixture. No
        // real adapter, target, shell, other user file or workspace config.
        let fixture = env::current_exe().unwrap().parent().unwrap().parent().unwrap()
            .join("fe-dap-fixture");
        assert!(fixture.is_file(), "Build the sibling fe-dap fixture with cargo build --locked --offline -p fe-dap --features fixture-adapter --bin fe-dap-fixture first.");
        let ctx = egui::Context::default();
        let mut panel = DebugPanel::default();
        panel.path_input = fixture.to_str().unwrap().into();
        for (id, graceful) in [("fixture", true), ("awaiting-target", false)] {
            panel.adapter_id = id.into();
            panel.begin_review();
            wait_for(&mut panel, &ctx, |p| p.review.is_none());
            assert!(panel.reviewed.is_some(), "{}", panel.status);
            panel.start_reviewed(); // Equivalent to the explicit Start button.
            panel.start_reviewed(); // Repeated action cannot start another child.
            wait_for(&mut panel, &ctx, |p| p.session.as_ref().is_some_and(|s| s.snapshot().started) && p.capabilities.is_some());
            let snapshot = panel.session.as_ref().unwrap().snapshot();
            assert!(matches!(snapshot.state, State::Configuring | State::AwaitingInitialized));
            // With configurationDone/launch/attach unavailable in the UI, fixture
            // never reaches an execution state or receives a workspace file.
            if graceful {
                panel.disconnect();
                assert!(panel.close_requested);
            } else {
                panel.abort();
                assert!(panel.abort_requested);
            }
            wait_for(&mut panel, &ctx, |p| p.session.is_none());
            let done = panel.last_exit.as_ref().unwrap();
            assert!(done.started && done.reaped, "{done:?}");
            assert_eq!(done.phase, if graceful { Phase::Exited } else { Phase::Aborted });
            if graceful { assert!(done.exit.unwrap().success); }
        }
        // Cancel while approval recheck/transport startup is pending. Either
        // no process starts, or the late handle is aborted and tracked to cleanup.
        panel.adapter_id = "stall-init".into();
        panel.begin_review();
        wait_for(&mut panel, &ctx, |p| p.review.is_none());
        panel.start_reviewed();
        panel.abort();
        wait_for(&mut panel, &ctx, |p| !p.busy());
        if let Some(done) = panel.last_exit.as_ref() {
            assert_eq!(done.phase, Phase::Aborted);
            assert!(!done.started || done.reaped, "{done:?}");
        } else {
            assert!(panel.status.contains("cancelled"), "{}", panel.status);
        }

        // Closing the entire workbench drops the panel. Its exact child must
        // still be reaped by the transport, without any UI polling.
        panel.adapter_id = "awaiting-target".into();
        panel.begin_review();
        wait_for(&mut panel, &ctx, |p| p.review.is_none());
        panel.start_reviewed();
        wait_for(&mut panel, &ctx, |p| p.session.as_ref().is_some_and(|s| s.snapshot().started));
        let observer = panel.session.as_ref().unwrap().observer();
        drop(panel);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let snapshot = observer.snapshot();
            if snapshot.phase.terminal() {
                assert_eq!(snapshot.phase, Phase::Aborted, "{snapshot:?}");
                assert!(snapshot.started && snapshot.reaped, "{snapshot:?}");
                break;
            }
            assert!(Instant::now() < deadline, "adapter cleanup timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod console_history_tests {
    use super::*;
    fn row(text: String) -> OutputChunk {
        OutputChunk { channel: OutputChannel::Stdout, text, truncated: false }
    }
    #[test]
    fn console_preserves_order_bounded_by_bytes_and_chunks() {
        let mut history = ConsoleHistory::default();
        for i in 0..300 { history.push(row(i.to_string())); }
        assert_eq!(history.rows.len(), MAX_CONSOLE_CHUNKS);
        assert_eq!(history.rows.front().unwrap().text, "44");
        assert_eq!(history.rows.back().unwrap().text, "299");
        assert_eq!(history.dropped, 44);
        for _ in 0..30 { history.push(row("x".repeat(8192))); }
        assert!(history.bytes <= MAX_CONSOLE_BYTES);
        assert_eq!(history.bytes, history.rows.iter().map(|r|r.text.len()).sum::<usize>());
        assert!(history.dropped > 44);
        history.clear();
        assert!(history.rows.is_empty());
        assert_eq!((history.bytes, history.dropped), (0, 0));
    }
}
