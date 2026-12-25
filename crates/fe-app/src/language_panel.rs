//! Explicit local language-server approval and document-sharing UI. No server
//! automatic startup, project config, implicit sync, or shell usage.
mod tools_editor;
mod hover_widget;
mod marker_widget;
mod rename_widget;
mod quick_fix_widget;
mod format_widget;
mod peek_widget;
mod signature_widget;
pub(crate) use signature_widget::install_parameter_fonts;
mod shortcuts;
mod suggest_keys;
mod suggest_widget;

use super::problems_panel::ProblemsPanel;
use eframe::egui;
use fe_buffer::Document;
use fe_lsp::{
    ApprovedServer, LocalSession, Position, QueryKind, QueryReply, ReplyOrigin, SessionEvent,
    SessionState,
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::Duration,
};

const MAX_SHARE_BYTES: usize = 512 * 1024;
struct SharedDoc {
    path: PathBuf,
    uri: String,
    approval: fe_lsp::SharedRevision,
    version: i32,
}
impl SharedDoc {
    fn matches(&self, current: Option<(&Path, &Document)>) -> bool {
        let Some((path, doc)) = current else {
            return false;
        };
        self.path == path && self.approval == fe_lsp::SharedRevision::of(doc)
    }
}

/// A user-clicked same-document proposal. The caller must validate it against
/// the currently active tab and caret, then use normal undoable editor APIs.
pub struct PanelAction {
    pub path: PathBuf,
    pub kind: PanelActionKind,
    instance: u64,
    epoch: u64,
    caret: usize,
}
pub enum PanelActionKind {
    Edit {
        range: std::ops::Range<usize>,
        text: String,
    },
    Navigate {
        range: std::ops::Range<usize>,
    },
    ReviewedEdit { range:std::ops::Range<usize>, text:String, caret_after:usize },
}
impl PanelAction {
    pub fn is_current(&self, path: &Path, doc: &Document, caret: usize) -> bool {
        if self.path != path
            || self.caret != caret
            || self.instance != doc.instance_id()
            || self.epoch != doc.change_epoch()
        {
            return false;
        }
        let range = match &self.kind {
            PanelActionKind::Edit { range, .. } | PanelActionKind::Navigate { range } | PanelActionKind::ReviewedEdit{range,..} => range,
        };
        range.start <= range.end
            && doc.byte_to_char(range.start).is_ok()
            && doc.byte_to_char(range.end).is_ok()
    }
}

fn query_origin_current(
    shared: Option<&SharedDoc>,
    server: &LocalSession,
    origin: &ReplyOrigin,
    current: Option<(&Path, &Document, usize)>,
) -> bool {
    let Some((path, doc, caret)) = current else {
        return false;
    };
    shared.is_some_and(|d| {
        d.uri == origin.uri && d.version == origin.version && d.matches(Some((path, doc)))
    }) && Position::from_byte(doc, caret).ok() == Some(origin.position)
        && server.reply_is_current(origin, doc)
}

#[derive(Default)]
pub struct LanguagePanel {
    tools:tools_editor::ToolsState,
    review: Option<Receiver<Result<ApprovedServer, String>>>,
    approved: Option<ApprovedServer>,
    launch: Option<Receiver<Result<LocalSession, String>>>,
    session: Option<LocalSession>,
    running_path: Option<PathBuf>,
    shared: Option<SharedDoc>,
    status: String,
    pending_query: Option<i32>,
    suggest_keys: suggest_keys::SuggestKeys,
    inline_suggest: bool,
    inline_hover: Option<hover_widget::Hover>,
    marker:Option<marker_widget::Marker>,
    rename:Option<rename_widget::Rename>,
    fix:Option<quick_fix_widget::Fix>,
    format:Option<format_widget::Format>,
    peek:Option<peek_widget::Peek>,
    signature: Option<signature_widget::Hints>,
    hover_theme: Option<hover_widget::Colors>,
    suggest_theme: Option<suggest_widget::Colors>,
    query_reply: Option<(ReplyOrigin, QueryReply)>,
    problems: ProblemsPanel,
}
impl LanguagePanel {
    /// Native menu dispatch must not bypass an explicit language-server
    /// executable approval or an editor-owned review/selection surface.
    /// A stable, already approved session or shared document alone is not
    /// a modal: normal editing and menu commands remain available.
    #[cfg(target_os = "macos")]
    pub(crate) fn menu_blocks_actions(&self) -> bool {
        self.review.is_some()
            || self.approved.is_some()
            || self.launch.is_some()
            || self.session.as_ref().is_some_and(|s| {
                matches!(s.state(), SessionState::Initializing | SessionState::ShuttingDown | SessionState::Exiting)
            })
            || self.pending_query.is_some()
            || self.rename.is_some()
            || self.fix.is_some()
            || self.format.is_some()
            || self.peek.is_some()
            || self.inline_suggest
    }
    /// Hover/completion belongs to the requesting view, even if another
    /// pane happens to show the same copy at the same caret. Do not close
    /// the explicitly shared document or drop its published diagnostics.
    pub fn cancel_view_query(&mut self) {
        self.peek=None;
        self.format=None;
        self.fix=None;
        self.rename=None;
        self.signature=None;
        self.inline_hover=None;
        self.inline_suggest=false;
        self.suggest_keys.forget();
        self.pending_query = None;
        self.query_reply = None;
    }

    fn review_path(&mut self,path:PathBuf) {
        self.approved = None;
        let (tx, rx) = mpsc::channel();
        match thread::Builder::new()
            .name("fe-lsp-review".into())
            .spawn(move || {
                let result = ApprovedServer::from_user_selection(path).map_err(|e| e.to_string());
                let _ = tx.send(result);
            }) {
            Ok(_) => {
                self.review = Some(rx);
                self.status = "Checking selected executable…".into();
            }
            Err(e) => self.status = format!("Cannot start executable review: {e}"),
        }
    }
    fn launch_reviewed(&mut self) {
        let Some(approved) = self.approved.take() else {
            return;
        };
        let path = approved.executable().to_owned();
        let (tx, rx) = mpsc::channel();
        match thread::Builder::new()
            .name("fe-lsp-launch".into())
            .spawn(move || {
                let result = LocalSession::start(approved).map_err(|e| e.to_string());
                // If the panel cancelled/dropped this receiver, a successful
                // LocalSession is also dropped and its supervisor cleans up.
                let _ = tx.send(result);
            }) {
            Ok(_) => {
                self.launch = Some(rx);
                self.running_path = Some(path);
                self.status = "Starting explicitly approved server…".into();
            }
            Err(e) => self.status = format!("Cannot start language server: {e}"),
        }
    }
    fn share(&mut self, path: &Path, doc: &Document, detected: Option<&str>) {
        if self.shared.is_some() {
            return;
        }
        if doc.len_bytes() > MAX_SHARE_BYTES {
            self.status = "This file exceeds the 512 KiB language sync limit.".into();
            return;
        }
        let Some(uri) = file_uri(path) else {
            self.status = "Only absolute local file paths are supported for sharing.".into();
            return;
        };
        let Some(server) = self.session.as_mut() else {
            return;
        };
        let language = detected
            .filter(|s| !s.is_empty() && *s != "plaintext")
            .unwrap_or_else(|| language_id(path));
        match server.did_open(uri.clone(), language, doc) {
            Ok(version) => {
                self.problems.track_shared(path, &uri, version, doc);
                self.shared = Some(SharedDoc {
                    path: path.into(),
                    uri,
                    approval: fe_lsp::SharedRevision::of(doc),
                    version,
                });
                self.status = format!("Shared selected document at version {version}.");
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn send_revision(&mut self, path: &Path, doc: &Document) {
        let Some(shared) = self.shared.as_mut() else {
            return;
        };
        if shared.path != path {
            return;
        }
        if doc.len_bytes() > MAX_SHARE_BYTES {
            self.status = "This file exceeds the 512 KiB language sync limit.".into();
            return;
        }
        let Some(server) = self.session.as_mut() else {
            return;
        };
        match server.did_change(&shared.uri, doc) {
            Ok(version) => {
                self.problems.track_shared(path, &shared.uri, version, doc);
                shared.approval = fe_lsp::SharedRevision::of(doc);
                self.pending_query = None;
                shared.version = version;
                self.query_reply = None;
                self.status = format!("Sent explicitly selected revision {version}.");
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn close_shared(&mut self) {
        self.peek=None;
        self.format=None;
        self.fix=None;
        self.rename=None;
        self.signature=None;
        self.inline_hover=None;
        self.inline_suggest=false;
        self.suggest_keys.forget();
        let Some(shared) = self.shared.as_ref() else {
            return;
        };
        if let Some(server) = self.session.as_mut() {
            match server.did_close(&shared.uri) {
                Ok(()) => {}
                Err(e) => {
                    self.status = e.to_string();
                    return;
                }
            }
        }
        self.shared = None;
        self.problems.close_shared();
        self.query_reply = None;
        self.pending_query = None;
        self.status="Document closed on the language session. Previously transmitted text cannot be recalled.".into();
    }
    fn stop(&mut self) {
        self.peek=None;
        self.format=None;
        self.fix=None;
        self.rename=None;
        self.signature=None;
        self.inline_hover=None;
        self.inline_suggest=false;
        self.suggest_keys.forget();
        self.review.take();
        self.approved.take();
        self.launch.take();
        self.shared = None;
        self.problems.clear_session();
        self.query_reply = None;
        self.pending_query = None;
        if let Some(server) = self.session.as_mut() {
            match server.shutdown() {
                Ok(()) => {
                    self.status = "Stopping language server…".into();
                    return;
                }
                Err(_) => {
                    self.status = "Cancelling language server (shutdown unavailable).".into();
                }
            }
        } else {
            self.status = "Language server stopped.".into();
        }
        self.running_path = None;
        self.session.take();
    }

    /// Always poll this from the app's update loop, including when the optional
    /// Language Services panel is hidden. No subprocess launch or filesystem
    /// lookup runs on the UI thread; pending receipts never block paint.
    pub fn poll(&mut self, ctx: &egui::Context, current: Option<(&Path, &Document, usize)>) {
        let current_doc = current.map(|(p, d, _)| (p, d));
        self.problems.invalidate_if_edited(current_doc);
        if let Some(rx) = self.review.as_ref() {
            match rx.try_recv() {
                Ok(Ok(approved)) => {
                    self.review = None;
                    self.approved = Some(approved);
                    self.status = "Review the canonical path and confirm launch.".into();
                }
                Ok(Err(e)) => {
                    self.review = None;
                    self.status = e;
                }
                Err(TryRecvError::Disconnected) => {
                    self.review = None;
                    self.status = "Executable review stopped.".into();
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = self.launch.as_ref() {
            match rx.try_recv() {
                Ok(Ok(server)) => {
                    self.launch = None;
                    self.session = Some(server);
                    self.status = "Waiting for language-server initialization…".into();
                }
                Ok(Err(e)) => {
                    self.launch = None;
                    self.running_path = None;
                    self.status = e;
                }
                Err(TryRecvError::Disconnected) => {
                    self.launch = None;
                    self.running_path = None;
                    self.status = "Language-server startup stopped.".into();
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(server) = self.session.as_mut() {
            let mut terminal = false;
            for _ in 0..8 {
                let Some(event) = server.poll() else { break };
                match event {
                    SessionEvent::Ready(caps) => {
                        self.status = if caps.open_close {
                            "Server initialized. No document shared yet.".into()
                        } else {
                            "Server initialized but does not advertise document-open support."
                                .into()
                        };
                    }
                    SessionEvent::Diagnostics(update) => {
                        if self
                            .shared
                            .as_ref()
                            .is_some_and(|d| d.uri == update.uri && d.matches(current_doc))
                        {
                            if let Some((path, doc)) = current_doc {
                                let uri = update.uri.clone();
                                let version = update.version;
                                match server.apply_diagnostics(update, doc) {
                                    Ok(fe_lsp::PublishOutcome::Applied) => {
                                        if let Some(rows) = server.diagnostics(&uri) {
                                            self.problems.accepted_diagnostics(
                                                path, &uri, version, rows, doc,
                                            );
                                        }
                                        self.status =
                                            "Diagnostics received for current shared revision."
                                                .into()
                                    }
                                    Ok(_) => {}
                                    Err(e) => self.status = format!("Diagnostics rejected: {e}"),
                                }
                            }
                        }
                    }
                    SessionEvent::Response {
                        id,
                        origin,
                        outcome,
                        ..
                    } => {
                        if self.pending_query == Some(id) {
                            self.pending_query = None;
                            if query_origin_current(self.shared.as_ref(), server, &origin, current)
                            {
                                match outcome {
                                    Ok(reply) => {
                                        self.query_reply = Some((origin, reply));
                                        self.status = "Current caret result received.".into();
                                    }
                                    Err(e) => {
                                        self.query_reply = None;
                                        self.status = e.to_string();
                                    }
                                }
                            } else {
                                self.query_reply = None;
                                self.status =
                                    "Ignored language result for a changed tab, text, or caret."
                                        .into();
                            }
                        }
                    }
                    SessionEvent::RequestTimedOut { id, .. }
                    | SessionEvent::DiscardedResponse { id } => {
                        if self.pending_query == Some(id) {
                            self.pending_query = None;
                            self.query_reply = None;
                            self.status =
                                "Language request expired or its shared revision changed.".into();
                        }
                    }
                    SessionEvent::IgnoredDiagnostics(_) => {}
                    SessionEvent::ServerRequestDenied { .. } => {
                        self.status =
                            "Blocked unsupported server-side request; no command or edit executed."
                                .into()
                    }
                    SessionEvent::Closed { success } => {
                        self.status = format!(
                            "Language server closed{}.",
                            if success { "" } else { " with nonzero exit" }
                        );
                        terminal = true;
                        break;
                    }
                    SessionEvent::Failed(why) => {
                        self.status = format!("Language server failed: {why}");
                        terminal = true;
                        break;
                    }
                }
            }
            if terminal {
                self.session = None;
                self.shared = None;
                self.problems.clear_session();
                self.running_path = None;
                self.query_reply = None;
                self.pending_query = None;
            }
        }
        if self.query_reply.as_ref().is_some_and(|(origin, _)| {
            !self.session.as_ref().is_some_and(|server| {
                query_origin_current(self.shared.as_ref(), server, origin, current)
            })
        }) {
            self.query_reply = None;
        }
        if self.review.is_some() || self.launch.is_some() || self.session.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    /// Called with the canonical root of the caller's selected workspace.
    /// Changing it clears all Problems without re-sharing any open file.
    pub fn set_workspace(&mut self, root: Option<&Path>) {
        self.problems.set_workspace(root);
    }
    pub fn problem_counts(&self) -> fe_problems::Counts {
        self.problems.counts()
    }
    /// Call on actual close of a matching shared editor (not mere tab switch).
    pub fn editor_closed(&mut self, path: &Path) {
        if self.shared.as_ref().is_some_and(|s| s.path == path) {
            self.close_shared();
            if self.shared.is_some() {
                self.stop();
            }
        }
    }
    /// Optional native Problems surface; no navigation to other files.
    pub fn problems_ui(
        &mut self,
        ui: &mut egui::Ui,
        current: Option<(&Path, &Document, usize)>,
    ) -> Option<PanelAction> {
        let range = self.problems.show(ui, current.map(|(p, d, _)| (p, d)))?;
        let (path, doc, caret) = current?;
        Some(PanelAction {
            path: path.to_owned(),
            kind: PanelActionKind::Navigate { range },
            instance: doc.instance_id(),
            epoch: doc.change_epoch(),
            caret,
        })
    }

    fn request_query(&mut self, kind: QueryKind, current: Option<(&Path, &Document, usize)>) -> Option<i32> {
        self.request_query_options(kind,current,None)
    }
    fn request_query_options(&mut self, kind:QueryKind, current:Option<(&Path,&Document,usize)>,format:Option<fe_lsp::FormatOptions>)->Option<i32>{
        if self.tools_open(){
            self.status="Return to the document editor before requesting language features.".into();
            return None;
        }
        self.peek=None;
        self.format=None;
        self.fix=None;
        self.rename=None;
        self.signature=None;
        self.inline_hover=None;
        self.inline_suggest=false;
        self.suggest_keys.forget();
        let Some((path, doc, caret)) = current else {
            self.status = "Open a saved local document to navigate.".into();
            return None;
        };
        let Some(server) = self.session.as_mut() else {
            self.status = "Review and start a trusted language server first. Nothing was launched or shared.".into();
            return None;
        };
        let Some(shared) = self.shared.as_ref().filter(|s| s.matches(Some((path, doc)))) else {
            self.status = "Explicitly share this document and its current revision before navigating.".into();
            return None;
        };
        let Ok(position) = Position::from_byte(doc, caret) else {
            self.status = "Caret is not at a valid text boundary.".into();
            return None;
        };
        if let Some(id) = self.pending_query {
            if let Err(e) = server.cancel_request(id) {
                self.status = e.to_string();
                return None;
            }
            self.pending_query = None;
        }
        self.query_reply = None;
        let request=match format{
            Some(opts)=>server.request_format(&shared.uri,position,doc,opts),
            None=>server.request(kind,&shared.uri,position,doc),
        };
        match request {
            Ok(id) => {
                self.pending_query = Some(id);
                self.status = "Waiting for language result at selected caret…".into();
                Some(id)
            }
            Err(e) => { self.status = e.to_string(); None }
        }
    }

}

/// Percent-encode path data (including #, %, spaces and UTF-8), not URL syntax.
/// Current native Mac/Linux port only. No guessing or network/virtual URI.
fn file_uri(path: &Path) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes()
    };
    #[cfg(not(unix))]
    let bytes = path.to_str()?.as_bytes();
    if bytes.first() != Some(&b'/') {
        return None;
    }
    let mut uri = String::from("file://");
    const HEX: &[u8] = b"0123456789ABCDEF";
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
            uri.push(char::from(b));
        } else {
            uri.push('%');
            uri.push(char::from(HEX[(b >> 4) as usize]));
            uri.push(char::from(HEX[(b & 15) as usize]));
        }
    }
    Some(uri)
}
fn language_id(path: &Path) -> &'static str {
    match path.extension().and_then(|x| x.to_str()).unwrap_or("") {
        "rs" => "rust",
        "ts" => "typescript",
        "tsx" => "typescriptreact",
        "js" => "javascript",
        "jsx" => "javascriptreact",
        "py" => "python",
        "json" => "json",
        "md" => "markdown",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "java" => "java",
        "go" => "go",
        "html" => "html",
        "css" => "css",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        _ => "plaintext",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn manually_accepted_completion_is_one_undoable_edit_and_a_stale_reply_cannot_apply() {
        use super::super::{Action, App};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.rs");
        std::fs::write(&path, "fn").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(path));
        let path = app.tabs[0].path.clone().unwrap();
        let (instance, epoch) = (
            app.tabs[0].model.doc.instance_id(),
            app.tabs[0].model.doc.change_epoch(),
        );
        let make = || PanelAction {
            path: path.clone(),
            kind: PanelActionKind::Edit {
                range: 0..2,
                text: "fn main() {}".into(),
            },
            instance,
            epoch,
            caret: 0,
        };
        app.apply_language(&c, make());
        assert_eq!(app.tabs[0].model.doc.to_string(), "fn main() {}");
        assert_eq!(app.tabs[0].model.text, "fn main() {}");
        assert!(app.tabs[0].model.doc.is_dirty());
        assert_eq!(app.select, Some((12, 12)));
        app.apply_language(&c, make());
        assert!(app.status.contains("no longer matches"));
        app.act(Action::Undo);
        assert_eq!(app.tabs[0].model.doc.to_string(), "fn");
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "fn");
    }

    #[test]
    fn accepted_navigation_selects_unicode_in_focused_editor_without_editing() {
        use super::super::App;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("symbol.rs");
        std::fs::write(&file, "a😀b").unwrap();
        let c = egui::Context::default();
        let mut app = App::new(&c, Some(file.clone()));
        let tab = &app.tabs[0];
        let revision = tab.model.doc.revision();
        let action = PanelAction {
            path: tab.path.clone().unwrap(),
            instance: tab.model.doc.instance_id(),
            epoch: tab.model.doc.change_epoch(),
            caret: 0,
            kind: PanelActionKind::Navigate { range: 1..5 },
        };
        app.apply_language(&c, action);
        assert_eq!(app.select, Some((1, 2)));
        assert_eq!(app.tabs[0].model.doc.revision(), revision);
        assert!(!app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read_to_string(file).unwrap(), "a😀b");
    }

    use super::*;
    #[test]
    #[cfg(unix)]
    fn uri_escaping_and_relative_rejection() {
        assert_eq!(
            file_uri(Path::new("/a #/é.rs")).as_deref(),
            Some("file:///a%20%23/%C3%A9.rs")
        );
        assert!(file_uri(Path::new("a.rs")).is_none());
    }
    #[test]
    fn action_requires_exact_path_text_caret_and_valid_bytes() {
        let a = Document::from("a😀");
        let b = Document::from("b😀");
        let action = PanelAction {
            path: "/one.rs".into(),
            instance: a.instance_id(),
            epoch: a.change_epoch(),
            caret: 1,
            kind: PanelActionKind::Edit {
                range: 0..1,
                text: "z".into(),
            },
        };
        assert!(action.is_current(Path::new("/one.rs"), &a, 1));
        assert!(
            !action.is_current(Path::new("/one.rs"), &Document::from("a😀"), 1),
            "same bytes in a new canonical model must be stale"
        );
        assert!(!action.is_current(Path::new("/one.rs"), &a, 0));
        assert!(!action.is_current(Path::new("/other.rs"), &a, 1));
        assert!(!action.is_current(Path::new("/one.rs"), &b, 1));
        let broken = PanelAction {
            kind: PanelActionKind::Navigate { range: 2..3 },
            ..action
        };
        assert!(!broken.is_current(Path::new("/one.rs"), &a, 1));
    }
    #[test]
    fn shared_document_requires_path_and_exact_contents() {
        let mut a = Document::from("a");
        let d = SharedDoc {
            path: "/one.rs".into(),
            uri: "file:///one.rs".into(),
            approval: fe_lsp::SharedRevision::of(&a),
            version: 1,
        };
        let b = Document::from("b");
        assert!(d.matches(Some((Path::new("/one.rs"), &a))));
        assert!(!d.matches(Some((Path::new("/one.rs"), &b))));
        assert!(!d.matches(Some((Path::new("/other.rs"), &a))));
        assert!(!d.matches(None));
        assert!(!d.matches(Some((Path::new("/one.rs"), &Document::from("a")))));
        a.replace_bytes(0..1, "b").unwrap();
        assert!(!d.matches(Some((Path::new("/one.rs"), &a))));
        assert!(a.undo());
        assert!(d.matches(Some((Path::new("/one.rs"), &a))));
    }
}
