//! Read-only selected-workspace notifications. Watcher events are inert
//! hints: only open saved copies are checked against their actual baseline,
//! never reloaded or rebound automatically. Explorer directory refreshes use
//! the single TreeLoader path, not this document comparison worker.
//!
//! Exact selected Workspace descriptor and live no-follow root identity are
//! reverified around every bounded comparison. Reply delivery also requires
//! the same root allocation, working-copy/document identity, relative path,
//! physical file identity and saved snapshot.
use super::*;
use fe_scm_write::RootIdentity;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound::{Excluded, Unbounded},
    path::Component,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Weak,
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskState {
    Changed,
    Unavailable,
}

const MAX_QUEUED_PROBES: usize = 256;
const MAX_PROBES_PER_BATCH: usize = 4;
const MAX_DIR_HINTS: usize = 128;
type Identity = (u64, u64);

/// Ordinary watcher identity: actual approved Workspace allocation plus
/// descriptor device/inode, not a PathBuf or an authorization to reopen it.
#[derive(Clone)]
pub struct WatchScope {
    workspace: Weak<Workspace>,
    identity: RootIdentity,
}
impl WatchScope {
    fn capture(ws: &Arc<Workspace>) -> Option<Self> {
        let (device, inode) = ws.root_identity().ok()?;
        Some(Self {
            workspace: Arc::downgrade(ws),
            identity: RootIdentity { device, inode },
        })
    }

    fn matches(&self, ws: &Arc<Workspace>) -> bool {
        self.workspace.as_ptr() == Arc::as_ptr(ws)
            && ws
                .root_identity()
                .is_ok_and(|(device, inode)| self.identity == RootIdentity { device, inode })
    }
}

fn bounded_relative(path: &Path, allow_root: bool) -> bool {
    (allow_root || !path.as_os_str().is_empty())
        && path.as_os_str().len() <= 4096
        && path.components().all(|part| {
            matches!(part, Component::Normal(name) if !matches!(
                name.to_string_lossy().to_ascii_lowercase().as_str(),
                ".git" | ".hg" | ".svn"
            ))
        })
}

/// Only currently expanded changed directories or their expanded parents.
/// A single sorted, deduplicated hint set; no recursive listing/cache writes.
fn changed_expanded_dirs(
    tree: &BTreeMap<PathBuf, Vec<Entry>>,
    paths: &BTreeSet<PathBuf>,
) -> BTreeSet<PathBuf> {
    let mut result = BTreeSet::new();
    for path in paths {
        if !bounded_relative(path, true) {
            continue;
        }
        for candidate in [Some(path.as_path()), path.parent()].into_iter().flatten() {
            if result.len() >= MAX_DIR_HINTS {
                return result;
            }
            if tree.contains_key(candidate) {
                result.insert(candidate.to_owned());
            }
        }
    }
    result
}

#[derive(Clone)]
struct Probe {
    id: u64,
    instance: u64,
    rel: PathBuf,
    identity: Option<Identity>,
    original: Arc<fe_buffer::Snapshot>,
}
impl Probe {
    fn reply(self, state: Option<DiskState>, _checked: bool) -> Reply {
        Reply {
            probe: self,
            state,
            #[cfg(test)]
            content_checked: _checked,
        }
    }

    fn matches_tab(&self, tab: &Tab, root: &Workspace) -> bool {
        tab.id == self.id
            && tab.model.doc.instance_id() == self.instance
            && tab.file_identity == self.identity
            && tab
                .path
                .as_deref()
                .and_then(|f| f.strip_prefix(root.root()).ok())
                == Some(self.rel.as_path())
            && tab
                .saved
                .as_ref()
                .is_some_and(|base| Arc::ptr_eq(base, &self.original))
    }
}
struct Reply {
    probe: Probe,
    state: Option<DiskState>,
    #[cfg(test)]
    content_checked: bool,
}
struct DiskBatch {
    replies: Vec<Reply>,
    root_unavailable: bool,
}
struct Pending {
    cancel: Arc<AtomicBool>,
    receiver: Receiver<DiskBatch>,
    probes: Vec<Probe>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeAbort {
    Cancelled,
    RootUnavailable,
}

fn check_root(
    root: &Workspace,
    identity: RootIdentity,
    cancel: &AtomicBool,
) -> Result<(), ProbeAbort> {
    if cancel.load(Ordering::Acquire) {
        return Err(ProbeAbort::Cancelled);
    }
    if super::tree_loader::verify_held_root(root).ok() != Some(identity) {
        return Err(ProbeAbort::RootUnavailable);
    }
    if cancel.load(Ordering::Acquire) {
        return Err(ProbeAbort::Cancelled);
    }
    Ok(())
}

/// Never consume a replacement's contents to decide whether it is a self
/// save. A verified same-inode byte-identical chmod/self-save is unchanged;
/// a new inode is Changed even if its bytes happen to match the old baseline.
fn inspect_probe(
    root: &Workspace,
    root_identity: RootIdentity,
    probe: Probe,
    cancel: &AtomicBool,
) -> Result<Reply, ProbeAbort> {
    check_root(root, root_identity, cancel)?;
    let Some(expected_identity) = probe.identity else {
        return Ok(probe.reply(Some(DiskState::Unavailable), false));
    };
    // Never read an unapproved mounted-device target, even when nested
    // lexically inside the held selected directory.
    if expected_identity.0 != root_identity.device {
        return Ok(probe.reply(Some(DiskState::Unavailable), false));
    }
    let stamped = root.file_stamp(&probe.rel);
    check_root(root, root_identity, cancel)?;
    let Ok(stamp) = stamped else {
        return Ok(probe.reply(Some(DiskState::Unavailable), false));
    };
    let actual_identity = stamp.file_identity();
    if actual_identity.0 != root_identity.device {
        return Ok(probe.reply(Some(DiskState::Unavailable), false));
    }
    if actual_identity != expected_identity {
        return Ok(probe.reply(Some(DiskState::Changed), false));
    }
    if stamp.len_bytes() > fe_workspace::MAX_EDIT_BYTES as u64 {
        return Ok(probe.reply(Some(DiskState::Unavailable), false));
    }
    // Full stamp revalidated inside the no-follow opened descriptor before
    // and after bytes are read. A final metadata check catches a path rebind
    // while we held the old descriptor. No new path is opened for contents.
    check_root(root, root_identity, cancel)?;
    let opened = root.read_document_matching(&probe.rel, &stamp);
    check_root(root, root_identity, cancel)?;
    let still_current = root.file_stamp(&probe.rel).ok() == Some(stamp);
    check_root(root, root_identity, cancel)?;
    let state = match opened {
        Ok(current) if current.stamp == stamp && still_current => {
            (!probe.original.matches(&current.text)).then_some(DiskState::Changed)
        }
        _ => Some(DiskState::Unavailable),
    };
    Ok(probe.reply(state, true))
}

#[derive(Default)]
pub struct DiskChecks {
    scope: Option<WatchScope>,
    queued: BTreeMap<u64, Probe>,
    pending: Option<Pending>,
    previous: Option<u64>,
}
impl Drop for DiskChecks {
    fn drop(&mut self) {
        self.clear();
    }
}
impl DiskChecks {
    pub fn clear(&mut self) {
        if let Some(pending) = self.pending.take() {
            pending.cancel.store(true, Ordering::Release);
        }
        self.scope = None;
        self.previous = None;
        self.queued.clear();
    }

    fn bind_scope(&mut self, ws: Option<&Arc<Workspace>>) {
        let matches = match (self.scope.as_ref(), ws) {
            (Some(old), Some(current)) => old.matches(current),
            (None, None) => true,
            _ => false,
        };
        if !matches {
            self.clear();
            self.scope = ws.and_then(WatchScope::capture);
        }
    }

    pub fn enqueue(
        &mut self,
        ws: &Arc<Workspace>,
        tabs: &[Tab],
        paths: &BTreeSet<PathBuf>,
        all: bool,
    ) {
        self.bind_scope(Some(ws));
        if self.scope.is_none() {
            return;
        }
        for t in tabs {
            let Some(rel) = t
                .path
                .as_ref()
                .and_then(|p| p.strip_prefix(ws.root()).ok())
                .filter(|p| bounded_relative(p, false))
            else {
                continue;
            };
            if !all && !paths.contains(rel) {
                continue;
            }
            if self.queued.len() >= MAX_QUEUED_PROBES && !self.queued.contains_key(&t.id) {
                continue;
            }
            if let Some(base) = &t.saved {
                self.queued.insert(
                    t.id,
                    Probe {
                        id: t.id,
                        instance: t.model.doc.instance_id(),
                        rel: rel.to_owned(),
                        identity: t.file_identity,
                        original: base.clone(),
                    },
                );
            }
        }
    }

    /// Nonblocking delivery plus one serialized 4-probe job, with queued
    /// remainder retained. Returns true only if the exact selected root was
    /// lost; caller invalidates tree scope and stops the pathname watcher.
    pub fn tick(
        &mut self,
        c: &egui::Context,
        ws: Option<&Arc<Workspace>>,
        tabs: &mut [Tab],
    ) -> bool {
        self.bind_scope(ws);
        let (Some(ws), Some(scope)) = (ws, self.scope.as_ref()) else {
            return false;
        };
        let response = self
            .pending
            .as_ref()
            .map(|pending| pending.receiver.try_recv());
        match response {
            Some(Ok(batch)) => {
                self.pending = None;
                if batch.root_unavailable {
                    self.clear();
                    return true;
                }
                for reply in batch.replies {
                    // A later hint for the same copy has not been checked yet;
                    // don't roll its status back to an older observation.
                    if self.queued.contains_key(&reply.probe.id) {
                        continue;
                    }
                    if let Some(tab) = tabs.iter_mut().find(|t| reply.probe.matches_tab(t, ws)) {
                        tab.disk_state = reply.state;
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                if let Some(old) = self.pending.take() {
                    for probe in old.probes {
                        if self.queued.len() < MAX_QUEUED_PROBES {
                            self.queued.entry(probe.id).or_insert(probe);
                        }
                    }
                }
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        if self.pending.is_none() && !self.queued.is_empty() {
            // Rotate through sorted stable IDs so frequent edits in a low-ID
            // file cannot indefinitely starve the queued inactive copy.
            let cursor = self.previous.unwrap_or(0);
            let work = self
                .queued
                .range((Excluded(cursor), Unbounded))
                .chain(self.queued.range(..=cursor))
                .take(MAX_PROBES_PER_BATCH)
                .map(|(_, probe)| probe.clone())
                .collect::<Vec<_>>();
            let ids = work.iter().map(|p| p.id).collect::<Vec<_>>();
            let probes = work.clone();
            let root = ws.clone();
            let identity = scope.identity;
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = cancel.clone();
            let (tx, rx) = mpsc::sync_channel(1);
            if std::thread::Builder::new()
                .name("fe-disk-review".into())
                .spawn(move || {
                    let mut batch = DiskBatch {
                        replies: Vec::with_capacity(work.len()),
                        root_unavailable: false,
                    };
                    for probe in work {
                        match inspect_probe(&root, identity, probe, &worker_cancel) {
                            Ok(reply) => batch.replies.push(reply),
                            Err(ProbeAbort::RootUnavailable) => {
                                batch.root_unavailable = true;
                                batch.replies.clear();
                                break;
                            }
                            Err(ProbeAbort::Cancelled) => return,
                        }
                    }
                    if !worker_cancel.load(Ordering::Acquire) {
                        let _ = tx.send(batch);
                    }
                })
                .is_ok()
            {
                self.previous = ids.last().copied();
                for id in ids {
                    self.queued.remove(&id);
                }
                self.pending = Some(Pending {
                    cancel,
                    receiver: rx,
                    probes,
                });
            }
        }
        if self.pending.is_some() {
            c.request_repaint_after(Duration::from_millis(60));
        }
        false
    }
}
impl App {
    fn stop_ordinary_disk_watch(&mut self) {
        self.watch_root = None;
        self.watch.select_workspace(None);
        self.disk_checks.clear();
    }

    pub fn poll_disk_changes(&mut self, c: &egui::Context) {
        if self.multi_root.is_active() {
            // A legacy watcher follows a pathname. Multi-root disk checks use only
            // approved directory handles and must never start this old watcher.
            self.stop_ordinary_disk_watch();
            let now = std::time::Instant::now();
            if let Some(notices) = self.multi_disk.take_ready(now) {
                for notice in notices {
                    let Some(tab) = self.tabs.iter_mut().find(|tab| {
                        tab.id == notice.tab_id() && tab.path.as_deref() == Some(notice.path())
                    }) else {
                        continue;
                    };
                    if self
                        .multi_root
                        .disk_target(tab)
                        .as_ref()
                        .is_some_and(|current| notice.matches(current))
                    {
                        tab.disk_state = notice.state;
                        if let Some(relative) = notice.refresh_parent() {
                            self.multi_root
                                .refresh_changed_parent(notice.root_id(), relative);
                        }
                    }
                }
            }
            if self.multi_disk.due(now) {
                let n = self.tabs.len();
                let mut targets = Vec::with_capacity(multiroot_disk::MAX_OPEN_PROBES);
                // Keep the focused file live and rotate the remaining budget
                // through large tab sets; an inactive 65th tab is not invisible.
                let focused = self
                    .current
                    .and_then(|i| self.tabs.get(i))
                    .and_then(|t| self.multi_root.disk_target(t));
                if let Some(t) = focused {
                    targets.push(t);
                }
                let start = self.multi_disk_next.checked_rem(n).unwrap_or(0);
                let mut scanned = 0;
                while scanned < n.min(multiroot_disk::MAX_OPEN_PROBES * 4)
                    && targets.len() < multiroot_disk::MAX_OPEN_PROBES
                {
                    let index = (start + scanned) % n;
                    scanned += 1;
                    if Some(index) != self.current {
                        if let Some(t) = self.multi_root.disk_target(&self.tabs[index]) {
                            targets.push(t);
                        }
                    }
                }
                self.multi_disk_next = if n == 0 { 0 } else { (start + scanned) % n };
                self.multi_disk.submit(now, targets);
            }
            if !self.tabs.is_empty() || self.multi_disk.pending() {
                c.request_repaint_after(self.multi_disk.until_due(now));
            }
            return;
        }
        if self.multi_disk.pending() {
            let _ = self.multi_disk.take_ready(std::time::Instant::now());
        }
        if self.tree_scope_lost {
            self.stop_ordinary_disk_watch();
            return;
        }
        let Some(ws) = self.root.clone() else {
            self.stop_ordinary_disk_watch();
            return;
        };
        if !self
            .watch_root
            .as_ref()
            .is_some_and(|scope| scope.matches(&ws))
        {
            // Reset even when two explicitly selected handles have the same
            // canonical spelling. Only the loader's successfully verified root
            // rows authorize starting this ordinary metadata watcher.
            self.stop_ordinary_disk_watch();
            self.watched_dirty = true;
            if !self.tree.contains_key(Path::new("")) {
                return;
            }
            let Some(scope) = WatchScope::capture(&ws) else {
                self.invalidate_tree_scope(c);
                return;
            };
            let expected = (scope.identity.device, scope.identity.inode);
            self.watch_root = Some(scope);
            self.watch.select_workspace_expected(ws.root(), expected);
        }
        if self.watched_dirty {
            self.watched_dirty = false;
            self.watch.set_targets(&self.tree, &self.tabs);
        }
        if let Some(batch) = self.watch.poll(c) {
            if batch.root_unavailable {
                self.stop_ordinary_disk_watch();
                self.invalidate_tree_scope(c);
                return;
            }
            if batch.overflow {
                self.status =
                    "Workspace change list incomplete. Use Refresh Explorer for a full refresh."
                        .into();
            }
            let paths = batch
                .changes
                .into_iter()
                .map(|e| e.path)
                .collect::<BTreeSet<_>>();
            self.disk_checks
                .enqueue(&ws, &self.tabs, &paths, batch.overflow);
            // Schedule the exact same existing TreeLoader pipeline as pointer
            // expansion/refresh. No second listing or recursive IO in this
            // document worker.
            let directories = changed_expanded_dirs(&self.tree, &paths);
            for dir in directories {
                self.refresh_tree_directory(c, ws.clone(), &dir);
            }
        }
        if self.tree_scope_lost || self.disk_checks.tick(c, Some(&ws), &mut self.tabs) {
            self.stop_ordinary_disk_watch();
            self.invalidate_tree_scope(c);
        }
    }
    pub fn external_banner(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.current else {
            return;
        };
        let Some(t) = self.tabs.get(i) else {
            return;
        };
        let Some(st) = t.disk_state else {
            return;
        };
        let dirty = t.model.doc.is_dirty();
        let reload = ui
            .horizontal_wrapped(|ui| {
                ui.label(match st {
                    DiskState::Changed => "The file on disk has changed.",
                    DiskState::Unavailable => "The file on disk is no longer available.",
                });
                if dirty {
                    ui.weak("Your edits are preserved. Save As to keep a separate copy.");
                }
                ui.add_enabled(
                    st == DiskState::Changed
                        && !dirty
                        && (self.multi_root.is_active() || !self.tree_scope_lost),
                    egui::Button::new("Reload from disk"),
                )
                .clicked()
            })
            .inner;
        if reload {
            self.reload_external(i);
        }
    }
    /// Only the explicit Reload command consumes disk bytes. A fresh model
    /// identity invalidates syntax spans, grouped editing, and async UI caches.
    pub(crate) fn reload_external(&mut self, i: usize) {
        let ordinary = !self.multi_root.is_active();
        if ordinary && self.tree_scope_lost {
            self.status = "Reload refused: reopen the selected workspace folder.".into();
            return;
        }
        let Some(tab) = self.tabs.get(i) else { return };
        if tab.model.doc.is_dirty() || tab.disk_state != Some(DiskState::Changed) {
            return;
        }
        let Some(path) = tab.path.as_ref() else {
            return;
        };
        let owner = match self.multi_root.workspace_for_path(path) {
            Ok(ws) => ws,
            Err(e) => {
                self.status = format!("Reload refused: {e}");
                return;
            }
        };
        let Some(ws) = owner.as_deref().or(self.root.as_deref()) else {
            return;
        };
        let Ok(rel) = path.strip_prefix(ws.root()) else {
            return;
        };
        let held_root = if ordinary {
            match super::tree_loader::verify_held_root(ws) {
                Ok(identity) => Some(identity),
                Err(reason) => {
                    self.invalidate_tree_scope(&self.ui_ctx.clone());
                    self.status = format!("Reload refused: {reason}");
                    return;
                }
            }
        } else {
            None
        };
        let copy_id = tab.id;
        let token = if let Some(store) = &mut self.groups {
            match store.prepare_reload(&self.tabs, copy_id) {
                Ok(t) => Some(t),
                Err(e) => {
                    self.status = e.to_string();
                    return;
                }
            }
        } else {
            None
        };
        let selection = super::editor_ops::selection(&self.ui_ctx, tab);
        // Read through the approved owner only. Never bind the replacement to
        // a second editor that already owns the same inode via a hard link.
        let verify_root = || -> std::io::Result<()> {
            if let Some(expected) = held_root {
                let current =
                    super::tree_loader::verify_held_root(ws).map_err(std::io::Error::other)?;
                if current != expected {
                    return Err(std::io::Error::other(
                        "Selected workspace identity changed.",
                    ));
                }
            }
            Ok(())
        };
        let loaded = (|| -> std::io::Result<Tab> {
            verify_root()?;
            let stamp = ws.file_stamp(rel)?;
            verify_root()?;
            if held_root.is_some_and(|root| root.device != stamp.file_identity().0) {
                return Err(std::io::Error::other(
                    "Replacement is on an unapproved device.",
                ));
            }
            if self
                .tabs
                .iter()
                .enumerate()
                .any(|(j, t)| j != i && t.file_identity == Some(stamp.file_identity()))
            {
                return Err(std::io::Error::other(
                    "replacement file already belongs to another open editor",
                ));
            }
            let text = ws.read_document_matching(rel, &stamp)?;
            verify_root()?;
            if held_root.is_some() && ws.file_stamp(rel)? != stamp {
                return Err(std::io::Error::other("File changed during reload; retry."));
            }
            verify_root()?;
            Tab::from_stamped(copy_id, path.to_owned(), text)
        })();
        match loaded {
            Ok(mut new) => {
                if let (Some(store), Some(token)) = (&mut self.groups, token) {
                    match store.commit_reload(&mut self.tabs, token, new) {
                        Ok(_) => {
                            self.retire_document(i);
                            self.watched_dirty = true;
                            // Coordinator retained each view's own selection and queued exact restoration.
                            self.status = "Reloaded all views from the same working copy".into();
                        }
                        Err(e) => self.status = format!("Reload refused: {}", e.error),
                    }
                    return;
                }
                let sel = super::small_input::snap_selection(&new.model.doc, selection);
                self.retire_document(i);
                // One canonical working-copy ID survives. Changing the actual
                // document instance invalidates revision-bound diagnostics,
                // completion, find results, decorations and cursor histories.
                let id = egui::Id::new(("editor", copy_id));
                if let Some(v) = &mut new.viewport {
                    v.select(&new.model.doc, sel.0, sel.1);
                }
                let mut state = egui::text_edit::TextEditState::default();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(sel.0),
                        egui::text::CCursor::new(sel.1),
                    )));
                egui::TextEdit::store_state(&self.ui_ctx, id, state);
                self.tabs[i] = new;
                if self.current == Some(i) {
                    self.select = Some(sel);
                    self.focus_editor = true;
                }
                self.watched_dirty = true;
                self.status = "Reloaded from disk".into();
            }
            Err(e) => {
                if ordinary && verify_root().is_err() {
                    self.invalidate_tree_scope(&self.ui_ctx.clone());
                }
                self.status = format!("Reload: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_reload_changes_identity_and_cannot_discard_dirty_buffers() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("data.rs");
        std::fs::write(&path, "initial").unwrap();
        let c = egui::Context::default();
        let mut a = super::super::App::new(&c, Some(d.path().into()));
        a.open(path.clone());
        let old = (a.tabs[0].id, a.tabs[0].model.doc.instance_id());
        std::fs::write(&path, "different").unwrap();
        a.tabs[0].disk_state = Some(DiskState::Changed);
        a.reload_external(0);
        assert_eq!(a.tabs[0].id, old.0);
        assert_ne!(a.tabs[0].model.doc.instance_id(), old.1);
        assert_eq!(a.tabs[0].model.doc.to_string(), "different");
        a.tabs[0].model.doc.replace_text("unsaved");
        a.tabs[0].disk_state = Some(DiskState::Changed);
        let id = a.tabs[0].id;
        a.reload_external(0);
        assert_eq!(id, a.tabs[0].id);
        assert_eq!(a.tabs[0].model.doc.to_string(), "unsaved");
    }
    #[test]
    fn reload_never_rebinds_to_another_open_inode_or_moves_other_tabs_cursor() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let first = root.join("first.txt");
        let second = root.join("second.txt");
        std::fs::write(&first, "A").unwrap();
        std::fs::write(&second, "B").unwrap();
        let c = egui::Context::default();
        let mut app = super::super::App::new(&c, Some(root));
        app.open(first.clone());
        app.open(second.clone());
        let ids: Vec<_> = app
            .tabs
            .iter()
            .map(|t| (t.id, t.model.doc.instance_id()))
            .collect();
        app.select = Some((1, 0));
        app.focus_editor = false;
        std::fs::rename(&first, tmp.path().join("previous-first")).unwrap();
        std::fs::hard_link(&second, &first).unwrap();
        app.tabs[0].disk_state = Some(DiskState::Changed);
        app.reload_external(0);
        assert!(app.status.contains("another open editor"));
        assert_eq!(app.tabs[0].model.doc.to_string(), "A");
        assert_eq!(
            ids,
            app.tabs
                .iter()
                .map(|t| (t.id, t.model.doc.instance_id()))
                .collect::<Vec<_>>()
        );
        std::fs::rename(&first, tmp.path().join("duplicate-link")).unwrap();
        std::fs::write(&first, "replacement").unwrap();
        app.reload_external(0);
        assert_eq!(app.tabs[0].id, ids[0].0);
        assert_ne!(app.tabs[0].model.doc.instance_id(), ids[0].1);
        assert_eq!(app.tabs[0].model.doc.to_string(), "replacement");
        assert_eq!(app.current, Some(1));
        assert_eq!(app.select, Some((1, 0)));
        assert!(!app.focus_editor);
    }
    fn open_stamped(ws: &Workspace, id: u64, rel: &str) -> Tab {
        Tab::from_stamped(id, ws.root().join(rel), ws.read_document(rel).unwrap()).unwrap()
    }

    fn drive(s: &mut DiskChecks, ctx: &egui::Context, w: &Arc<Workspace>, t: &mut [Tab]) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if s.tick(ctx, Some(w), t) {
                return true;
            }
            if s.pending.is_none() && s.queued.is_empty() {
                return false;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    fn disk_notifications_compare_saved_bytes_and_never_overwrite_dirty_buffer() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        let f = root.join("keep.txt");
        std::fs::write(&f, "old").unwrap();
        let w = Arc::new(Workspace::open(&root).unwrap());
        let c = egui::Context::default();
        let mut tabs = vec![open_stamped(&w, 1, "keep.txt")];
        let original = tabs[0].model.doc.instance_id();
        let mut checks = DiskChecks::default();
        let paths = BTreeSet::from([PathBuf::from("keep.txt")]);
        tabs[0].model.doc.replace_bytes(3..3, " unsaved").unwrap();
        checks.enqueue(&w, &tabs, &paths, false);
        assert!(!drive(&mut checks, &c, &w, &mut tabs));
        assert!(tabs[0].disk_state.is_none());
        std::fs::write(&f, "external").unwrap();
        std::fs::write(root.join("added"), "").unwrap();
        checks.enqueue(&w, &tabs, &paths, false);
        assert!(!drive(&mut checks, &c, &w, &mut tabs));
        assert!(tabs[0].disk_state == Some(DiskState::Changed));
        assert_eq!(tabs[0].model.doc.to_string(), "old unsaved");
        assert!(tabs[0].save(&f, Some(&w)).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "external");
        std::fs::remove_file(&f).unwrap();
        checks.enqueue(&w, &tabs, &paths, false);
        assert!(!drive(&mut checks, &c, &w, &mut tabs));
        assert!(tabs[0].disk_state == Some(DiskState::Unavailable));
        assert_eq!(tabs[0].model.doc.instance_id(), original);
        assert_eq!(tabs[0].model.doc.to_string(), "old unsaved");
    }

    #[test]
    fn byte_identical_new_inode_is_changed_without_reading_replacement() {
        let d = tempfile::tempdir().unwrap();
        let ws = Arc::new(Workspace::open(d.path()).unwrap());
        let f = ws.root().join("same.txt");
        std::fs::write(&f, "same bytes").unwrap();
        let mut tabs = vec![open_stamped(&ws, 11, "same.txt")];
        let identity = tabs[0].file_identity;
        let instance = tabs[0].model.doc.instance_id();
        let baseline = tabs[0].saved.clone().unwrap();
        let mut checks = DiskChecks::default();
        checks.enqueue(&ws, &tabs, &BTreeSet::new(), true);
        let probe = checks.queued[&11].clone();
        let root = super::super::tree_loader::verify_held_root(&ws).unwrap();
        let cancel = AtomicBool::new(false);
        let same = inspect_probe(&ws, root, probe.clone(), &cancel).unwrap();
        assert!(same.state.is_none() && same.content_checked);
        std::fs::rename(&f, ws.root().join("previous-same")).unwrap();
        std::fs::write(&f, "same bytes").unwrap();
        assert_ne!(
            Some(ws.file_stamp("same.txt").unwrap().file_identity()),
            identity
        );
        let replacement = inspect_probe(&ws, root, probe, &cancel).unwrap();
        assert!(replacement.state == Some(DiskState::Changed));
        assert!(!replacement.content_checked);
        assert!(!drive(
            &mut checks,
            &egui::Context::default(),
            &ws,
            &mut tabs
        ));
        assert!(tabs[0].disk_state == Some(DiskState::Changed));
        assert_eq!(tabs[0].file_identity, identity);
        assert_eq!(tabs[0].model.doc.instance_id(), instance);
        assert!(Arc::ptr_eq(&baseline, tabs[0].saved.as_ref().unwrap()));
    }

    #[test]
    fn root_swap_cancels_detached_probe_and_never_reloads_dirty_or_clean_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("a"), "original").unwrap();
        let held = Arc::new(Workspace::open(&project).unwrap());
        let identity = super::super::tree_loader::verify_held_root(&held).unwrap();
        let mut tabs = vec![open_stamped(&held, 7, "a")];
        tabs[0].model.doc.replace_bytes(0..0, "dirty ").unwrap();
        let mut checks = DiskChecks::default();
        checks.enqueue(&held, &tabs, &BTreeSet::new(), true);
        let probe = checks.queued[&7].clone();
        std::fs::rename(&project, tmp.path().join("detached")).unwrap();
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("a"), "replacement").unwrap();
        assert!(matches!(
            inspect_probe(&held, identity, probe, &AtomicBool::new(false)),
            Err(ProbeAbort::RootUnavailable)
        ));
        assert!(drive(
            &mut checks,
            &egui::Context::default(),
            &held,
            &mut tabs
        ));
        assert_eq!(tabs[0].model.doc.to_string(), "dirty original");
        assert!(tabs[0].disk_state.is_none()); // root scope invalidated, not rebound
        assert!(checks.pending.is_none() && checks.queued.is_empty());
    }

    #[test]
    fn same_path_new_approved_handle_discards_queued_and_inflight_old_scope() {
        let tmp = tempfile::tempdir().unwrap();
        let first = Arc::new(Workspace::open(tmp.path()).unwrap());
        std::fs::write(first.root().join("a"), "same").unwrap();
        let later = Arc::new(Workspace::open(first.root()).unwrap());
        let mut tabs = vec![open_stamped(&first, 1, "a")];
        let mut checks = DiskChecks::default();
        checks.enqueue(&first, &tabs, &BTreeSet::new(), true);
        let probe = checks.queued[&1].clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        // Deterministic delivery of a previously verified old-scope notice.
        tx.send(DiskBatch {
            replies: vec![probe.clone().reply(Some(DiskState::Changed), true)],
            root_unavailable: false,
        })
        .unwrap();
        checks.pending = Some(Pending {
            cancel: cancel.clone(),
            receiver: rx,
            probes: vec![probe],
        });
        let old_scope = checks.scope.as_ref().unwrap().clone();
        assert!(!old_scope.matches(&later));
        assert_eq!(
            first.root_identity().unwrap(),
            later.root_identity().unwrap()
        );
        assert!(!checks.tick(&egui::Context::default(), Some(&later), &mut tabs));
        assert!(cancel.load(Ordering::Acquire));
        assert!(tabs[0].disk_state.is_none());
        assert!(checks.queued.is_empty() && checks.pending.is_none());
    }

    #[test]
    fn late_reply_cannot_mark_the_same_id_after_document_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Arc::new(Workspace::open(tmp.path()).unwrap());
        std::fs::write(ws.root().join("a"), "first").unwrap();
        let mut tabs = vec![open_stamped(&ws, 30, "a")];
        let mut checks = DiskChecks::default();
        checks.enqueue(&ws, &tabs, &BTreeSet::new(), true);
        let probe = checks.queued.remove(&30).unwrap();
        let old_instance = tabs[0].model.doc.instance_id();
        // Explicit reload (same stable working-copy ID, same path and inode,
        // but newly loaded Document and saved baseline) invalidates reply.
        std::fs::write(ws.root().join("a"), "second").unwrap();
        tabs[0] = open_stamped(&ws, 30, "a");
        assert_ne!(tabs[0].model.doc.instance_id(), old_instance);
        let (tx, rx) = mpsc::sync_channel(1);
        assert!(tx
            .send(DiskBatch {
                replies: vec![probe.clone().reply(Some(DiskState::Changed), true)],
                root_unavailable: false,
            })
            .is_ok());
        checks.pending = Some(Pending {
            cancel: Arc::new(AtomicBool::new(false)),
            receiver: rx,
            probes: vec![probe],
        });
        assert!(!checks.tick(&egui::Context::default(), Some(&ws), &mut tabs));
        assert!(tabs[0].disk_state.is_none());
        assert_eq!(tabs[0].model.doc.to_string(), "second");
    }

    #[test]
    fn four_probe_batches_keep_remainder_and_directory_hints_are_deduplicated() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = Arc::new(Workspace::open(tmp.path()).unwrap());
        let mut tabs = Vec::new();
        for i in 0..11 {
            let file = format!("file{i}");
            std::fs::write(ws.root().join(&file), "before").unwrap();
            tabs.push(open_stamped(&ws, i + 1, &file));
            std::fs::write(ws.root().join(&file), "after").unwrap();
        }
        let c = egui::Context::default();
        let mut checks = DiskChecks::default();
        checks.enqueue(&ws, &tabs, &BTreeSet::new(), true);
        assert_eq!(checks.queued.len(), 11);
        assert!(!checks.tick(&c, Some(&ws), &mut tabs));
        assert_eq!(
            checks.pending.as_ref().unwrap().probes.len(),
            MAX_PROBES_PER_BATCH
        );
        assert_eq!(checks.queued.len(), 11 - MAX_PROBES_PER_BATCH);
        assert!(!drive(&mut checks, &c, &ws, &mut tabs));
        assert!(tabs.iter().all(
            |t| t.disk_state == Some(DiskState::Changed) && t.model.doc.to_string() == "before"
        ));
        let tree = BTreeMap::from([
            (PathBuf::new(), vec![]),
            (PathBuf::from("src"), vec![]),
            (PathBuf::from("src/nested"), vec![]),
            (PathBuf::from("unrelated"), vec![]),
        ]);
        let paths = BTreeSet::from([
            PathBuf::from("src"),
            PathBuf::from("src/a"),
            PathBuf::from("src/nested"),
            PathBuf::from("src/nested/b"),
            PathBuf::from("unexpanded/ghost"),
            PathBuf::from("../outside"),
        ]);
        let hints = changed_expanded_dirs(&tree, &paths);
        assert_eq!(
            hints,
            BTreeSet::from([PathBuf::new(), "src".into(), "src/nested".into()])
        );
        assert!(tree.values().all(Vec::is_empty));
    }

    #[test]
    fn explicit_ordinary_reload_refuses_a_replaced_root() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let file = project.join("a.rs");
        std::fs::write(&file, "original").unwrap();
        let c = egui::Context::default();
        let mut app = super::super::App::new(&c, Some(project.clone()));
        app.open(file.clone());
        let instance = app.tabs[0].model.doc.instance_id();
        app.tabs[0].disk_state = Some(DiskState::Changed);
        std::fs::rename(&project, tmp.path().join("old-project")).unwrap();
        std::fs::create_dir(&project).unwrap();
        std::fs::write(&file, "replacement").unwrap();
        app.reload_external(0);
        assert_eq!(app.tabs[0].model.doc.instance_id(), instance);
        assert_eq!(app.tabs[0].model.doc.to_string(), "original");
        assert!(app.tree_scope_lost);
        assert!(app.status.contains("Reload refused"));
    }
}
