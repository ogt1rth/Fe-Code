//! Bounded selected-workspace change notifications. Code-OSS watcher event
//! coalescing and nonrecursive watch expectations adapted to native Rust.
//! Copyright (c) Microsoft Corporation. All rights reserved.
//! MIT notice in LICENSE-CODE-OSS.txt. See README for exact source references.
//!
//! Metadata-only polling, never a document reader/writer. A UI must compare
//! any reported open document with its saved baseline and preserve dirty text.
use std::{
    collections::BTreeMap,
    io,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread,
    time::Duration,
};

#[cfg(unix)]
mod disk;
#[cfg(not(unix))]
#[path = "unsupported.rs"]
mod disk;

/// Device/inode from the already approved, held workspace directory FD.
pub type RootIdentity = (u64, u64);

pub const MAX_ENTRIES: usize = 8192;
pub const MAX_PENDING_EVENTS: usize = 2048;
pub const MAX_DIRECTORIES: usize = 64;
pub const MAX_DOCUMENTS: usize = 128;
pub const MIN_INTERVAL: Duration = Duration::from_millis(100);
pub const DEFAULT_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchTargets {
    /// Additional explicitly expanded directories, nonrecursive.
    /// The selected root's direct entries are always watched.
    pub directories: Vec<PathBuf>,
    /// Open editor documents scoped to the selected workspace.
    pub documents: Vec<PathBuf>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchLimits {
    /// Combined candidate directory entries and explicit targets per poll.
    pub entries: usize,
    pub pending_events: usize,
}
impl Default for WatchLimits {
    fn default() -> Self {
        Self {
            entries: MAX_ENTRIES,
            pending_events: MAX_PENDING_EVENTS,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub kind: ChangeKind,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeBatch {
    pub changes: Vec<Change>,
    /// Incomplete scan or too many queued paths. Refresh explicitly rather
    /// than interpreting an incomplete event list as authoritative.
    pub overflow: bool,
    pub root_unavailable: bool,
    pub generation: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchStatus {
    /// Complete baseline for the currently selected target generation.
    pub ready: bool,
    pub generation: u64,
    /// Current scan incomplete, independent of a prior pending queue overflow.
    pub incomplete: bool,
    pub root_unavailable: bool,
    pub stopped: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EntryMeta {
    dev: u64,
    ino: u64,
    mode: u64,
    is_dir: bool,
    len: i64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}
type Snapshot = BTreeMap<PathBuf, EntryMeta>;
enum Scan {
    Complete(Snapshot),
    Incomplete,
    RootUnavailable,
    Cancelled,
}
#[derive(Default)]
struct Pending {
    paths: BTreeMap<PathBuf, ChangeKind>,
    overflow: bool,
    notice: bool,
}
impl Pending {
    fn push(&mut self, path: PathBuf, kind: ChangeKind, cap: usize) {
        if self.overflow {
            return;
        }
        use ChangeKind::*;
        match (self.paths.get(&path).copied(), kind) {
            (Some(Added), Deleted) => {
                self.paths.remove(&path);
            }
            (Some(Deleted), Added) => {
                self.paths.insert(path, Modified);
            }
            (Some(Added), Modified) => {}
            _ => {
                self.paths.insert(path, kind);
            }
        }
        if self.paths.len() > cap {
            self.mark_overflow();
        }
    }
    fn mark_overflow(&mut self) {
        self.paths.clear();
        self.overflow = true;
        self.notice = true;
    }
    fn nonempty(&self) -> bool {
        self.notice || self.overflow || !self.paths.is_empty()
    }
}
struct Shared {
    targets: WatchTargets,
    generation: u64,
    ready_generation: Option<u64>,
    incomplete: bool,
    root_unavailable: bool,
    pending: Pending,
}
struct Runtime {
    m: Mutex<Shared>,
    wake: Condvar,
    cancelled: AtomicBool,
}
pub struct Watcher {
    root: PathBuf,
    runtime: Arc<Runtime>,
}
fn invalid(s: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, s)
}
fn normalize(path: &Path, allow_empty: bool) -> io::Result<PathBuf> {
    let mut p = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(n) => {
                if matches!(
                    n.to_string_lossy().to_ascii_lowercase().as_str(),
                    ".git" | ".hg" | ".svn"
                ) {
                    return Err(invalid(
                        "Version-control metadata is outside watcher scope.",
                    ));
                }
                p.push(n)
            }
            _ => return Err(invalid("Watch only relative workspace paths.")),
        }
    }
    if (!allow_empty && p.as_os_str().is_empty()) || p.as_os_str().len() > 4096 {
        return Err(invalid("Empty or oversized watch path."));
    }
    Ok(p)
}
impl WatchTargets {
    fn normalized(mut self) -> io::Result<Self> {
        if self.directories.len() > MAX_DIRECTORIES || self.documents.len() > MAX_DOCUMENTS {
            return Err(invalid("Too many explicit watch targets."));
        }
        for p in &mut self.directories {
            *p = normalize(p, true)?;
        }
        for p in &mut self.documents {
            *p = normalize(p, false)?;
        }
        self.directories.retain(|p| !p.as_os_str().is_empty());
        self.directories.sort();
        self.directories.dedup();
        self.documents.sort();
        self.documents.dedup();
        Ok(self)
    }
    fn explicit(&self, path: &Path) -> bool {
        self.documents
            .binary_search_by(|x| x.as_path().cmp(path))
            .is_ok()
            || self
                .directories
                .binary_search_by(|x| x.as_path().cmp(path))
                .is_ok()
    }
    fn covers_observed(&self, path: &Path, meta: &EntryMeta) -> bool {
        if self.explicit(path) {
            return true;
        }
        if let Some(name) = path.file_name() {
            let n = name.to_string_lossy();
            if matches!(
                n.to_ascii_lowercase().as_str(),
                ".git" | ".hg" | ".svn" | ".ds_store"
            ) || n.starts_with(".fe-files-create-")
                || n.starts_with(".fe-save-")
                || (meta.is_dir
                    && matches!(
                        name.to_str(),
                        Some("node_modules" | "target" | ".venv" | "__pycache__" | ".next")
                    ))
            {
                return false;
            }
        }
        self.covers(path)
    }
    fn covers(&self, path: &Path) -> bool {
        if path.as_os_str().is_empty() {
            return true;
        }
        if self
            .documents
            .binary_search_by(|x| x.as_path().cmp(path))
            .is_ok()
            || self
                .directories
                .binary_search_by(|x| x.as_path().cmp(path))
                .is_ok()
        {
            return true;
        }
        path.parent().is_some_and(|parent| {
            parent.as_os_str().is_empty()
                || self
                    .directories
                    .binary_search_by(|x| x.as_path().cmp(parent))
                    .is_ok()
        })
    }
}
impl Watcher {
    pub fn start(
        root: impl AsRef<Path>,
        targets: WatchTargets,
        interval: Duration,
    ) -> io::Result<Self> {
        Self::start_with_limits(root, targets, interval, WatchLimits::default())
    }
    /// Lower bounds are useful for tests and memory-constrained workbenches;
    /// never allows callers to remove the hard limits.
    pub fn start_with_limits(
        root: impl AsRef<Path>,
        targets: WatchTargets,
        interval: Duration,
        limits: WatchLimits,
    ) -> io::Result<Self> {
        Self::start_bound(root.as_ref(), None, targets, interval, limits)
    }

    /// Watch the exact previously selected directory identity, not whichever
    /// directory a display pathname now names. Supply the identity from the
    /// original held workspace descriptor; do not recapture it by pathname.
    /// Startup opens the canonical absolute path with no-follow ancestors,
    /// compares the actual FD metadata, and rejects before the worker runs.
    pub fn start_expected(
        root: impl AsRef<Path>,
        expected: RootIdentity,
        targets: WatchTargets,
        interval: Duration,
    ) -> io::Result<Self> {
        Self::start_expected_with_limits(root, expected, targets, interval, WatchLimits::default())
    }

    pub fn start_expected_with_limits(
        root: impl AsRef<Path>,
        expected: RootIdentity,
        targets: WatchTargets,
        interval: Duration,
        limits: WatchLimits,
    ) -> io::Result<Self> {
        Self::start_bound(root.as_ref(), Some(expected), targets, interval, limits)
    }

    fn start_bound(
        root: &Path,
        expected: Option<RootIdentity>,
        targets: WatchTargets,
        interval: Duration,
        limits: WatchLimits,
    ) -> io::Result<Self> {
        if interval < MIN_INTERVAL || interval > Duration::from_secs(30) {
            return Err(invalid("Watch interval must be 100ms..=30s."));
        }
        if !(1..=MAX_ENTRIES).contains(&limits.entries)
            || !(1..=MAX_PENDING_EVENTS).contains(&limits.pending_events)
        {
            return Err(invalid("Invalid watch limits."));
        }
        let targets = targets.normalized()?;
        let (root, disk) = if let Some(identity) = expected {
            // Never canonicalize a possibly replaced path for an existing
            // approval. Disk verifies the real newly opened FD against it.
            (
                root.to_path_buf(),
                disk::Disk::open_expected(root, identity)?,
            )
        } else {
            // Legacy explicit folder selection, not a reapproval of any
            // previously bound workspace. Existing callers remain supported.
            if !std::fs::symlink_metadata(root)?.is_dir() {
                return Err(invalid("Select a regular workspace directory, not a link."));
            }
            let root = root.canonicalize()?;
            let disk = disk::Disk::open(&root)?;
            (root, disk)
        };
        let runtime = Arc::new(Runtime {
            m: Mutex::new(Shared {
                targets,
                generation: 1,
                ready_generation: None,
                incomplete: false,
                root_unavailable: false,
                pending: Pending::default(),
            }),
            wake: Condvar::new(),
            cancelled: AtomicBool::new(false),
        });
        let runner = runtime.clone();
        thread::Builder::new()
            .name("fe-watch".into())
            .spawn(move || poll_loop(disk, runner, interval, limits))?;
        Ok(Self { root, runtime })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn set_targets(&self, targets: WatchTargets) -> io::Result<()> {
        let targets = targets.normalized()?;
        let mut m = self.runtime.m.lock().unwrap_or_else(|e| e.into_inner());
        if self.runtime.cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "Watcher stopped.",
            ));
        }
        if m.targets == targets {
            return Ok(());
        }
        m.targets = targets;
        m.generation = m.generation.wrapping_add(1);
        m.ready_generation = None;
        // Drop events for removed coverage; preserve events for stable paths.
        let current = m.targets.clone();
        m.pending.paths.retain(|path, _| current.covers(path));
        self.runtime.wake.notify_one();
        Ok(())
    }
    pub fn status(&self) -> WatchStatus {
        let m = self.runtime.m.lock().unwrap_or_else(|e| e.into_inner());
        WatchStatus {
            ready: m.ready_generation == Some(m.generation)
                && !self.runtime.cancelled.load(Ordering::Relaxed),
            generation: m.generation,
            incomplete: m.incomplete,
            root_unavailable: m.root_unavailable,
            stopped: self.runtime.cancelled.load(Ordering::Relaxed),
        }
    }
    pub fn take_changes(&self) -> Option<ChangeBatch> {
        let mut m = self.runtime.m.lock().unwrap_or_else(|e| e.into_inner());
        if self.runtime.cancelled.load(Ordering::Relaxed) || !m.pending.nonempty() {
            return None;
        }
        let p = std::mem::take(&mut m.pending);
        Some(ChangeBatch {
            changes: p
                .paths
                .into_iter()
                .map(|(path, kind)| Change { path, kind })
                .collect(),
            overflow: p.overflow,
            root_unavailable: m.root_unavailable,
            generation: m.generation,
        })
    }
    /// No blocking join in UI code. Interrupts bounded scans and wakes the
    /// worker. A blocked OS metadata syscall may finish before exit.
    pub fn stop(&self) {
        self.runtime.cancelled.store(true, Ordering::Relaxed);
        let mut m = self.runtime.m.lock().unwrap_or_else(|e| e.into_inner());
        m.pending = Pending::default();
        m.ready_generation = None;
        self.runtime.wake.notify_one();
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop();
    }
}

fn diff(
    old: &Snapshot,
    new: &Snapshot,
    old_targets: &WatchTargets,
    new_targets: &WatchTargets,
    pending: &mut Pending,
    cap: usize,
) {
    // Only paths covered by both generations. Selecting a new directory is
    // not itself a filesystem creation; closing a tab is not a deletion.
    for (path, before) in old {
        if !new_targets.covers_observed(path, before) {
            continue;
        }
        match new.get(path) {
            None => pending.push(path.clone(), ChangeKind::Deleted, cap),
            Some(now) if now != before => pending.push(path.clone(), ChangeKind::Modified, cap),
            _ => {}
        }
    }
    for (path, meta) in new.iter() {
        if old_targets.covers_observed(path, meta) && !old.contains_key(path) {
            pending.push(path.clone(), ChangeKind::Added, cap);
        }
    }
}
fn poll_loop(disk: disk::Disk, run: Arc<Runtime>, interval: Duration, limits: WatchLimits) {
    let mut previous: Option<(WatchTargets, Snapshot)> = None;
    loop {
        let (generation, targets) = {
            let m = run.m.lock().unwrap_or_else(|e| e.into_inner());
            if run.cancelled.load(Ordering::Relaxed) {
                return;
            }
            (m.generation, m.targets.clone())
        };
        let scan = disk.scan(&targets, limits.entries, &run.cancelled);
        let mut m = run.m.lock().unwrap_or_else(|e| e.into_inner());
        if run.cancelled.load(Ordering::Relaxed) {
            return;
        }
        if m.generation != generation {
            continue;
        }
        match scan {
            Scan::Cancelled => return,
            Scan::RootUnavailable => {
                if !m.root_unavailable {
                    m.pending.mark_overflow();
                }
                m.root_unavailable = true;
                m.incomplete = false;
                m.ready_generation = None;
                previous = None;
            }
            Scan::Incomplete => {
                if !m.incomplete || m.root_unavailable {
                    m.pending.mark_overflow();
                }
                m.root_unavailable = false;
                m.incomplete = true;
                m.ready_generation = None;
                // Keep the last *complete* baseline, not a partial tree.
            }
            Scan::Complete(now) => {
                if m.root_unavailable || m.incomplete {
                    m.pending.mark_overflow();
                }
                if let Some((old_targets, old)) = &previous {
                    diff(
                        old,
                        &now,
                        old_targets,
                        &targets,
                        &mut m.pending,
                        limits.pending_events,
                    );
                }
                previous = Some((targets, now));
                m.ready_generation = Some(generation);
                m.incomplete = false;
                m.root_unavailable = false;
            }
        }
        let _ = run
            .wake
            .wait_timeout_while(m, interval, |m| {
                m.generation == generation && !run.cancelled.load(Ordering::Relaxed)
            })
            .unwrap_or_else(|e| e.into_inner());
    }
}

#[cfg(test)]
mod coalescer_tests {
    use super::*;
    #[test]
    fn upstream_same_path_create_delete_flattens_to_nothing() {
        let mut p = Pending::default();
        p.push("a".into(), ChangeKind::Added, 20);
        p.push("a".into(), ChangeKind::Deleted, 20);
        assert!(!p.nonempty());
    }
    #[test]
    fn upstream_delete_create_flattens_to_modified() {
        let mut p = Pending::default();
        p.push("a".into(), ChangeKind::Deleted, 20);
        p.push("a".into(), ChangeKind::Added, 20);
        assert_eq!(p.paths.get(Path::new("a")), Some(&ChangeKind::Modified));
    }
    #[test]
    fn upstream_ignore_update_after_create_and_apply_delete() {
        let mut p = Pending::default();
        p.push("a".into(), ChangeKind::Added, 20);
        p.push("a".into(), ChangeKind::Modified, 20);
        assert_eq!(p.paths.get(Path::new("a")), Some(&ChangeKind::Added));
        p.push("b".into(), ChangeKind::Modified, 20);
        p.push("b".into(), ChangeKind::Deleted, 20);
        assert_eq!(p.paths.get(Path::new("b")), Some(&ChangeKind::Deleted));
    }
    #[test]
    fn spelling_kept_separate_for_case_rename() {
        let mut p = Pending::default();
        p.push("Foo".into(), ChangeKind::Deleted, 20);
        p.push("foo".into(), ChangeKind::Added, 20);
        assert_eq!(p.paths.len(), 2);
    }
    #[test]
    fn bounded_pending_overflow_discards_partial_events() {
        let mut p = Pending::default();
        for n in 0..3 {
            p.push(format!("a{n}").into(), ChangeKind::Added, 2);
        }
        assert!(p.overflow && p.paths.is_empty());
        p.push("later".into(), ChangeKind::Deleted, 2);
        assert!(p.paths.is_empty());
    }
}
