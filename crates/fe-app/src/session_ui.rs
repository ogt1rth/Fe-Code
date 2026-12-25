//! Explicit workspace Save State / Restore State commands. These helpers
//! must not be called automatically from startup or ordinary frame updates.
use super::{
    group_workspace::{DocumentStamp, GroupWorkspace, SessionShape},
    model::Tab,
    App, Mode,
};
use eframe::egui;
use egui::containers::panel::PanelState;
use fe_session::{
    fingerprint, FileIdentity, LayoutState, SavedCopy, Selection, Session, SessionStore,
    SplitWorkspaceSession, TabSession, WorkspaceSession, MAX_RECENT, MAX_SPLIT_BYTES,
    MAX_SPLIT_COPIES, MAX_SPLIT_COPY_BYTES, MAX_TABS,
};
use fe_workspace::{FileStamp, Workspace, WorkspaceSearch};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

const MAX_RESTORE_BYTES: usize = 32 * 1024 * 1024;
const SIDEBAR_ID: &str = "wb-sidebar";
const PANEL_ID: &str = "console-panel";

/// User data path for the native Fe Code app, never the current workspace or
/// another editor's settings. The caller opens this only on explicit action.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn user_store() -> Result<SessionStore, String> {
    use std::os::unix::fs::DirBuilderExt;
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("No absolute home directory for Fe Code settings")?;
    #[cfg(target_os = "macos")]
    let base = home.join("Library/Application Support");
    #[cfg(target_os = "linux")]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    // The user may have not created a Linux XDG directory yet. No recursive
    // search or creation outside the specifically selected app-data path.
    if !base.exists() {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&base)
            .map_err(|e| format!("Could not initialize app-data parent: {e}"))?;
    }
    #[cfg(target_os = "macos")]
    let dir = base.join("Fe Code");
    #[cfg(target_os = "linux")]
    let dir = base.join("fe-code");
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Could not initialize Fe Code app data: {e}")),
    }
    SessionStore::open(dir).map_err(|e| format!("Cannot open Fe Code session store: {e}"))
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn user_store() -> Result<SessionStore, String> {
    Err("Local session persistence has not been enabled on this platform".to_string())
}

fn capture_layout(app: &App, c: &egui::Context) -> LayoutState {
    let screen = c.screen_rect();
    let mut layout = LayoutState::new(screen.width(), screen.height());
    layout.sidebar_visible = app.side;
    layout.panel_visible = app.panel;
    layout.title_visible = !app.zen;
    layout.activity_visible = !app.zen;
    layout.status_visible = !app.zen;
    layout.tabs_visible = !app.zen;
    if let Some(p) = PanelState::load(c, egui::Id::new(SIDEBAR_ID)) {
        let w = p.size().x;
        if w.is_finite() && w > 0. {
            layout.sidebar_width = w.clamp(170., 560.);
        }
    }
    if let Some(p) = PanelState::load(c, egui::Id::new(PANEL_ID)) {
        let h = p.size().y;
        if h.is_finite() && h > 0. {
            layout.panel_height = h.clamp(0., 1e6);
        }
    }
    layout
}
fn apply_layout(app: &mut App, c: &egui::Context, layout: &LayoutState) {
    app.side = layout.sidebar_visible;
    app.panel = layout.panel_visible;
    // This workbench currently exposes Zen mode as a grouped chrome toggle,
    // not arbitrary independent status/title/tab visibility or alternate
    // panel docking. Restore only dimensions/visibility the app can represent.
    app.zen = !layout.title_visible
        && !layout.activity_visible
        && !layout.status_visible
        && !layout.tabs_visible;
    let screen = c.screen_rect();
    let side_w = layout.sidebar_width.clamp(170., 560.);
    let panel_h = layout.panel_height.clamp(0., screen.height().max(0.));
    c.data_mut(|d| {
        d.insert_persisted(
            egui::Id::new(SIDEBAR_ID),
            PanelState {
                rect: egui::Rect::from_min_size(
                    screen.min,
                    egui::vec2(side_w, screen.height().max(0.)),
                ),
            },
        );
        d.insert_persisted(
            egui::Id::new(PANEL_ID),
            PanelState {
                rect: egui::Rect::from_min_size(
                    egui::pos2(screen.left(), screen.bottom() - panel_h),
                    egui::vec2(screen.width().max(0.), panel_h),
                ),
            },
        );
    });
}
fn selection_from(app: &App, c: &egui::Context, i: usize) -> Selection {
    let tab = &app.tabs[i];
    let (anchor, head) = if app.current == Some(i) && app.select.is_some() {
        app.select.unwrap_or((0, 0))
    } else if let Some(v) = &tab.viewport {
        v.endpoints(&tab.model.doc)
    } else {
        egui::TextEdit::load_state(c, egui::Id::new(("editor", tab.id)))
            .and_then(|s| s.cursor.char_range())
            .map_or((0, 0), |r| (r.secondary.index, r.primary.index))
    };
    let len = tab.model.doc.len_chars();
    Selection {
        anchor: anchor.min(len),
        head: head.min(len),
    }
}
fn restore_selection(tab: &mut Tab, c: &egui::Context, requested: Selection) -> Selection {
    let len = tab.model.doc.len_chars();
    let selection = Selection {
        anchor: requested.anchor.min(len),
        head: requested.head.min(len),
    };
    if let Some(v) = &mut tab.viewport {
        v.select(&tab.model.doc, selection.anchor, selection.head);
    } else {
        let id = egui::Id::new(("editor", tab.id));
        let mut state = egui::TextEdit::load_state(c, id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(selection.anchor),
                egui::text::CCursor::new(selection.head),
            )));
        egui::TextEdit::store_state(c, id, state);
    }
    selection
}
pub fn save(app: &App, c: &egui::Context, store: &SessionStore) -> Result<String, String> {
    if app.groups.is_some() {
        return Err("Split session needs the explicitly queued save action.".into());
    }
    if app.multi_root.is_active() {
        return Err(
            "Multi-root session persistence is not supported; no folders or tabs were written."
                .into(),
        );
    }
    let mut state = Session {
        layout: capture_layout(app, c),
        ..Default::default()
    };
    // Remember actual selected paths only, without checking filesystem
    // existence and without reading any open-document contents.
    for p in app.recent_folders.iter().take(MAX_RECENT).rev() {
        state.remember_workspace(p).map_err(|e| e.to_string())?;
    }
    let mut saved = 0usize;
    let mut skipped = 0usize;
    let mut dirty = 0usize;
    if let Some(ws) = &app.root {
        state
            .remember_workspace(ws.root())
            .map_err(|e| e.to_string())?;
        let mut tabs = Vec::new();
        let mut active_tab = None;
        for (i, t) in app.tabs.iter().enumerate() {
            if t.model.doc.is_dirty() {
                dirty += 1;
                continue;
            }
            let Some(path) = t
                .path
                .as_deref()
                .and_then(|p| p.strip_prefix(ws.root()).ok())
                .filter(|p| !p.as_os_str().is_empty() && !p.is_absolute())
            else {
                skipped += 1;
                continue;
            };
            if tabs.len() >= MAX_TABS || tabs.iter().any(|saved: &TabSession| saved.path == path) {
                skipped += 1;
                continue;
            }
            if app.current == Some(i) {
                active_tab = Some(tabs.len());
            }
            tabs.push(TabSession {
                path: path.to_path_buf(),
                selection: selection_from(app, c, i),
            });
        }
        saved = tabs.len();
        state.last_workspace = Some(WorkspaceSession {
            root: ws.root().to_path_buf(),
            tabs,
            active_tab,
        });
    } else {
        skipped = app.tabs.len();
    }
    store.save(&state).map_err(|e| e.to_string())?;
    Ok(format!("Saved local workspace state: {saved} clean tabs; {skipped} untitled/out-of-root/over-limit, {dirty} dirty skipped. No file contents or unsaved edits stored."))
}

struct Prepared {
    ws: Arc<Workspace>,
    worker: WorkspaceSearch,
    tabs: Vec<(usize, Tab, Selection)>,
    next_seq: u64,
    skipped: usize,
}
fn prepare(plan: &WorkspaceSession, mut seq: u64) -> Result<Prepared, String> {
    // The saved root was canonical when selected in Fe Code. Reject a
    // changed symlink/root spelling instead of silently following it.
    let md = std::fs::symlink_metadata(&plan.root)
        .map_err(|e| format!("Saved workspace is unavailable: {e}"))?;
    if !md.is_dir() {
        return Err("Saved workspace is not a directory (or was replaced by a link)".into());
    }
    let ws = Workspace::open(&plan.root).map_err(|e| e.to_string())?;
    if ws.root() != plan.root {
        return Err("Saved workspace resolved elsewhere; open it explicitly instead.".into());
    }
    let mut tabs = Vec::new();
    let mut bytes = 0usize;
    let mut skipped = 0usize;
    for (i, entry) in plan.tabs.iter().enumerate() {
        if bytes >= MAX_RESTORE_BYTES {
            skipped += plan.tabs.len() - i;
            break;
        }
        // Inspect the original descriptor stamp before ever reading bytes.
        // Repeated hard-link aliases are one working copy, and a large item
        // cannot consume the remaining budget or prevent later small tabs.
        let stamp = match ws.file_stamp(&entry.path) {
            Ok(s) => s,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        if stamp.len_bytes() as u128 > (MAX_RESTORE_BYTES - bytes) as u128
            || tabs.iter().any(|(_, t, _): &(usize, Tab, Selection)| {
                t.file_identity == Some(stamp.file_identity())
            })
        {
            skipped += 1;
            continue;
        }
        let read = match ws.read_document_matching(&entry.path, &stamp) {
            Ok(s) => s,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        let n = read.text.len();
        let mut tab = match Tab::from_stamped(seq, ws.root().join(&entry.path), read) {
            Ok(t) => t,
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        // Large-file model cursor state does not need a drawn text widget.
        if let Some(v) = &mut tab.viewport {
            v.select(
                &tab.model.doc,
                entry.selection.anchor.min(tab.model.doc.len_chars()),
                entry.selection.head.min(tab.model.doc.len_chars()),
            );
        }
        seq = seq.checked_add(1).ok_or("Too many editor IDs")?;
        bytes += n;
        tabs.push((i, tab, entry.selection));
    }
    // Create the bounded search worker for this exact opened handle before
    // replacing any old workspace state. No project tasks are started.
    let worker = WorkspaceSearch::new(ws.clone())
        .map_err(|e| format!("Cannot start workspace search: {e}"))?;
    Ok(Prepared {
        ws: Arc::new(ws),
        worker,
        tabs,
        next_seq: seq,
        skipped,
    })
}

/// Explicit restore command: reject dirty tabs before opening anything.
/// Prepare all bounded scoped reads before replacing clean app state.
#[cfg(test)]
pub fn restore(app: &mut App, c: &egui::Context, store: &SessionStore) -> Result<String, String> {
    check_restore_safe(app)?;
    let state = store
        .load()
        .map_err(|e| e.to_string())?
        .ok_or("No saved workspace state.")?;
    restore_flat(app, c, &state)
}

fn check_restore_safe(app: &App) -> Result<(), String> {
    if app.multi_root.is_active() {
        return Err("Multi-root session restore is unsupported; no workspace was replaced.".into());
    }
    if app.tabs.iter().any(|t| t.model.doc.is_dirty()) {
        return Err("Save or close unsaved edits before restoring workspace state.".into());
    }
    if app.pending.is_some() {
        return Err("Resolve the pending editor confirmation before restoring a session.".into());
    }
    Ok(())
}

fn restore_flat(app: &mut App, c: &egui::Context, state: &Session) -> Result<String, String> {
    check_restore_safe(app)?;
    if state.split_workspace.is_some() {
        return Err("Split session needs the explicitly queued restore action.".into());
    }
    let Some(plan) = state.restore_plan(true) else {
        apply_layout(app, c, &state.layout);
        app.recent_folders = state.recent_workspaces.iter().take(10).cloned().collect();
        c.request_repaint();
        return Ok("Restored layout and recent folders; no saved workspace to open.".into());
    };
    let prepared = prepare(plan, app.seq)?;
    let mut active = prepared
        .tabs
        .iter()
        .position(|(old, _, _)| Some(*old) == plan.active_tab);
    if active.is_none() && !prepared.tabs.is_empty() {
        active = Some(0);
    }
    let mut tabs = Vec::with_capacity(prepared.tabs.len());
    let mut selection = None;
    for (_, mut tab, requested) in prepared.tabs {
        let restored = restore_selection(&mut tab, c, requested);
        if active == Some(tabs.len()) {
            selection = Some((restored.anchor, restored.head));
        }
        tabs.push(tab);
    }
    // Every fallible input/provisioning step is finished. Switch to this
    // workspace atomically from the app state perspective.
    app.stop_job();
    app.multi_generation = None;
    app.multi_disk.cancel();
    app.multi_root.clear();
    app.terminal.cancel_pending_start();
    app.query.clear();
    app.hits.clear();
    app.search_view.reset(&mut app.search_paths);
    app.fs_prompt = None;
    app.scm = Default::default();
    app.selected_root_binding = App::ordinary_binding(&prepared.ws);
    app.root = Some(prepared.ws);
    app.worker = Some(prepared.worker);
    // Only last working-copy release drops its copy-bound sessions and
    // cached edits. Old IDs never alias the staged restored models.
    for i in 0..app.tabs.len() {
        app.retire_document(i);
    }
    app.clear_view_effects();
    // The selected saved format contains one group. Current clean group's
    // old bindings are retired exactly once after every restore read succeeds.
    app.groups = None;
    app.group_present = Default::default();
    app.group_focus = None;
    app.parked_drivers.clear();
    app.tabs = tabs;
    app.current = active;
    app.seq = prepared.next_seq;
    app.last_tab = None;
    app.find.close();
    app.select = selection;
    app.focus_editor = app.current.is_some();
    app.line = 1;
    app.col = 1;
    app.tree_open = true;
    app.mode = Mode::Explorer;
    app.recent_folders = state.recent_workspaces.iter().take(10).cloned().collect();
    let root = app.root.as_ref().unwrap().root().to_path_buf();
    app.recent_folders.retain(|p| p != &root);
    app.recent_folders.insert(0, root);
    app.recent_folders.truncate(10);
    app.refresh();
    apply_layout(app, c, &state.layout);
    c.request_repaint();
    Ok(format!("Restored {} saved clean tabs; {} unavailable/unsafe/over-limit skipped. Opened current disk contents only.",app.tabs.len(),prepared.skipped))
}

// Split v2 is deliberately narrower than legacy flat restore: it can only
// restore into the exact still-selected single workspace directory. The
// local JSON is untrusted metadata, never authority to open another root.
const JOB_LIMIT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
struct CopyGuard {
    id: u64,
    path: Option<PathBuf>,
    identity: Option<(u64, u64)>,
    stamp: DocumentStamp,
    virtualized: bool,
}

struct SessionGuard {
    root: Arc<Workspace>,
    root_identity: FileIdentity,
    copies: Vec<CopyGuard>,
    groups: Option<SessionShape>,
    flat_selections: Vec<Selection>,
    current: Option<usize>,
    seq: u64,
}

#[cfg(unix)]
fn verify_selected_root(ws: &Workspace, expected: FileIdentity) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    let descriptor = FileIdentity::from(ws.root_identity().map_err(|e| e.to_string())?);
    let metadata = std::fs::symlink_metadata(ws.root()).map_err(|e| e.to_string())?;
    let live = FileIdentity::from((metadata.dev(), metadata.ino()));
    if descriptor != expected
        || live != expected
        || !metadata.is_dir()
        || ws.root().canonicalize().map_err(|e| e.to_string())? != ws.root()
    {
        return Err(
            "Selected root no longer names the same directory; reopen it explicitly.".into(),
        );
    }
    Ok(())
}
#[cfg(not(unix))]
fn verify_selected_root(_: &Workspace, _: FileIdentity) -> Result<(), String> {
    Err("Descriptor-bound split sessions are unsupported on this platform.".into())
}

impl SessionGuard {
    fn capture(app: &App, c: &egui::Context) -> Result<Self, String> {
        check_restore_safe(app)?;
        if app.small_ime.active()
            || app
                .tabs
                .iter()
                .any(|t| t.viewport.as_ref().is_some_and(|v| v.ime_active()))
        {
            return Err(
                "Finish the native text composition before saving or restoring a session.".into(),
            );
        }
        let root = app
            .root
            .clone()
            .ok_or("Select the saved workspace folder explicitly first.")?;
        let root_identity = root
            .root_identity()
            .map(FileIdentity::from)
            .map_err(|e| e.to_string())?;
        verify_selected_root(&root, root_identity)?;
        let groups = if let Some(groups) = app.groups.as_ref() {
            if app.select.is_some()
                || groups.layout().groups().into_iter().any(|id| {
                    groups.group(id).is_some_and(|g| {
                        g.tabs().iter().any(|tab| {
                            groups
                                .view(tab.id)
                                .and_then(|v| v.virtual_state())
                                .is_some_and(|state| state.ime_active())
                        })
                    })
                })
            {
                return Err(
                    "Finish the pending editor selection/composition, then retry session state."
                        .into(),
                );
            }
            Some(
                groups
                    .capture_session_shape(&app.tabs)
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let flat_selections = if groups.is_none() {
            (0..app.tabs.len())
                .map(|i| selection_from(app, c, i))
                .collect()
        } else {
            Vec::new()
        };
        let copies = app
            .tabs
            .iter()
            .map(|t| CopyGuard {
                id: t.id,
                path: t.path.clone(),
                identity: t.file_identity,
                stamp: DocumentStamp::capture(&t.model.doc),
                virtualized: t.model.is_virtualized(),
            })
            .collect();
        Ok(Self {
            root,
            root_identity,
            copies,
            groups,
            flat_selections,
            current: app.current,
            seq: app.seq,
        })
    }

    fn still_current(&self, app: &App, c: &egui::Context) -> Result<(), String> {
        let current = Self::capture(app, c)?;
        if !Arc::ptr_eq(&self.root, &current.root)
            || self.root_identity != current.root_identity
            || self.copies != current.copies
            || self.groups != current.groups
            || self.flat_selections != current.flat_selections
            || self.current != current.current
            || self.seq != current.seq
        {
            return Err("Workspace or editor views changed while preparing the session; nothing was replaced.".into());
        }
        Ok(())
    }
}

struct SplitSave {
    state: Session,
    snapshots: Vec<fe_buffer::Snapshot>,
}

fn capture_split_save(
    app: &App,
    c: &egui::Context,
    guard: &SessionGuard,
) -> Result<SplitSave, String> {
    let editors = guard
        .groups
        .as_ref()
        .ok_or("Split editor layout missing.")?
        .editors
        .clone();
    if app.tabs.len() > MAX_SPLIT_COPIES {
        return Err("Too many canonical files for split-session persistence.".into());
    }
    let mut state = Session {
        layout: capture_layout(app, c),
        ..Default::default()
    };
    for p in app.recent_folders.iter().take(MAX_RECENT).rev() {
        state.remember_workspace(p).map_err(|e| e.to_string())?;
    }
    state
        .remember_workspace(guard.root.root())
        .map_err(|e| e.to_string())?;
    let mut copies = Vec::with_capacity(app.tabs.len());
    let mut snapshots = Vec::with_capacity(app.tabs.len());
    let mut total = 0u64;
    for tab in &app.tabs {
        if tab.disk_state.is_some() || tab.saved.is_none() {
            return Err(
                "Resolve external file changes and save all files before saving split state."
                    .into(),
            );
        }
        let path = tab.path.as_deref().and_then(|p| p.strip_prefix(guard.root.root()).ok())
            .filter(|p| !p.as_os_str().is_empty() && !p.is_absolute())
            .ok_or("Split sessions require every view to reference a saved file inside the selected root.")?;
        let identity = tab
            .file_identity
            .map(FileIdentity::from)
            .ok_or("Split sessions require a verified physical identity for every file.")?;
        let bytes = tab.model.doc.len_bytes() as u64;
        total = total
            .checked_add(bytes)
            .ok_or("Split session byte budget exceeded.")?;
        if bytes > MAX_SPLIT_COPY_BYTES || total > MAX_SPLIT_BYTES {
            return Err("Split session source byte budget exceeded (32 MiB across files).".into());
        }
        copies.push(SavedCopy {
            path: path.to_path_buf(),
            identity,
            bytes,
            virtualized: tab.model.is_virtualized(),
            sha256: [0; 32],
        });
        // Rope snapshot shares existing immutable nodes; no source flatten or
        // hashing occurs in the UI thread. Worker compares to checked disk.
        snapshots.push(tab.model.doc.snapshot());
    }
    state.split_workspace = Some(SplitWorkspaceSession {
        root: guard.root.root().to_path_buf(),
        root_identity: guard.root_identity,
        copies,
        editors,
    });
    state.validate().map_err(|e| e.to_string())?;
    Ok(SplitSave { state, snapshots })
}

type SourceStamps = Vec<(PathBuf, FileStamp)>;

fn check_job(cancel: &AtomicBool, started: Instant) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) || started.elapsed() > JOB_LIMIT {
        return Err("Session preparation cancelled or exceeded its work deadline.".into());
    }
    Ok(())
}
fn check_copy_stamp(stamp: &FileStamp, copy: &SavedCopy) -> Result<(), String> {
    if FileIdentity::from(stamp.file_identity()) != copy.identity || stamp.len_bytes() != copy.bytes
    {
        return Err(format!(
            "Saved file identity/size changed: {}",
            copy.path.display()
        ));
    }
    Ok(())
}
fn check_sources(
    ws: &Workspace,
    identity: FileIdentity,
    stamps: &SourceStamps,
) -> Result<(), String> {
    verify_selected_root(ws, identity)?;
    for (path, stamp) in stamps {
        if ws.file_stamp(path).map_err(|e| e.to_string())? != *stamp {
            return Err(format!(
                "Source changed during session preparation: {}",
                path.display()
            ));
        }
    }
    verify_selected_root(ws, identity)
}

fn prepare_split_save(
    ws: &Workspace,
    identity: FileIdentity,
    mut captured: SplitSave,
    cancel: &AtomicBool,
) -> Result<JobResult, String> {
    let started = Instant::now();
    verify_selected_root(ws, identity)?;
    let plan = captured
        .state
        .split_workspace
        .as_mut()
        .ok_or("Split save plan missing.")?;
    let mut stamps = Vec::with_capacity(plan.copies.len());
    for (copy, snapshot) in plan.copies.iter_mut().zip(captured.snapshots) {
        check_job(cancel, started)?;
        let stamp = ws.file_stamp(&copy.path).map_err(|e| e.to_string())?;
        check_copy_stamp(&stamp, copy)?;
        let read = ws
            .read_document_matching(&copy.path, &stamp)
            .map_err(|e| e.to_string())?;
        if !snapshot.matches(&read.text) {
            return Err(format!(
                "Disk source differs from the clean working copy: {}",
                copy.path.display()
            ));
        }
        copy.sha256 = fingerprint(read.text.as_bytes()).map_err(|e| e.to_string())?;
        stamps.push((copy.path.clone(), stamp));
        check_job(cancel, started)?;
    }
    check_sources(ws, identity, &stamps)?;
    check_job(cancel, started)?;
    captured.state.validate().map_err(|e| e.to_string())?;
    Ok(JobResult::Save(Box::new(PreparedSave {
        state: captured.state,
        stamps,
    })))
}

struct PreparedSplit {
    state: Session,
    tabs: Vec<Tab>,
    groups: GroupWorkspace,
    next_seq: u64,
    active: Option<super::group_workspace::ViewHandle>,
    stamps: SourceStamps,
}
fn prepare_split_restore(
    ws: &Workspace,
    identity: FileIdentity,
    state: Session,
    mut seq: u64,
    cancel: &AtomicBool,
) -> Result<JobResult, String> {
    let started = Instant::now();
    verify_selected_root(ws, identity)?;
    let plan = state
        .split_restore_plan(true)
        .ok_or("Invalid split session metadata.")?;
    if plan.root != ws.root() || plan.root_identity != identity {
        return Err("Select the exact saved workspace folder before restoring split state.".into());
    }
    let mut tabs = Vec::with_capacity(plan.copies.len());
    let mut stamps = Vec::with_capacity(plan.copies.len());
    for copy in &plan.copies {
        check_job(cancel, started)?;
        let stamp = ws.file_stamp(&copy.path).map_err(|e| e.to_string())?;
        check_copy_stamp(&stamp, copy)?;
        let read = ws
            .read_document_matching(&copy.path, &stamp)
            .map_err(|e| e.to_string())?;
        if fingerprint(read.text.as_bytes()).map_err(|e| e.to_string())? != copy.sha256 {
            return Err(format!(
                "Saved source revision changed: {}",
                copy.path.display()
            ));
        }
        let mut tab =
            Tab::from_stamped(seq, ws.root().join(&copy.path), read).map_err(|e| e.to_string())?;
        if copy.virtualized && !tab.model.is_virtualized() {
            tab.promote(super::virtual_editor::State::default());
        }
        if copy.virtualized != tab.model.is_virtualized() {
            return Err("Saved renderer no longer matches the source representation.".into());
        }
        seq = seq.checked_add(1).ok_or("Editor ID space exhausted.")?;
        stamps.push((copy.path.clone(), stamp));
        tabs.push(tab);
        check_job(cancel, started)?;
    }
    let groups = GroupWorkspace::restore_session_shape(&mut tabs, &plan.editors)
        .map_err(|e| e.to_string())?;
    let active = groups.active(&tabs).map_err(|e| e.to_string())?;
    check_sources(ws, identity, &stamps)?;
    check_job(cancel, started)?;
    Ok(JobResult::Restore(Box::new(PreparedSplit {
        state,
        tabs,
        groups,
        next_seq: seq,
        active,
        stamps,
    })))
}

struct PreparedSave {
    state: Session,
    stamps: SourceStamps,
}
enum JobResult {
    Save(Box<PreparedSave>),
    Restore(Box<PreparedSplit>),
}

/// Exactly one explicitly queued split-session job. Closing the workbench
/// cancels further preparation; worker results never autonomously save or
/// replace app state. UI guard checks precede both final operations.
pub(crate) struct SessionJob {
    guard: SessionGuard,
    store: SessionStore,
    cancel: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<JobResult, String>>,
}
impl Drop for SessionJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl SessionJob {
    fn spawn(
        guard: SessionGuard,
        store: SessionStore,
        c: &egui::Context,
        action: impl FnOnce(&Workspace, FileIdentity, &AtomicBool) -> Result<JobResult, String>
            + Send
            + 'static,
    ) -> Result<Self, String> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let ws = guard.root.clone();
        let identity = guard.root_identity;
        let ctx = c.clone();
        std::thread::Builder::new()
            .name("fe-session".into())
            .spawn(move || {
                let result = action(&ws, identity, &worker_cancel);
                if !worker_cancel.load(Ordering::Relaxed) {
                    let _ = sender.send(result);
                    ctx.request_repaint();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            guard,
            store,
            cancel,
            receiver,
        })
    }
}

fn apply_split(app: &mut App, c: &egui::Context, prepared: PreparedSplit) -> String {
    // All fallible reads, source validations, topology construction and UI
    // guard checks finished. Root remains exactly the already-selected handle.
    app.stop_job();
    app.query.clear();
    app.hits.clear();
    app.search_view.reset(&mut app.search_paths);
    app.fs_prompt = None;
    app.terminal.cancel_pending_start();
    for i in 0..app.tabs.len() {
        app.retire_document(i);
    }
    app.clear_view_effects();
    app.parked_drivers.clear();
    app.group_present = Default::default();
    app.group_focus = prepared.active.map(|h| h.view);
    app.current = prepared.active.map(|h| h.index);
    let files = prepared.tabs.len();
    let views = prepared.groups.tab_count();
    app.tabs = prepared.tabs;
    app.groups = Some(prepared.groups);
    app.seq = prepared.next_seq;
    app.last_tab = None;
    app.find.close();
    app.select = None; // exact per-view pending restorations live in GroupWorkspace.
    app.focus_editor = app.current.is_some();
    app.line = 1;
    app.col = 1;
    app.tree_open = true;
    app.mode = Mode::Explorer;
    app.recent_folders = prepared
        .state
        .recent_workspaces
        .iter()
        .take(10)
        .cloned()
        .collect();
    if let Some(root) = app.root.as_ref().map(|w| w.root().to_path_buf()) {
        app.recent_folders.retain(|p| p != &root);
        app.recent_folders.insert(0, root);
        app.recent_folders.truncate(10);
    }
    app.refresh();
    apply_layout(app, c, &prepared.state.layout);
    c.request_repaint();
    format!("Restored {views} split views of {files} verified clean files.")
}

fn finish_job(
    app: &mut App,
    c: &egui::Context,
    job: &SessionJob,
    result: JobResult,
) -> Result<String, String> {
    job.guard.still_current(app, c)?;
    match result {
        JobResult::Save(prepared) => {
            check_sources(&job.guard.root, job.guard.root_identity, &prepared.stamps)?;
            job.store.save(&prepared.state).map_err(|e| e.to_string())?;
            let plan = prepared
                .state
                .split_workspace
                .as_ref()
                .expect("validated split plan");
            let views: usize = plan.editors.groups.iter().map(|g| g.views.len()).sum();
            Ok(format!(
                "Saved {views} split views of {} clean files. No document contents stored.",
                plan.copies.len()
            ))
        }
        JobResult::Restore(prepared) => {
            check_sources(&job.guard.root, job.guard.root_identity, &prepared.stamps)?;
            Ok(apply_split(app, c, *prepared))
        }
    }
}

fn begin_with_store(
    app: &mut App,
    c: &egui::Context,
    store: SessionStore,
    restore: bool,
) -> Result<String, String> {
    if app.session_job.is_some() {
        return Err("A session action is already being prepared.".into());
    }
    if restore {
        check_restore_safe(app)?;
        let state = store
            .load()
            .map_err(|e| e.to_string())?
            .ok_or("No saved workspace state.")?;
        if state.split_workspace.is_none() {
            return restore_flat(app, c, &state);
        }
        let guard = SessionGuard::capture(app, c)?;
        let plan = state
            .split_restore_plan(true)
            .ok_or("Invalid split state.")?;
        if plan.root != guard.root.root() || plan.root_identity != guard.root_identity {
            return Err(
                "Select the exact saved workspace folder before restoring split state.".into(),
            );
        }
        let seq = guard.seq;
        app.session_job = Some(SessionJob::spawn(
            guard,
            store,
            c,
            move |ws, id, cancel| prepare_split_restore(ws, id, state, seq, cancel),
        )?);
        Ok("Verifying saved split state and source revisions…".into())
    } else if app.groups.is_some() {
        let guard = SessionGuard::capture(app, c)?;
        let captured = capture_split_save(app, c, &guard)?;
        app.session_job = Some(SessionJob::spawn(
            guard,
            store,
            c,
            move |ws, id, cancel| prepare_split_save(ws, id, captured, cancel),
        )?);
        Ok("Reviewing clean split-view metadata and file revisions…".into())
    } else {
        save(app, c, &store)
    }
}

pub(crate) fn begin(app: &mut App, c: &egui::Context, restore: bool) {
    let result = user_store().and_then(|store| begin_with_store(app, c, store, restore));
    app.status = result.unwrap_or_else(|e| format!("Workspace session: {e}"));
}

pub(crate) fn poll(app: &mut App, c: &egui::Context) {
    let Some(job) = app.session_job.take() else {
        return;
    };
    match job.receiver.try_recv() {
        Err(mpsc::TryRecvError::Empty) => app.session_job = Some(job),
        Err(mpsc::TryRecvError::Disconnected) => {
            app.status = "Workspace session preparation stopped; nothing was replaced.".into()
        }
        Ok(result) => {
            app.status = result
                .and_then(|ready| finish_job(app, c, &job, ready))
                .unwrap_or_else(|e| format!("Workspace session: {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    fn fixture() -> (tempfile::TempDir, PathBuf, SessionStore, egui::Context) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("app-data");
        let project = tmp.path().join("project");
        std::fs::create_dir(&data).unwrap();
        std::fs::create_dir(&project).unwrap();
        let project = project.canonicalize().unwrap();
        (
            tmp,
            project,
            SessionStore::open(data).unwrap(),
            egui::Context::default(),
        )
    }
    #[test]
    fn metadata_only_roundtrip_keeps_active_selection_and_skips_outside_tab() {
        let (tmp, project, store, c) = fixture();
        std::fs::write(project.join("a.rs"), "αβγ").unwrap();
        std::fs::write(project.join("b.rs"), "outside content test").unwrap();
        let outside = tmp.path().join("outside");
        std::fs::write(&outside, "not selected").unwrap();
        let mut app = App::new(&c, None);
        app.folder(project.clone());
        app.open(project.join("a.rs"));
        app.open(project.join("b.rs"));
        app.open(outside);
        app.current = Some(0);
        app.select = Some((2, 1));
        app.side = false;
        app.panel = true;
        let msg = save(&app, &c, &store).unwrap();
        assert!(msg.contains("2 clean tabs"));
        assert!(msg.contains("1 untitled/out-of-root"));
        let saved = store.load().unwrap().unwrap();
        let plan = saved.last_workspace.unwrap();
        assert_eq!(plan.tabs.len(), 2);
        assert_eq!(plan.active_tab, Some(0));
        assert_eq!(plan.tabs[0].selection, Selection { anchor: 2, head: 1 });
        std::fs::write(project.join("a.rs"), "short").unwrap(); // restore must read disk, not a hidden saved buffer
        let mut fresh = App::new(&c, None);
        restore(&mut fresh, &c, &store).unwrap();
        assert_eq!(fresh.tabs.len(), 2);
        assert_eq!(fresh.current, Some(0));
        assert_eq!(fresh.tabs[0].model.all(), "short");
        assert_eq!(fresh.select, Some((2, 1)));
        assert!(!fresh.side);
        assert!(fresh.panel);
    }
    #[test]
    fn dirty_tab_refuses_even_reading_restore_workspace() {
        let (_tmp, project, store, c) = fixture();
        let mut orig = App::new(&c, None);
        orig.folder(project.clone());
        save(&orig, &c, &store).unwrap();
        let mut fresh = App::new(&c, None);
        fresh
            .tabs
            .push(Tab::from_opened(99, project.join("dirty"), "keep".into()).unwrap());
        fresh.tabs[0].model.doc.replace_bytes(4..4, "!").unwrap();
        assert!(restore(&mut fresh, &c, &store).is_err());
        assert!(fresh.root.is_none());
        assert_eq!(fresh.tabs[0].model.doc.to_string(), "keep!");
    }
    #[cfg(unix)]
    #[test]
    fn explicit_restore_skips_symlink_and_missing_and_preserves_existing_disk() {
        let (tmp, project, store, c) = fixture();
        let outside = tmp.path().join("outside");
        std::fs::write(&outside, "do not read").unwrap();
        std::os::unix::fs::symlink(&outside, project.join("link")).unwrap();
        std::fs::write(project.join("safe"), "safe contents").unwrap();
        let plan = WorkspaceSession {
            root: project.clone(),
            tabs: ["link", "missing", "safe"]
                .into_iter()
                .map(|p| TabSession {
                    path: p.into(),
                    selection: Selection {
                        anchor: 999,
                        head: 999,
                    },
                })
                .collect(),
            active_tab: Some(0),
        };
        store
            .save(&Session {
                last_workspace: Some(plan),
                ..Default::default()
            })
            .unwrap();
        let mut a = App::new(&c, None);
        assert!(restore(&mut a, &c, &store)
            .unwrap()
            .contains("2 unavailable"));
        assert_eq!(a.tabs.len(), 1);
        assert_eq!(
            a.tabs[0].path.as_deref(),
            Some(project.join("safe").as_path())
        );
        assert_eq!(a.select, Some((13, 13)));
        assert_eq!(std::fs::read_to_string(outside).unwrap(), "do not read");
    }

    fn drain_session(app: &mut App, c: &egui::Context) {
        let until = Instant::now() + Duration::from_secs(8);
        while app.session_job.is_some() && Instant::now() < until {
            poll(app, c);
            std::thread::sleep(Duration::from_millis(3));
        }
        assert!(
            app.session_job.is_none(),
            "synthetic session worker timed out"
        );
    }

    fn split_fixture(project: &Path, c: &egui::Context) -> App {
        use super::super::group_workspace::{ScrollAnchor, ViewInput};
        use fe_editor_groups::{Direction, SplitMode};
        std::fs::write(
            project.join("small.rs"),
            "sensitive synthetic fixture α🐈\n".repeat(100),
        )
        .unwrap();
        std::fs::write(
            project.join("large.rs"),
            "virtual source line α🐈\n".repeat(4000),
        )
        .unwrap();
        let mut app = App::new(c, None);
        app.folder(project.to_path_buf());
        app.open(project.join("small.rs"));
        app.open(project.join("large.rs"));
        assert_eq!(app.tabs.len(), 2);
        assert!(app.tabs[1].model.is_virtualized());
        let mut groups =
            GroupWorkspace::adopt(&mut app.tabs, Some(0), &Default::default()).unwrap();
        let base = groups.active_group();
        let right = groups
            .split(&app.tabs, base, Direction::Right, SplitMode::AllTabs)
            .unwrap();
        groups.resize_split(right.split, 640).unwrap();
        let bottom = groups
            .split(
                &app.tabs,
                right.group,
                Direction::Down,
                SplitMode::ActiveTab,
            )
            .unwrap();
        groups.resize_split(bottom.split, 700).unwrap();
        // One canonical copy is linked into each group that references it.
        let ids = groups.layout().groups();
        for (ordinal, group) in ids.iter().enumerate() {
            let views = groups.group(*group).unwrap().tabs().to_vec();
            for (order, reference) in views.iter().enumerate() {
                let handle = groups.handle(&app.tabs, reference.id).unwrap();
                let stamp = DocumentStamp::capture(&app.tabs[handle.index].model.doc);
                let row = ordinal * 7 + order + 3;
                let pair = (ordinal + 1, order);
                if app.tabs[handle.index].model.is_virtualized() {
                    let resolved = groups.resolve_mut(&mut app.tabs, reference.id).unwrap();
                    let state = resolved.view.virtual_state_mut().unwrap();
                    state.remap_selection(&resolved.copy.model.doc, pair.0, pair.1);
                    state.restore_session_scroll(row, 4.25, ordinal + 2);
                    groups
                        .record_virtual_after_render(&app.tabs, reference.id, stamp)
                        .unwrap();
                } else {
                    groups
                        .record_after_render(
                            &app.tabs,
                            reference.id,
                            stamp,
                            ViewInput {
                                anchor: pair.0,
                                head: pair.1,
                                scroll: ScrollAnchor {
                                    first_row: row,
                                    within_row: 2.5,
                                    horizontal: 6. + ordinal as f32,
                                },
                            },
                        )
                        .unwrap();
                }
            }
        }
        let first = groups.group(base).unwrap().tabs()[1].id;
        groups.activate_view(&app.tabs, first).unwrap();
        groups.activate_group(bottom.group).unwrap();
        app.groups = Some(groups);
        app.sync_group_focus().unwrap();
        app.select = None;
        app
    }

    #[test]
    fn explicit_v2_worker_roundtrip_real_split_layout_and_unique_models() {
        let (_tmp, project, store, c) = fixture();
        let mut app = split_fixture(&project, &c);
        let root = app.root.clone().unwrap();
        let before = app
            .groups
            .as_ref()
            .unwrap()
            .capture_session_shape(&app.tabs)
            .unwrap()
            .editors;
        let old_instances = app
            .tabs
            .iter()
            .map(|t| t.model.doc.instance_id())
            .collect::<Vec<_>>();
        let old_views = app.groups.as_ref().unwrap().layout().groups();
        let queued = begin_with_store(&mut app, &c, store.clone(), false).unwrap();
        assert!(queued.contains("Reviewing"));
        // The worker cannot publish anything before UI guard/commit.
        assert!(!store.path().exists());
        drain_session(&mut app, &c);
        assert!(
            app.status.contains("Saved 5 split views of 2 clean files"),
            "{}",
            app.status
        );
        let data = std::fs::read_to_string(store.path()).unwrap();
        assert!(!data.contains("sensitive synthetic fixture"));
        let saved = store.load().unwrap().unwrap();
        let plan = saved.split_workspace.as_ref().unwrap();
        assert_eq!(plan.editors, before);
        assert_eq!(plan.copies.len(), 2);
        assert!(saved.last_workspace.is_none());
        assert!(saved.split_restore_plan(false).is_none());

        let queued = begin_with_store(&mut app, &c, store.clone(), true).unwrap();
        assert!(queued.contains("Verifying"));
        drain_session(&mut app, &c);
        assert!(
            app.status
                .contains("Restored 5 split views of 2 verified clean files"),
            "{}",
            app.status
        );
        let groups = app.groups.as_ref().unwrap();
        let after = groups.capture_session_shape(&app.tabs).unwrap().editors;
        assert_eq!(after, before);
        assert_eq!(app.tabs.len(), 2);
        assert_eq!(groups.working_copy_count(), 2);
        assert_eq!(groups.tab_count(), 5);
        assert_eq!(
            groups.active(&app.tabs).unwrap().map(|h| h.index),
            app.current
        );
        assert!(Arc::ptr_eq(&root, app.root.as_ref().unwrap()));
        assert_ne!(groups.layout().groups(), old_views);
        for (tab, old) in app.tabs.iter().zip(old_instances) {
            assert_ne!(tab.model.doc.instance_id(), old);
            assert!(!tab.model.doc.is_dirty());
        }
    }

    #[test]
    fn split_save_intervening_edit_and_changed_source_restore_preserve_record_and_views() {
        let (_tmp, project, store, c) = fixture();
        let mut app = split_fixture(&project, &c);
        begin_with_store(&mut app, &c, store.clone(), false).unwrap();
        drain_session(&mut app, &c);
        assert!(app.status.contains("Saved 5 split views"), "{}", app.status);
        let prior = std::fs::read(store.path()).unwrap();
        let previous_layout = app.groups.as_ref().unwrap().layout().clone();
        let previous_doc = app.tabs[0].model.doc.instance_id();

        // Finish worker preparation after external same-size source change.
        // Physical file identity/length alone would accept this; SHA rejects.
        let disk = project.join("small.rs");
        let mut text = std::fs::read_to_string(&disk).unwrap();
        text.replace_range(0..1, "X");
        std::fs::write(&disk, &text).unwrap();
        begin_with_store(&mut app, &c, store.clone(), true).unwrap();
        drain_session(&mut app, &c);
        assert!(
            app.status.contains("source revision changed"),
            "{}",
            app.status
        );
        assert_eq!(app.tabs[0].model.doc.instance_id(), previous_doc);
        assert_eq!(app.groups.as_ref().unwrap().layout(), &previous_layout);
        assert_eq!(std::fs::read(store.path()).unwrap(), prior);
        std::fs::write(&disk, app.tabs[0].model.all().as_bytes()).unwrap();

        // An edit while a save waits invalidates its UI guard even if disk
        // verification succeeded first; no silent save of an unrelated epoch.
        begin_with_store(&mut app, &c, store.clone(), false).unwrap();
        app.tabs[0].model.doc.replace_bytes(0..0, "!").unwrap();
        drain_session(&mut app, &c);
        assert!(
            app.status.contains("unsaved edits") || app.status.contains("changed"),
            "{}",
            app.status
        );
        assert!(app.tabs[0].model.doc.is_dirty());
        assert_eq!(std::fs::read(store.path()).unwrap(), prior);
        assert!(begin_with_store(&mut app, &c, store.clone(), true).is_err());
        assert_eq!(app.groups.as_ref().unwrap().layout(), &previous_layout);
    }

    #[test]
    fn split_restore_requires_the_current_explicitly_selected_root() {
        let (tmp, project, store, c) = fixture();
        let mut app = split_fixture(&project, &c);
        begin_with_store(&mut app, &c, store.clone(), false).unwrap();
        drain_session(&mut app, &c);
        assert!(app.status.contains("Saved 5 split views"), "{}", app.status);
        let other = tmp.path().join("other");
        std::fs::create_dir(&other).unwrap();
        let mut fresh = App::new(&c, None);
        fresh.folder(other.canonicalize().unwrap());
        assert!(begin_with_store(&mut fresh, &c, store.clone(), true).is_err());
        assert_eq!(
            fresh.root.as_ref().unwrap().root(),
            other.canonicalize().unwrap()
        );
        assert!(fresh.tabs.is_empty());
        assert!(fresh.session_job.is_none());
    }
}
