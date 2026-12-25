//! Bounded single-root Explorer listing over the exact selected Workspace.
//! Only explicitly expanded directories and their refresh requests are ever
//! listed. One serialized worker, one in-flight listing, bounded pending and
//! cache budgets; no filesystem operations or per-list sorting on UI paint.
//!
//! Source intent (pinned Code-OSS 37fc5ba5256bac94e4b5be1c9a0d8c2d7d1e9d6d):
//! src/vs/workbench/contrib/files/browser/views/explorerView.ts and
//! src/vs/base/browser/ui/tree/asyncDataTree.ts: asynchronous expansion,
//! invalidate a collapsed input, refresh only current expanded resources.
//! Microsoft Corporation, MIT; docs/parity/CODE-OSS-LICENSE.txt.
//!
//! Root capability is the original Workspace's held directory descriptor.
//! Strict no-follow root/subdirectory metadata checks run before and after
//! its bounded listing. They catch ordinary replacement, while neither a
//! returned snapshot nor pathname checks can promise an immutable live FS.
use eframe::egui;
use fe_files::{ExplorerEntry, ExplorerSort};
use fe_scm_write::RootIdentity;
use fe_workspace::{Entry, Workspace};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
        Arc, Weak,
    },
};

/// Root + all non-root directories fit the existing selected-root watcher.
const MAX_EXPANDED: usize = fe_watch::MAX_DIRECTORIES + 1;
const MAX_DEPTH: usize = 32;
const MAX_PATH_BYTES: usize = 4096;
const MAX_LIST_ENTRIES: usize = 8192;
const MAX_CACHED_ENTRIES: usize = 32_768;
/// In addition to the count budget, cap retained resource-name storage.
const MAX_CACHED_PATH_BYTES: usize = 16 * 1024 * 1024;

fn protected(path: &Path) -> bool {
    path.components().any(|c| {
        matches!(c, Component::Normal(name) if matches!(
            name.to_string_lossy().to_ascii_lowercase().as_str(),
            ".git" | ".hg" | ".svn"
        ))
    })
}

fn bounded_relative(path: &Path) -> bool {
    path.as_os_str().len() <= MAX_PATH_BYTES
        && path.components().count() <= MAX_DEPTH + 1
        && path.components().all(|p| matches!(p, Component::Normal(_)))
        && !protected(path)
}

fn directory_target(path: &Path) -> bool {
    bounded_relative(path)
        && path.components().count() <= MAX_DEPTH
        && !path.components().any(|c| {
            matches!(c, Component::Normal(name) if matches!(
                name.to_string_lossy().to_ascii_lowercase().as_str(),
                "node_modules" | "target" | ".venv" | "__pycache__" | ".next"
            ))
        })
}

#[derive(Clone)]
struct Scope {
    root: Weak<Workspace>,
    identity: RootIdentity,
    generation: u64,
}

impl Scope {
    fn is_current(&self, root: &Arc<Workspace>) -> bool {
        self.root.as_ptr() == Arc::as_ptr(root)
            && root
                .root_identity()
                .is_ok_and(|(device, inode)| self.identity == RootIdentity { device, inode })
    }
}

#[derive(Clone, Copy)]
struct Cached {
    identity: RootIdentity,
    entries: usize,
    bytes: usize,
}

struct Directory {
    ticket: u64,
    sort: ExplorerSort,
    queued: bool,
    cache: Option<Cached>,
}

struct Flight {
    generation: u64,
    path: PathBuf,
    ticket: u64,
    cancelled: Arc<AtomicBool>,
}

struct Job {
    scope: Scope,
    path: PathBuf,
    ticket: u64,
    sort: ExplorerSort,
    expected_directory: Option<RootIdentity>,
    cancelled: Arc<AtomicBool>,
    repaint: egui::Context,
}

struct Listed {
    identity: RootIdentity,
    rows: Vec<Entry>,
    sort: ExplorerSort,
    bytes: usize,
}

enum LoadError {
    Cancelled,
    RootUnavailable,
    Directory(String),
}

impl LoadError {
    fn message(self) -> String {
        match self {
            Self::Cancelled => "Explorer listing was superseded.".into(),
            Self::RootUnavailable => {
                "Workspace directory changed or is unavailable. Select it again.".into()
            }
            Self::Directory(message) => message,
        }
    }
}

struct Reply {
    generation: u64,
    path: PathBuf,
    ticket: u64,
    result: Result<Listed, LoadError>,
}

/// Shared background metadata guard for ordinary selected-root readers.
/// The expected identity comes only from the already-held descriptor;
/// never re-authorize a changed display pathname.
pub(crate) fn verify_held_root(root: &Workspace) -> Result<RootIdentity, String> {
    let (device, inode) = root
        .root_identity()
        .map_err(|e| format!("Workspace identity: {e}"))?;
    let expected = RootIdentity { device, inode };
    expected.verify(root.root()).map_err(|_| {
        "Workspace directory changed or is unavailable. Select it again.".to_owned()
    })?;
    Ok(expected)
}

fn directory_identity(
    root: &Workspace,
    path: &Path,
    root_id: RootIdentity,
) -> Result<RootIdentity, LoadError> {
    if verify_held_root(root).ok() != Some(root_id) {
        return Err(LoadError::RootUnavailable);
    }
    if path.as_os_str().is_empty() {
        Ok(root_id)
    } else {
        // Metadata-only no-follow walk. Actual enumeration always uses the
        // held Workspace descriptor, never this absolute pathname.
        RootIdentity::capture(&root.root().join(path)).map_err(|_| {
            if root_id.verify(root.root()).is_err() {
                LoadError::RootUnavailable
            } else {
                LoadError::Directory(
                    "Directory is unavailable or no longer an ordinary folder. Refresh Explorer."
                        .into(),
                )
            }
        })
    }
}

fn checked_list(job: &Job) -> Result<Listed, LoadError> {
    let check_cancel = || {
        if job.cancelled.load(Ordering::Acquire) {
            Err(LoadError::Cancelled)
        } else {
            Ok(())
        }
    };
    check_cancel()?;
    if !directory_target(&job.path) {
        return Err(LoadError::Directory(
            "Choose a bounded ordinary folder inside the workspace.".into(),
        ));
    }
    let root = job.scope.root.upgrade().ok_or(LoadError::RootUnavailable)?;
    if !job.scope.is_current(&root) {
        return Err(LoadError::RootUnavailable);
    }
    let before = directory_identity(&root, &job.path, job.scope.identity)?;
    if job.expected_directory.is_some_and(|old| old != before) {
        return Err(LoadError::Directory(
            "Directory identity changed; collapse and reopen it.".into(),
        ));
    }
    check_cancel()?;
    // Existing backend opens every component no-follow, excludes links /
    // generated/VCS directories, and rejects >8192 physical dir entries.
    let mut rows = root.list_dir(&job.path).map_err(|e| {
        if job.scope.identity.verify(root.root()).is_err() {
            LoadError::RootUnavailable
        } else {
            LoadError::Directory(format!("Explorer: {e}"))
        }
    })?;
    check_cancel()?;
    if rows.len() > MAX_LIST_ENTRIES {
        return Err(LoadError::Directory(
            "Directory exceeds the 8192-entry navigation limit.".into(),
        ));
    }
    // Also suppress conservative VCS spelling aliases. Keep .vscode and
    // ordinary configuration folders visible; do not fail the entire list
    // because a hidden metadata sibling happens to use an unusual spelling.
    rows.retain(|row| !protected(&row.path));
    let mut bytes = 0usize;
    for row in &rows {
        if row.path.parent() != Some(job.path.as_path()) || !bounded_relative(&row.path) {
            return Err(LoadError::Directory(
                "Directory returned an invalid or oversized resource path.".into(),
            ));
        }
        bytes = bytes.saturating_add(row.path.as_os_str().len());
        if bytes > MAX_CACHED_PATH_BYTES {
            return Err(LoadError::Directory(
                "Directory resource-name budget exceeded.".into(),
            ));
        }
    }
    // Actual configured ordering is also done off the native UI thread.
    rows.sort_by(|a, b| {
        job.sort.compare(
            ExplorerEntry::new(a.path.file_name().unwrap_or_default(), a.is_dir),
            ExplorerEntry::new(b.path.file_name().unwrap_or_default(), b.is_dir),
        )
    });
    check_cancel()?;
    let after = directory_identity(&root, &job.path, job.scope.identity)?;
    if before != after {
        return Err(LoadError::Directory(
            "Directory identity changed while listing; collapse and reopen it.".into(),
        ));
    }
    check_cancel()?;
    Ok(Listed {
        identity: after,
        rows,
        sort: job.sort,
        bytes,
    })
}

struct Worker {
    send: SyncSender<Job>,
    replies: Receiver<Reply>,
}

impl Worker {
    fn start() -> std::io::Result<Self> {
        // UI owns the small coalescing queue; worker gets one in-flight job.
        let (send, jobs) = mpsc::sync_channel::<Job>(1);
        let (result, replies) = mpsc::channel();
        std::thread::Builder::new()
            .name("fe-explorer-list".into())
            .spawn(move || {
                while let Ok(job) = jobs.recv() {
                    let result_value = checked_list(&job);
                    // Always complete a cancelled job too; the next selected
                    // workspace can submit its own pending request immediately.
                    if result
                        .send(Reply {
                            generation: job.scope.generation,
                            path: job.path,
                            ticket: job.ticket,
                            result: result_value,
                        })
                        .is_err()
                    {
                        break;
                    }
                    job.repaint.request_repaint();
                }
            })?;
        Ok(Self { send, replies })
    }
}

/// Accepted updates only. Caller owns the actual rendered tree map.
/// On Listed also remove each discarded prefix from its cached map.
/// Failed removes the listed prefix and descendants (empty path = all rows).
pub(crate) enum TreeUpdate {
    Listed {
        path: PathBuf,
        rows: Vec<Entry>,
        sort: ExplorerSort,
        discarded: Vec<PathBuf>,
    },
    Failed {
        path: PathBuf,
        message: String,
        root_unavailable: bool,
    },
    ScopeChanged,
}

/// Never clone the actual row cache. Retain only its bounded accounting and
/// request identities; the existing App.tree remains the sole row owner.
#[derive(Default)]
pub(crate) struct TreeLoader {
    scope: Option<Scope>,
    generation: u64,
    next_ticket: u64,
    directories: BTreeMap<PathBuf, Directory>,
    queue: VecDeque<PathBuf>,
    worker: Option<Worker>,
    flight: Option<Flight>,
    unavailable: bool,
}

impl Drop for TreeLoader {
    fn drop(&mut self) {
        self.clear_requests();
    }
}

impl TreeLoader {
    fn clear_requests(&mut self) {
        if let Some(flight) = &self.flight {
            flight.cancelled.store(true, Ordering::Release);
        }
        self.directories.clear();
        self.queue.clear();
        self.scope = None;
        // Flight remains until its actual completion; never start a
        // second worker to bypass a slow old bounded listing.
    }

    fn ticket(&mut self) -> Result<u64, String> {
        self.next_ticket = self
            .next_ticket
            .checked_add(1)
            .ok_or_else(|| "Explorer request identity exhausted.".to_owned())?;
        Ok(self.next_ticket)
    }

    /// Explicit refresh or selected-root change. Cancels all previous
    /// expansion tokens, binds the original descriptor, queues only root.
    pub(crate) fn reset(
        &mut self,
        c: &egui::Context,
        root: Option<&Arc<Workspace>>,
        sort: ExplorerSort,
    ) -> Result<(), String> {
        self.clear_requests();
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or_else(|| "Explorer workspace identity exhausted.".to_owned())?;
        self.unavailable = false;
        if let Some(root) = root {
            let (device, inode) = root
                .root_identity()
                .map_err(|e| format!("Explorer root identity: {e}"))?;
            self.scope = Some(Scope {
                root: Arc::downgrade(root),
                identity: RootIdentity { device, inode },
                generation: self.generation,
            });
            self.expand(c, root, PathBuf::new(), sort)?;
        }
        Ok(())
    }

    fn require_scope(&self, root: &Arc<Workspace>) -> Result<(), String> {
        self.scope
            .as_ref()
            .filter(|scope| scope.is_current(root))
            .map(|_| ())
            .ok_or_else(|| "Explorer workspace selection changed; refresh it.".to_owned())
    }

    pub(crate) fn is_expanded(&self, path: &Path) -> bool {
        self.directories.contains_key(path)
    }

    pub(crate) fn is_pending(&self, path: &Path) -> bool {
        self.directories.get(path).is_some_and(|state| {
            state.queued
                || self.flight.as_ref().is_some_and(|flight| {
                    flight.path == path
                        && flight.ticket == state.ticket
                        && self
                            .scope
                            .as_ref()
                            .is_some_and(|s| s.generation == flight.generation)
                })
        })
    }

    /// Explicit user expansion only. Caller may also open the precise
    /// ancestors of an explicitly created/renamed file, never recurse.
    pub(crate) fn expand(
        &mut self,
        c: &egui::Context,
        root: &Arc<Workspace>,
        path: PathBuf,
        sort: ExplorerSort,
    ) -> Result<bool, String> {
        self.require_scope(root)?;
        if !directory_target(&path) {
            return Err("Choose a bounded ordinary folder inside the workspace.".into());
        }
        if self.directories.contains_key(&path) {
            return Ok(false);
        }
        if self.directories.len() >= MAX_EXPANDED {
            return Err(format!(
                "Explorer limit: collapse a folder before opening more than {} directories.",
                MAX_EXPANDED - 1
            ));
        }
        let ticket = self.ticket()?;
        self.directories.insert(
            path.clone(),
            Directory {
                ticket,
                sort,
                queued: true,
                cache: None,
            },
        );
        self.queue.push_back(path.clone());
        if let Err(message) = self.pump(c) {
            self.collapse(&path);
            return Err(message);
        }
        Ok(true)
    }

    /// Refresh only already-expanded directories. Repeated queued hints
    /// coalesce; a hint during an actual listing invalidates its old token.
    pub(crate) fn refresh_path(
        &mut self,
        c: &egui::Context,
        root: &Arc<Workspace>,
        path: &Path,
        sort: ExplorerSort,
    ) -> Result<bool, String> {
        self.require_scope(root)?;
        let Some(state) = self.directories.get_mut(path) else {
            return Ok(false);
        };
        if state.queued {
            state.sort = sort;
            return Ok(false);
        }
        let ticket = self.ticket()?;
        if let Some(flight) = &self.flight {
            if flight.path == path {
                flight.cancelled.store(true, Ordering::Release);
            }
        }
        let state = self.directories.get_mut(path).expect("still selected");
        state.ticket = ticket;
        state.sort = sort;
        state.queued = true;
        self.queue.push_back(path.to_owned());
        self.pump(c)?;
        Ok(true)
    }

    /// Closing a branch invalidates every descendant request and accounting
    /// entry, including unloaded children. Caller removes same tree prefix.
    /// Keep the root list (including a pending root read); discard all descendant
    /// tickets, even those still queued and not yet visible in the row cache.
    pub(crate) fn collapse_children(&mut self) {
        if let Some(flight) = &self.flight {
            if !flight.path.as_os_str().is_empty() {
                flight.cancelled.store(true, Ordering::Release);
            }
        }
        self.directories.retain(|key,_| key.as_os_str().is_empty());
        self.queue.retain(|key| key.as_os_str().is_empty());
    }

    pub(crate) fn collapse(&mut self, path: &Path) -> bool {
        if let Some(flight) = &self.flight {
            if flight.path.starts_with(path) {
                flight.cancelled.store(true, Ordering::Release);
            }
        }
        let before = self.directories.len();
        self.directories.retain(|key, _| !key.starts_with(path));
        self.queue.retain(|key| !key.starts_with(path));
        before != self.directories.len()
    }

    fn pump(&mut self, c: &egui::Context) -> Result<(), String> {
        if self.flight.is_some() || self.queue.is_empty() {
            return Ok(());
        }
        let Some(scope) = self.scope.clone() else {
            return Ok(());
        };
        if self.unavailable {
            return Err("Explorer listing worker is unavailable. Refresh Explorer.".into());
        }
        if self.worker.is_none() {
            match Worker::start() {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => {
                    self.unavailable = true;
                    return Err(format!("Could not start Explorer listing worker: {e}"));
                }
            }
        }
        while let Some(path) = self.queue.pop_front() {
            let Some(directory) = self.directories.get_mut(&path) else {
                continue;
            };
            if !directory.queued {
                continue;
            }
            let ticket = directory.ticket;
            let cancelled = Arc::new(AtomicBool::new(false));
            let job = Job {
                scope: scope.clone(),
                path: path.clone(),
                ticket,
                sort: directory.sort,
                expected_directory: directory.cache.map(|cache| cache.identity),
                cancelled: cancelled.clone(),
                repaint: c.clone(),
            };
            match self.worker.as_ref().expect("started").send.try_send(job) {
                Ok(()) => {
                    directory.queued = false;
                    self.flight = Some(Flight {
                        generation: scope.generation,
                        path,
                        ticket,
                        cancelled,
                    });
                    return Ok(());
                }
                Err(TrySendError::Full(_)) => {
                    // Should not occur with one in-flight ticket; defer
                    // without blocking or spinning the UI.
                    self.queue.push_front(path);
                    c.request_repaint_after(std::time::Duration::from_millis(40));
                    return Ok(());
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.worker = None;
                    self.unavailable = true;
                    return Err("Explorer listing worker stopped. Refresh Explorer.".into());
                }
            }
        }
        Ok(())
    }

    fn prune_missing_children(&mut self, path: &Path, rows: &[Entry]) -> Vec<PathBuf> {
        let directories: BTreeSet<_> = rows
            .iter()
            .filter(|row| row.is_dir)
            .map(|row| row.path.as_path())
            .collect();
        let mut discard = BTreeSet::new();
        for existing in self.directories.keys() {
            let Ok(relative) = existing.strip_prefix(path) else {
                continue;
            };
            let Some(Component::Normal(child)) = relative.components().next() else {
                continue;
            };
            let child = path.join(child);
            if !directories.contains(child.as_path()) {
                discard.insert(child);
            }
        }
        for child in &discard {
            self.collapse(child);
        }
        discard.into_iter().collect()
    }

    fn accept(&mut self, reply: Reply) -> Option<TreeUpdate> {
        // The exact selected scope and latest per-path request must both
        // match. A collapsed, refreshed or replaced view has no authority
        // to publish its older listing even if the same display path exists.
        let scope = self.scope.as_ref()?;
        if reply.generation != scope.generation
            || self.directories.get(&reply.path)?.ticket != reply.ticket
        {
            return None;
        }
        match reply.result {
            Ok(listed) => {
                let discarded = self.prune_missing_children(&reply.path, &listed.rows);
                let (entries, bytes) = self
                    .directories
                    .iter()
                    .filter(|(k, _)| *k != &reply.path)
                    .filter_map(|(_, state)| state.cache)
                    .fold((0usize, 0usize), |(n, b), cached| {
                        (
                            n.saturating_add(cached.entries),
                            b.saturating_add(cached.bytes),
                        )
                    });
                if entries.saturating_add(listed.rows.len()) > MAX_CACHED_ENTRIES
                    || bytes.saturating_add(listed.bytes) > MAX_CACHED_PATH_BYTES
                {
                    self.collapse(&reply.path);
                    return Some(TreeUpdate::Failed{
                        path:reply.path,
                        message:"Explorer cache limit: collapse other folders before expanding this directory.".into(),
                        root_unavailable:false,
                    });
                }
                self.directories.get_mut(&reply.path)?.cache = Some(Cached {
                    identity: listed.identity,
                    entries: listed.rows.len(),
                    bytes: listed.bytes,
                });
                Some(TreeUpdate::Listed {
                    path: reply.path,
                    rows: listed.rows,
                    sort: listed.sort,
                    discarded,
                })
            }
            Err(LoadError::Cancelled) => None,
            Err(error) => {
                let root_unavailable = matches!(error, LoadError::RootUnavailable);
                let path = if root_unavailable {
                    self.clear_requests();
                    PathBuf::new()
                } else {
                    self.collapse(&reply.path);
                    reply.path
                };
                Some(TreeUpdate::Failed {
                    path,
                    message: error.message(),
                    root_unavailable,
                })
            }
        }
    }

    /// One nonblocking native-frame poll; current held root supplied even
    /// if external code changed it without resetting first. Old approvals
    /// and stale request identities cannot publish a result.
    pub(crate) fn poll(
        &mut self,
        c: &egui::Context,
        root: Option<&Arc<Workspace>>,
    ) -> Option<TreeUpdate> {
        let scope_changed = self
            .scope
            .as_ref()
            .is_some_and(|scope| root.is_none_or(|r| !scope.is_current(r)));
        if scope_changed {
            self.clear_requests();
        }
        let result = self.worker.as_ref().map(|worker| worker.replies.try_recv());
        let mut update = if scope_changed {
            Some(TreeUpdate::ScopeChanged)
        } else {
            None
        };
        match result {
            Some(Ok(reply)) => {
                let matching = self.flight.as_ref().is_some_and(|flight| {
                    flight.generation == reply.generation
                        && flight.path == reply.path
                        && flight.ticket == reply.ticket
                });
                if matching {
                    self.flight = None;
                    if update.is_none() {
                        update = self.accept(reply);
                    }
                }
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.worker = None;
                self.flight = None;
                self.unavailable = true;
                self.clear_requests();
                update = Some(TreeUpdate::Failed {
                    path: PathBuf::new(),
                    message: "Explorer listing worker stopped. Refresh Explorer.".into(),
                    root_unavailable: false,
                });
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
        if let Err(message) = self.pump(c) {
            self.clear_requests();
            // Clear the workbench cache rather than leave failed pending rows
            // marked expanded. Explicit Refresh can try the worker again.
            update = Some(TreeUpdate::Failed {
                path: PathBuf::new(),
                message,
                root_unavailable: false,
            });
        }
        update
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{Duration, Instant},
    };

    fn owner(path: &Path) -> Arc<Workspace> {
        Arc::new(Workspace::open(path).unwrap())
    }

    fn wait(loader: &mut TreeLoader, c: &egui::Context, root: &Arc<Workspace>) -> TreeUpdate {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(update) = loader.poll(c, Some(root)) {
                return update;
            }
            assert!(Instant::now() < deadline, "Explorer worker timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn listed(update: TreeUpdate) -> (PathBuf, Vec<Entry>, ExplorerSort, Vec<PathBuf>) {
        match update {
            TreeUpdate::Listed {
                path,
                rows,
                sort,
                discarded,
            } => (path, rows, sort, discarded),
            TreeUpdate::Failed { message, .. } => panic!("expected listing, got {message}"),
            TreeUpdate::ScopeChanged => panic!("unexpected scope change"),
        }
    }

    fn names(rows: &[Entry]) -> Vec<String> {
        rows.iter()
            .map(|row| row.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    #[cfg(unix)]
    fn actual_scoped_listing_nofollow_configuration_visible_and_native_sort() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("root");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(root.join(".vscode")).unwrap();
        fs::create_dir_all(root.join("ordinary")).unwrap();
        fs::create_dir_all(root.join("node_modules")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("not-approved.txt"), "synthetic outside text").unwrap();
        symlink(&outside, root.join("linked")).unwrap();
        fs::write(root.join("thing10.rs"), "").unwrap();
        fs::write(root.join("thing2.rs"), "").unwrap();
        fs::write(root.join("é.txt"), "").unwrap();
        fs::write(root.join(".vscode/settings.json"), "{}").unwrap();
        let ws = owner(&root);
        let c = egui::Context::default();
        let mut loader = TreeLoader::default();
        let sort = ExplorerSort {
            order: fe_files::SortOrder::FilesFirst,
            ..Default::default()
        };
        loader.reset(&c, Some(&ws), sort).unwrap();
        // Request returns synchronously before any UI row publication.
        assert!(loader.is_expanded(Path::new("")));
        assert!(loader.is_pending(Path::new("")));
        let (path, rows, actual_sort, _) = listed(wait(&mut loader, &c, &ws));
        assert!(path.as_os_str().is_empty());
        assert_eq!(actual_sort, sort);
        let got = names(&rows);
        let pos = |name: &str| got.iter().position(|n| n == name).unwrap();
        assert!(pos("thing2.rs") < pos("thing10.rs"));
        assert!(pos("thing10.rs") < pos("ordinary"));
        assert!(got.contains(&".vscode".to_owned()) && got.contains(&"é.txt".to_owned()));
        assert!(!got.iter().any(|x| matches!(
            x.as_str(),
            ".git" | "node_modules" | "linked" | "not-approved.txt"
        )));
        assert!(!loader.is_pending(Path::new("")));
        // No implicitly opened configuration or ordinary subfolders.
        assert!(!loader.is_expanded(Path::new(".vscode")));
        assert!(loader.expand(&c, &ws, ".vscode".into(), sort).unwrap());
        let (sub, rows, _, _) = listed(wait(&mut loader, &c, &ws));
        assert_eq!(sub, Path::new(".vscode"));
        assert_eq!(names(&rows), ["settings.json"]);
        for invalid in ["../outside", "/tmp/not-requested", ".git", "node_modules"] {
            assert!(loader.expand(&c, &ws, invalid.into(), sort).is_err());
        }
        // Even an explicit attempted symlink expansion never follows it.
        assert!(loader.expand(&c, &ws, "linked".into(), sort).unwrap());
        match wait(&mut loader, &c, &ws) {
            TreeUpdate::Failed {
                path,
                root_unavailable: false,
                ..
            } => assert_eq!(path, Path::new("linked")),
            _ => panic!("linked directory must not produce a listing"),
        }
        assert!(!loader.is_expanded(Path::new("linked")));
        assert!(loader.is_expanded(Path::new("")));
    }

    #[test]
    fn collapse_all_preserves_root_and_drops_inflight_and_queued_child_reads() {
        let tmp=tempfile::tempdir().unwrap();
        for d in ["one","two"] {fs::create_dir(tmp.path().join(d)).unwrap();}
        let ws=owner(tmp.path());
        let c=egui::Context::default();
        let mut loader=TreeLoader::default();
        let sort=ExplorerSort::default();
        loader.reset(&c,Some(&ws),sort).unwrap();
        loader.collapse_children();
        let (path,rows,..)=listed(wait(&mut loader,&c,&ws));
        assert!(path.as_os_str().is_empty());
        assert_eq!(rows.len(),2);
        for d in ["one","two"] {loader.expand(&c,&ws,d.into(),sort).unwrap();}
        assert!(loader.flight.is_some());
        assert!(!loader.queue.is_empty());
        loader.collapse_children();
        assert!(loader.queue.is_empty());
        assert_eq!(loader.directories.len(),1);
        assert!(loader.is_expanded(Path::new("")));
        assert!(!loader.is_expanded(Path::new("one")));
        // The pending old reply cannot repopulate or publish a child.
        let until=Instant::now()+Duration::from_secs(5);
        while loader.flight.is_some() {
            assert!(loader.poll(&c,Some(&ws)).is_none());
            assert!(Instant::now()<until);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn rapid_collapse_and_reopen_drop_old_token_and_pending_descendants() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("branch/child")).unwrap();
        fs::write(tmp.path().join("branch/old.txt"), "").unwrap();
        fs::write(tmp.path().join("branch/child/nested.txt"), "").unwrap();
        let ws = owner(tmp.path());
        let c = egui::Context::default();
        let mut loader = TreeLoader::default();
        let sort = ExplorerSort::default();
        loader.reset(&c, Some(&ws), sort).unwrap();
        listed(wait(&mut loader, &c, &ws));
        loader.expand(&c, &ws, "branch".into(), sort).unwrap();
        loader.expand(&c, &ws, "branch/child".into(), sort).unwrap();
        let old = loader.directories[Path::new("branch")].ticket;
        assert!(loader.collapse(Path::new("branch")));
        assert!(!loader.is_expanded(Path::new("branch/child")));
        assert!(!loader.is_pending(Path::new("branch")));
        fs::remove_file(tmp.path().join("branch/old.txt")).unwrap();
        fs::write(tmp.path().join("branch/new.txt"), "").unwrap();
        loader.expand(&c, &ws, "branch".into(), sort).unwrap();
        assert_ne!(old, loader.directories[Path::new("branch")].ticket);
        let (path, rows, _, _) = listed(wait(&mut loader, &c, &ws));
        assert_eq!(path, Path::new("branch"));
        let got = names(&rows);
        assert!(got.contains(&"new.txt".into()));
        assert!(!got.contains(&"old.txt".into()));
        assert!(!loader.is_expanded(Path::new("branch/child")));
        assert!(loader.poll(&c, Some(&ws)).is_none());
    }

    #[test]
    fn watch_hints_coalesce_and_parent_refresh_prunes_removed_cached_descendants() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("branch/child")).unwrap();
        fs::write(tmp.path().join("branch/child/x.txt"), "").unwrap();
        let ws = owner(tmp.path());
        let c = egui::Context::default();
        let mut loader = TreeLoader::default();
        let sort = ExplorerSort::default();
        loader.reset(&c, Some(&ws), sort).unwrap();
        listed(wait(&mut loader, &c, &ws));
        loader.expand(&c, &ws, "branch".into(), sort).unwrap();
        listed(wait(&mut loader, &c, &ws));
        loader.expand(&c, &ws, "branch/child".into(), sort).unwrap();
        listed(wait(&mut loader, &c, &ws));
        let branch = Path::new("branch");
        assert!(loader.refresh_path(&c, &ws, branch, sort).unwrap());
        assert!(loader.refresh_path(&c, &ws, branch, sort).unwrap()); // newest replaces running
        let latest = loader.directories[branch].ticket;
        let reversed = ExplorerSort {
            reverse: true,
            ..sort
        };
        for _ in 0..50 {
            assert!(!loader.refresh_path(&c, &ws, branch, reversed).unwrap());
        }
        assert_eq!(loader.directories[branch].ticket, latest);
        assert_eq!(loader.queue.len(), 1);
        fs::rename(
            tmp.path().join("branch/child"),
            tmp.path().join("child-moved"),
        )
        .unwrap();
        fs::write(tmp.path().join("branch/new.txt"), "").unwrap();
        let (path, rows, actual_sort, discarded) = listed(wait(&mut loader, &c, &ws));
        assert_eq!(path, branch);
        assert_eq!(actual_sort, reversed);
        assert_eq!(names(&rows), ["new.txt"]);
        assert_eq!(discarded, [PathBuf::from("branch/child")]);
        assert!(!loader.is_expanded(Path::new("branch/child")));
        assert!(!loader
            .refresh_path(&c, &ws, Path::new("branch/child"), sort)
            .unwrap());
    }

    #[test]
    fn old_root_completion_never_delivers_after_selected_scope_switch() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("a-only"), "").unwrap();
        fs::write(b.join("b-only"), "").unwrap();
        let wa = owner(&a);
        let wb = owner(&b);
        let c = egui::Context::default();
        let mut loader = TreeLoader::default();
        let sort = ExplorerSort::default();
        loader.reset(&c, Some(&wa), sort).unwrap();
        let old_generation = loader.generation;
        // Drop old scope before the UI consumes even a completed result.
        loader.reset(&c, Some(&wb), sort).unwrap();
        assert_ne!(old_generation, loader.generation);
        let (path, rows, _, _) = listed(wait(&mut loader, &c, &wb));
        assert!(path.as_os_str().is_empty());
        assert_eq!(names(&rows), ["b-only"]);
        assert!(loader.expand(&c, &wa, "forbidden".into(), sort).is_err());
        // Reapproval at SAME path with a distinct Arc must also invalidate.
        let again = owner(&b);
        assert!(matches!(
            loader.poll(&c, Some(&again)),
            Some(TreeUpdate::ScopeChanged)
        ));
        assert!(!loader.is_expanded(Path::new("")));
        loader.reset(&c, Some(&again), sort).unwrap();
        assert_eq!(names(&listed(wait(&mut loader, &c, &again)).1), ["b-only"]);
    }

    #[test]
    fn replaced_directory_and_replaced_root_refuse_automatic_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("root");
        fs::create_dir_all(path.join("branch")).unwrap();
        fs::write(path.join("branch/old.txt"), "").unwrap();
        let old = owner(&path);
        let c = egui::Context::default();
        let mut loader = TreeLoader::default();
        let sort = ExplorerSort::default();
        loader.reset(&c, Some(&old), sort).unwrap();
        listed(wait(&mut loader, &c, &old));
        loader.expand(&c, &old, "branch".into(), sort).unwrap();
        assert_eq!(names(&listed(wait(&mut loader, &c, &old)).1), ["old.txt"]);
        fs::rename(path.join("branch"), path.join("held-branch")).unwrap();
        fs::create_dir(path.join("branch")).unwrap();
        fs::write(path.join("branch/new.txt"), "").unwrap();
        loader
            .refresh_path(&c, &old, Path::new("branch"), sort)
            .unwrap();
        match wait(&mut loader, &c, &old) {
            TreeUpdate::Failed {
                path,
                root_unavailable: false,
                ..
            } => assert_eq!(path, Path::new("branch")),
            _ => panic!("replaced directory refreshed old expansion"),
        }
        assert!(!loader.is_expanded(Path::new("branch")));
        // Explicit reopening under the still-approved root is a new intent.
        loader.expand(&c, &old, "branch".into(), sort).unwrap();
        assert_eq!(names(&listed(wait(&mut loader, &c, &old)).1), ["new.txt"]);
        fs::rename(&path, tmp.path().join("held-root")).unwrap();
        fs::create_dir(&path).unwrap();
        fs::write(path.join("replacement-only"), "").unwrap();
        loader.refresh_path(&c, &old, Path::new(""), sort).unwrap();
        assert!(matches!(
            wait(&mut loader, &c, &old),
            TreeUpdate::Failed {
                root_unavailable: true,
                ..
            }
        ));
        assert!(!loader.is_expanded(Path::new("")));
        // Only explicit new root selection authorizes replacement listing.
        let replacement = owner(&path);
        loader.reset(&c, Some(&replacement), sort).unwrap();
        assert_eq!(
            names(&listed(wait(&mut loader, &c, &replacement)).1),
            ["replacement-only"]
        );
    }

    #[test]
    fn actual_oversized_directory_refuses_partial_rows() {
        let tmp = tempfile::tempdir().unwrap();
        for n in 0..=MAX_LIST_ENTRIES {
            fs::write(tmp.path().join(format!("f{n:05}")), "").unwrap();
        }
        let ws = owner(tmp.path());
        let c = egui::Context::default();
        let mut loader = TreeLoader::default();
        loader
            .reset(&c, Some(&ws), ExplorerSort::default())
            .unwrap();
        match wait(&mut loader, &c, &ws) {
            TreeUpdate::Failed {
                path,
                message,
                root_unavailable: false,
            } => {
                assert!(path.as_os_str().is_empty());
                assert!(message.contains("8192"));
            }
            _ => panic!("oversized directory published a partial listing"),
        }
        assert!(!loader.is_expanded(Path::new("")));
    }

    #[test]
    fn aggregate_cache_and_pending_queue_limits_are_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let ws = owner(tmp.path());
        let c = egui::Context::default();
        let mut loader = TreeLoader::default();
        let sort = ExplorerSort::default();
        loader.reset(&c, Some(&ws), sort).unwrap();
        // While one root listing is awaiting delivery, only a bounded
        // number of explicit expansions may be enqueued (no recursion).
        for n in 0..MAX_EXPANDED - 1 {
            assert!(loader
                .expand(&c, &ws, format!("dir{n}").into(), sort)
                .unwrap());
        }
        assert_eq!(loader.directories.len(), MAX_EXPANDED);
        assert_eq!(loader.queue.len(), MAX_EXPANDED - 1);
        assert!(loader.expand(&c, &ws, "one-more".into(), sort).is_err());
        assert!(loader.collapse(Path::new("")));
        assert!(loader.queue.is_empty());
        assert!(loader.directories.is_empty());

        // Synthetic accounting check: an individually legal reply must not
        // push the total beyond its independent aggregate budget.
        let scope = loader.scope.clone().unwrap();
        let id = scope.identity;
        let parent = PathBuf::from("already");
        let next = PathBuf::from("next");
        let first_ticket = loader.ticket().unwrap();
        let next_ticket = loader.ticket().unwrap();
        loader.directories.insert(
            parent,
            Directory {
                ticket: first_ticket,
                sort,
                queued: false,
                cache: Some(Cached {
                    identity: id,
                    entries: MAX_CACHED_ENTRIES,
                    bytes: 0,
                }),
            },
        );
        loader.directories.insert(
            next.clone(),
            Directory {
                ticket: next_ticket,
                sort,
                queued: false,
                cache: None,
            },
        );
        let outcome = loader.accept(Reply {
            generation: scope.generation,
            path: next.clone(),
            ticket: next_ticket,
            result: Ok(Listed {
                identity: id,
                rows: vec![Entry {
                    path: next.join("x"),
                    is_dir: false,
                }],
                sort,
                bytes: 6,
            }),
        });
        assert!(matches!(outcome,Some(TreeUpdate::Failed{path,..}) if path==next));
        assert!(!loader.is_expanded(&next));
    }
}
