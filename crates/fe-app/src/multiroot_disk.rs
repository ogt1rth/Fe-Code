//! Read-only notifications for open file-backed documents in approved roots.
//! Only caller-supplied open tabs are checked, never a directory scan. A root
//! proof is revalidated on the worker before and after every metadata/content
//! access; delivery also requires the exact current tab, saved Arc and root.
use super::disk_changes::DiskState;
use fe_buffer::Snapshot;
use fe_multiroot::RootId;
use fe_workspace::{FileStamp, Workspace};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub const MAX_OPEN_PROBES: usize = 64;
pub const MIN_POLL_INTERVAL: Duration = Duration::from_secs(2);
// At most four changed/unknown documents are read each poll: upper bound
// four × the workspace's 16 MiB text limit. Metadata is still checked for
// up to 64. Rotate processing order so continuously modified files cannot
// starve another approved open document.
const MAX_CONTENT_READS: usize = 4;
// Budget the verified stamp lengths to 32 MiB. A racing growth is rejected
// by the full-stamp comparison and bounded by the workspace read cap.
const MAX_DECLARED_CONTENT_BYTES: u64 = 32 * 1024 * 1024;

type Identity = (u64, u64);
type Verify = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
pub struct RootPermit {
    id: RootId,
    workspace: Arc<Workspace>,
    approved_identity: Identity,
    verify: Verify,
}
impl RootPermit {
    /// Caller creates the proof from an approved workspace generation and its
    /// worker-safe nofollow root validator. Never performs IO at construction.
    pub fn new(
        id: RootId,
        workspace: Arc<Workspace>,
        approved_identity: Identity,
        verify: Verify,
    ) -> Self {
        Self {
            id,
            workspace,
            approved_identity,
            verify,
        }
    }
    pub fn id(&self) -> RootId {
        self.id
    }
    pub fn root(&self) -> &Path {
        self.workspace.root()
    }
    /// Revalidate approved *path* as well as the confined adapter's root
    /// descriptor identity. The proof's closure must use the model's
    /// approved-root validation, not an arbitrary path canonicalization.
    fn validated(&self) -> bool {
        (self.verify)() && self.workspace.root_identity().ok() == Some(self.approved_identity)
    }
    fn same(&self, other: &Self) -> bool {
        self.id == other.id
            && self.approved_identity == other.approved_identity
            && Arc::ptr_eq(&self.workspace, &other.workspace)
    }
}

#[derive(Clone)]
pub struct Target {
    tab_id: u64,
    path: PathBuf,
    relative: PathBuf,
    saved: Arc<Snapshot>,
    identity: Option<Identity>,
    permit: RootPermit,
}
impl Target {
    /// Only known absolute file-backed open tabs within the given approved
    /// root. No canonicalization, descriptor or file IO on the UI thread.
    pub fn new(
        tab_id: u64,
        path: PathBuf,
        saved: Arc<Snapshot>,
        identity: Option<Identity>,
        permit: RootPermit,
    ) -> Option<Self> {
        if !path.is_absolute() {
            return None;
        }
        let relative = path.strip_prefix(permit.root()).ok()?.to_owned();
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return None;
        }
        Some(Self {
            tab_id,
            path,
            relative,
            saved,
            identity,
            permit,
        })
    }
    pub fn tab_id(&self) -> u64 {
        self.tab_id
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn relative(&self) -> &Path {
        &self.relative
    }
    pub fn root_id(&self) -> RootId {
        self.permit.id()
    }
    fn same(&self, other: &Self) -> bool {
        self.tab_id == other.tab_id
            && self.path == other.path
            && self.relative == other.relative
            && self.identity == other.identity
            && self.permit.same(&other.permit)
            && Arc::ptr_eq(&self.saved, &other.saved)
    }
}

pub struct Notice {
    target: Target,
    pub state: Option<DiskState>,
    /// False when a cached verified stamp/state was reused or only identity
    /// or availability changed. True if a bounded content comparison was attempted.
    #[cfg(test)]
    pub content_checked: bool,
    refresh_parent: bool,
}
impl Notice {
    pub fn tab_id(&self) -> u64 {
        self.target.tab_id()
    }
    pub fn path(&self) -> &Path {
        self.target.path()
    }
    pub fn root_id(&self) -> RootId {
        self.target.root_id()
    }
    /// Caller must construct a fresh lexical current target from current
    /// tab + approved root model before applying any notice, including None.
    pub fn matches(&self, current: &Target) -> bool {
        self.target.same(current)
    }
    /// A hint only. Refresh only if this root and expanded parent are still
    /// approved/current. This module never lists or opens the directory.
    pub fn refresh_parent(&self) -> Option<&Path> {
        self.refresh_parent
            .then_some(self.target.relative().parent())
            .flatten()
    }
}

#[derive(Clone)]
struct Cached {
    target: Target,
    stamp: Option<FileStamp>,
    state: Option<DiskState>,
}
struct Work {
    target: Target,
    previous: Option<Cached>,
}
struct Batch {
    generation: u64,
    cached: Vec<Cached>,
    notices: Vec<Notice>,
}
struct Pending {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Batch>,
}

/// A single bounded background job, not one worker per root or per paint.
/// On cancellation the in-flight read can finish, but no further work starts
/// and no stale result is published. A new worker waits for the old receiver.
#[derive(Default)]
pub struct MultiRootDisk {
    generation: u64,
    next_poll: Option<Instant>,
    cache: HashMap<u64, Cached>,
    pending: Option<Pending>,
    rotation: usize,
}
impl MultiRootDisk {
    pub fn due(&self, now: Instant) -> bool {
        self.pending.is_none() && self.next_poll.is_none_or(|at| now >= at)
    }
    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }
    /// Useful to the renderer's repaint scheduling; no per-frame file scan.
    pub fn until_due(&self, now: Instant) -> Duration {
        if self.pending() {
            return Duration::from_millis(80);
        }
        self.next_poll
            .map_or(Duration::ZERO, |at| at.saturating_duration_since(now))
    }
    /// Stop old work when approved workspace is cleared/replaced. Keeping the
    /// receiver until completion prevents an unbounded series of stale workers.
    pub fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.cache.clear();
        self.next_poll = None;
        if let Some(p) = &self.pending {
            p.cancel.store(true, Ordering::Release);
        }
    }
    /// Starts only when due. Never consume or allocate for more than 64 caller-
    /// supplied targets; duplicate tab IDs refused from the batch. The caller
    /// provides current approved open targets, not a lazy filesystem iterator.
    pub fn submit(&mut self, now: Instant, targets: impl IntoIterator<Item = Target>) -> usize {
        if !self.due(now) {
            return 0;
        }
        self.next_poll = Some(now + MIN_POLL_INTERVAL);
        let mut seen = HashSet::new();
        let mut targets: Vec<_> = targets
            .into_iter()
            .take(MAX_OPEN_PROBES)
            .filter(|t| seen.insert(t.tab_id()))
            .collect();
        self.cache.retain(|id, _| seen.contains(id));
        if targets.is_empty() {
            return 0;
        }
        let count = targets.len();
        let shift = self.rotation % count;
        targets.rotate_left(shift);
        self.rotation = self.rotation.wrapping_add(MAX_CONTENT_READS);
        let work = targets
            .into_iter()
            .map(|target| {
                let previous = self
                    .cache
                    .get(&target.tab_id())
                    .filter(|c| c.target.same(&target))
                    .cloned();
                Work { target, previous }
            })
            .collect::<Vec<_>>();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let generation = self.generation;
        let (tx, rx) = mpsc::channel();
        if thread::Builder::new()
            .name("fe-approved-open-doc-watch".into())
            .spawn(move || {
                let mut batch = Batch {
                    generation,
                    cached: Vec::with_capacity(work.len()),
                    notices: Vec::with_capacity(work.len()),
                };
                let mut reads = 0;
                let mut declared_bytes = 0;
                for w in work {
                    if flag.load(Ordering::Acquire) {
                        break;
                    }
                    inspect(w, &flag, &mut reads, &mut declared_bytes, &mut batch);
                }
                if !flag.load(Ordering::Acquire) {
                    let _ = tx.send(batch);
                }
            })
            .is_err()
        {
            return 0;
        }
        self.pending = Some(Pending { cancel, rx });
        count
    }
    /// Nonblocking. On delivery compare every notice with a fresh current
    /// target as well as the worker generation. No edits or replacement here.
    pub fn take_ready(&mut self, now: Instant) -> Option<Vec<Notice>> {
        let p = self.pending.as_ref()?;
        let response = p.rx.try_recv();
        match response {
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                self.next_poll = Some(now + MIN_POLL_INTERVAL);
                Some(vec![])
            }
            Ok(batch) => {
                self.pending = None;
                self.next_poll = Some(now + MIN_POLL_INTERVAL);
                if batch.generation != self.generation {
                    return Some(vec![]);
                }
                self.cache = batch
                    .cached
                    .into_iter()
                    .map(|c| (c.target.tab_id(), c))
                    .collect();
                Some(batch.notices)
            }
        }
    }
}
impl Drop for MultiRootDisk {
    fn drop(&mut self) {
        if let Some(p) = &self.pending {
            p.cancel.store(true, Ordering::Release);
        }
    }
}

fn remember(
    batch: &mut Batch,
    target: Target,
    previous: Option<&Cached>,
    stamp: Option<FileStamp>,
    state: Option<DiskState>,
    _content_checked: bool,
) {
    let refresh_parent = previous.map_or(state.is_some(), |old| {
        old.stamp != stamp || old.state != state
    });
    batch.cached.push(Cached {
        target: target.clone(),
        stamp,
        state,
    });
    batch.notices.push(Notice {
        target,
        state,
        #[cfg(test)]
        content_checked: _content_checked,
        refresh_parent,
    });
}
fn inspect(
    w: Work,
    cancel: &AtomicBool,
    reads: &mut usize,
    declared_bytes: &mut u64,
    batch: &mut Batch,
) {
    let t = w.target;
    let previous = w.previous.as_ref();
    // A missing/replaced root must not read even from the now-detached
    // descriptor. Root path + identity are checked on both sides of IO.
    if !t.permit.validated() || cancel.load(Ordering::Acquire) {
        remember(
            batch,
            t,
            previous,
            None,
            Some(DiskState::Unavailable),
            false,
        );
        return;
    }
    let Ok(stamp) = t.permit.workspace.file_stamp(&t.relative) else {
        remember(
            batch,
            t,
            previous,
            None,
            Some(DiskState::Unavailable),
            false,
        );
        return;
    };
    if !t.permit.validated() || cancel.load(Ordering::Acquire) {
        remember(
            batch,
            t,
            previous,
            None,
            Some(DiskState::Unavailable),
            false,
        );
        return;
    }
    // An unapproved mount/device is not a content read target. An atomic
    // external replacement has a new copy identity; do not silently rebind
    // the tab even if bytes happen to be identical.
    let identity = stamp.file_identity();
    if identity.0 != t.permit.approved_identity.0 {
        remember(
            batch,
            t,
            previous,
            None,
            Some(DiskState::Unavailable),
            false,
        );
        return;
    }
    if t.identity.is_some_and(|id| id != identity) {
        remember(
            batch,
            t,
            previous,
            Some(stamp),
            Some(DiskState::Changed),
            false,
        );
        return;
    }
    if let Some(old) = previous.filter(|c| c.stamp == Some(stamp)) {
        remember(batch, t, previous, Some(stamp), old.state, false);
        return;
    }
    if stamp.len_bytes() > fe_workspace::MAX_EDIT_BYTES as u64 {
        remember(
            batch,
            t,
            previous,
            None,
            Some(DiskState::Unavailable),
            false,
        );
        return;
    }
    if *reads >= MAX_CONTENT_READS
        || declared_bytes.saturating_add(stamp.len_bytes()) > MAX_DECLARED_CONTENT_BYTES
    {
        // Preserve prior verified stamp/state if any; don't claim Unchanged,
        // don't cache unverified new metadata. Rotate into a later interval.
        if let Some(old) = w.previous {
            batch.cached.push(old);
        }
        return;
    }
    if cancel.load(Ordering::Acquire) || !t.permit.validated() {
        remember(
            batch,
            t,
            previous,
            None,
            Some(DiskState::Unavailable),
            false,
        );
        return;
    }
    *reads += 1;
    *declared_bytes += stamp.len_bytes();
    let opened = t
        .permit
        .workspace
        .read_document_matching(&t.relative, &stamp);
    let verified = opened.ok().filter(|s| {
        !cancel.load(Ordering::Acquire)
            && s.stamp == stamp
            && s.stamp.file_identity() == identity
            && t.permit.validated()
            && t.permit.workspace.file_stamp(&t.relative).ok() == Some(s.stamp)
            && t.permit.validated()
    });
    if let Some(v) = verified {
        let state = if t.saved.matches(&v.text) {
            None
        } else {
            Some(DiskState::Changed)
        };
        remember(batch, t, previous, Some(v.stamp), state, true);
    } else {
        // Racy, missing, illegal UTF-8, unreadable or replaced. Retry later;
        // never mark the unverified stamp as safe.
        remember(batch, t, previous, None, Some(DiskState::Unavailable), true);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use fe_buffer::Document;
    use fe_multiroot::WorkspaceDraft;
    use std::fs;

    fn roots(base: &Path, names: &[&str]) -> Vec<RootPermit> {
        let folders = names
            .iter()
            .map(|n| {
                let path = base.join(n);
                fs::create_dir(&path).unwrap();
                let value = path.to_str().unwrap();
                assert!(!value.contains(['\\', '"']));
                format!(r#"{{"path":"{value}"}}"#)
            })
            .collect::<Vec<_>>();
        let config = base.join("demo.code-workspace");
        let text = format!(r#"{{"folders":[{}]}}"#, folders.join(","));
        let draft = WorkspaceDraft::parse(&config, &text).unwrap();
        let ids = draft
            .candidates()
            .iter()
            .map(|c| c.id())
            .collect::<Vec<_>>();
        let approved = Arc::new(draft.activate(&ids).unwrap());
        approved
            .roots()
            .iter()
            .map(|r| {
                let id = r.id();
                let expected = r.identity();
                let ws = Arc::new(Workspace::open(r.canonical_path()).unwrap());
                let validation = approved.clone();
                RootPermit::new(
                    id,
                    ws,
                    (expected.device, expected.inode),
                    Arc::new(move || {
                        validation
                            .resource(id, Path::new(""))
                            .ok()
                            .and_then(|r| validation.check_existing(&r).ok())
                            == Some(fe_multiroot::ResourceKind::Directory)
                    }),
                )
            })
            .collect()
    }
    fn file(permit: &RootPermit, id: u64, name: &str, text: &str) -> Target {
        let path = permit.root().join(name);
        fs::write(&path, text).unwrap();
        let opened = permit.workspace.read_document(name).unwrap();
        Target::new(
            id,
            path,
            Arc::new(Document::from(opened.text.as_str()).snapshot()),
            Some(opened.stamp.file_identity()),
            permit.clone(),
        )
        .unwrap()
    }
    fn complete(m: &mut MultiRootDisk, now: Instant) -> Vec<Notice> {
        let limit = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(v) = m.take_ready(now) {
                return v;
            }
            assert!(Instant::now() < limit, "bounded worker timed out");
            thread::sleep(Duration::from_millis(2));
        }
    }
    fn probe(m: &mut MultiRootDisk, now: Instant, targets: Vec<Target>) -> Vec<Notice> {
        assert!(m.due(now));
        assert!(m.submit(now, targets) > 0);
        assert!(m.pending());
        complete(m, now)
    }
    #[test]
    fn inactive_root_change_notification_and_no_dirty_or_disk_mutation() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let r = roots(&base, &["one", "two"]);
        let a = file(&r[0], 1, "left.rs", "left");
        let b = file(&r[1], 2, "right.rs", "original");
        let mut dirty = Document::from("original");
        dirty.replace_bytes(0..0, "dirty-").unwrap();
        let mut m = MultiRootDisk::default();
        let now = Instant::now();
        let initial = probe(&mut m, now, vec![a.clone(), b.clone()]);
        assert_eq!(initial.len(), 2);
        assert!(initial
            .iter()
            .all(|n| n.state.is_none() && n.content_checked && n.refresh_parent().is_none()));
        assert!(!m.due(now + Duration::from_secs(1)));
        let same = probe(&mut m, now + MIN_POLL_INTERVAL, vec![a.clone(), b.clone()]);
        assert!(same.iter().all(|n| n.state.is_none() && !n.content_checked));
        // Root 'one' may hold active editor selection. The explicit open
        // document in other approved root receives its own notice.
        fs::write(b.path(), "external change").unwrap();
        let changed = probe(
            &mut m,
            now + MIN_POLL_INTERVAL * 2,
            vec![a.clone(), b.clone()],
        );
        let notice = changed.iter().find(|n| n.tab_id() == 2).unwrap();
        assert!(
            notice.matches(&b)
                && notice.state == Some(DiskState::Changed)
                && notice.content_checked
        );
        assert_eq!(notice.root_id(), r[1].id());
        assert_eq!(notice.refresh_parent(), Some(Path::new("")));
        assert!(b.saved.matches("original"));
        assert_eq!(dirty.to_string(), "dirty-original");
        assert_eq!(fs::read_to_string(b.path()).unwrap(), "external change");
        let repeated = probe(&mut m, now + MIN_POLL_INTERVAL * 3, vec![a, b]);
        let notice = repeated.iter().find(|n| n.tab_id() == 2).unwrap();
        assert!(
            notice.state == Some(DiskState::Changed)
                && !notice.content_checked
                && notice.refresh_parent().is_none()
        );
    }
    #[test]
    fn byte_identical_replacement_never_rebinds_open_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let r = roots(&base, &["approved"]);
        let target = file(&r[0], 7, "open.txt", "same");
        let mut m = MultiRootDisk::default();
        let now = Instant::now();
        assert!(probe(&mut m, now, vec![target.clone()])[0].state.is_none());
        let replacement = r[0].root().join("replacement.tmp");
        fs::write(&replacement, "same").unwrap();
        fs::rename(replacement, target.path()).unwrap();
        let v = probe(&mut m, now + MIN_POLL_INTERVAL, vec![target.clone()]);
        assert!(v[0].state == Some(DiskState::Changed) && !v[0].content_checked);
        assert!(v[0].matches(&target));
        assert!(target.saved.matches("same"));
    }
    #[test]
    fn root_replacement_and_in_root_link_are_unavailable() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let r = roots(&base, &["approved", "other"]);
        let one = file(&r[0], 10, "open.txt", "old");
        let other = file(&r[1], 11, "other.txt", "other");
        let mut m = MultiRootDisk::default();
        let now = Instant::now();
        assert!(probe(&mut m, now, vec![one.clone(), other.clone()])
            .iter()
            .all(|n| n.state.is_none()));
        fs::remove_file(other.path()).unwrap();
        symlink(one.path(), other.path()).unwrap();
        let moved = base.join("old-approved");
        fs::rename(r[0].root(), &moved).unwrap();
        fs::create_dir(r[0].root()).unwrap();
        fs::write(r[0].root().join("open.txt"), "must not follow").unwrap();
        let out = probe(&mut m, now + MIN_POLL_INTERVAL, vec![one, other]);
        assert_eq!(out.len(), 2);
        assert!(out
            .iter()
            .all(|n| n.state == Some(DiskState::Unavailable) && !n.content_checked));
    }
    #[test]
    fn stale_delivery_guard_and_cancel() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let roots = roots(&base, &["approved"]);
        let target = file(&roots[0], 1, "open.rs", "a");
        let now = Instant::now();
        let mut m = MultiRootDisk::default();
        let out = probe(&mut m, now, vec![target.clone()]);
        assert!(out[0].matches(&target));
        let saved_again = Target::new(
            1,
            target.path.clone(),
            Arc::new(Document::from("a").snapshot()),
            target.identity,
            target.permit.clone(),
        )
        .unwrap();
        assert!(!out[0].matches(&saved_again), "saved Arc mismatch");
        let different_file = Target::new(
            1,
            target.permit.root().join("different.rs"),
            target.saved.clone(),
            target.identity,
            target.permit.clone(),
        )
        .unwrap();
        assert!(!out[0].matches(&different_file), "document path mismatch");
        let different_id = Target::new(
            2,
            target.path.clone(),
            target.saved.clone(),
            target.identity,
            target.permit.clone(),
        )
        .unwrap();
        assert!(!out[0].matches(&different_id), "tab id mismatch");
        let new_permit = RootPermit::new(
            target.root_id(),
            Arc::new(Workspace::open(target.permit.root()).unwrap()),
            target.permit.approved_identity,
            Arc::new(|| true),
        );
        let changed_workspace = Target::new(
            1,
            target.path.clone(),
            target.saved.clone(),
            target.identity,
            new_permit,
        )
        .unwrap();
        assert!(
            !out[0].matches(&changed_workspace),
            "root adapter identity mismatch"
        );
        assert!(Target::new(
            1,
            base.join("unapproved.txt"),
            target.saved.clone(),
            None,
            target.permit.clone()
        )
        .is_none());
        assert!(m.submit(now + MIN_POLL_INTERVAL, vec![target]) > 0);
        m.cancel();
        assert!(
            m.pending(),
            "cancel must not spawn a replacement while old worker is outstanding"
        );
        assert!(!m.due(now + MIN_POLL_INTERVAL));
        assert!(complete(&mut m, now + MIN_POLL_INTERVAL).is_empty());
    }
    #[test]
    fn bounded_initial_reads_rotate_across_approved_open_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let r = roots(&base, &["approved"]);
        let docs = (0..10)
            .map(|i| file(&r[0], i, &format!("doc-{i}.txt"), "x"))
            .collect::<Vec<_>>();
        let mut m = MultiRootDisk::default();
        let now = Instant::now();
        let mut read = HashSet::new();
        for i in 0..4 {
            let v = probe(&mut m, now + MIN_POLL_INTERVAL * i, docs.clone());
            let checked = v.iter().filter(|x| x.content_checked).collect::<Vec<_>>();
            assert!(checked.len() <= MAX_CONTENT_READS);
            for n in checked {
                read.insert(n.tab_id());
                assert!(n.state.is_none());
            }
        }
        assert_eq!(read.len(), docs.len(), "deferred reads must not starve");
    }
}
